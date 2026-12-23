//! The resume import: the file is read, the provider is asked, the
//! profile is filled.
//!
//! This is the engine under the resume card, matching `useResumeImport`
//! of the Electron app. Each file starts a run of its own on a thread;
//! a newer run (or Cancel) takes over from the one going, so a late
//! result is ignored rather than shown. Cancel stops the request and
//! puts the card back to idle, and "Try again" runs the same file once
//! more after a failure that could pass on a second go.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering;
use std::time::Duration;

use cloakiq_core::provider::Cancel;
use cloakiq_core::resume::{
    analyze_resume, extract_resume, merge_imported_profile, AnalyzeOptions, ErrorCode,
    ProviderInfo, ResumeError,
};

use crate::app::{lock, spawn, App};
use crate::state::{now_ms, ImportStep, ResumeImport};

/// How long the card shows "Filling your profile": long enough for the
/// field highlight to register, as in the Electron app.
const FILL_STEP_MS: u64 = 700;

/// The message for a failure that was not one of the reader's own kinds,
/// as the Electron app shows it: never a raw stack or provider text.
const UNEXPECTED: &str = "Something went wrong while reading that file. Please try again.";

/// A file an import was started with, kept so "Try again" can run it
/// again without the user picking it a second time.
#[derive(Clone)]
pub struct ImportFile {
    pub bytes: Vec<u8>,
    pub file_name: String,
    pub mime: String,
}

impl App {
    /// Reads and analyzes `bytes` as the file `file_name` says it is.
    /// The state walks Reading → Analyzing → Filling → Done, or lands on
    /// Error with the code and message the card shows.
    pub fn start_resume_import(&self, bytes: Vec<u8>, file_name: String, mime: String) {
        // A newer run takes over from the one going, as in `answers`:
        // the previous request is stopped and its result is ignored.
        let generation = self.inner.import_generation.fetch_add(1, Ordering::Relaxed) + 1;
        let cancel = {
            let mut current = lock(&self.inner.import_run);
            if let Some((_, previous)) = current.take() {
                previous.cancel();
            }
            let cancel = Cancel::new();
            *current = Some((generation, cancel.clone()));
            cancel
        };
        *lock(&self.inner.import_last) = Some(ImportFile {
            bytes: bytes.clone(),
            file_name: file_name.clone(),
            mime: mime.clone(),
        });
        {
            let mut st = self.lock();
            st.resume_import = ResumeImport::Working {
                step: ImportStep::Reading,
                file_name: file_name.clone(),
                file_size: bytes.len(),
                provider: String::new(),
                note: String::new(),
            };
        }
        let file = ImportFile {
            bytes,
            file_name,
            mime,
        };
        let app = self.clone();
        spawn("cloakiq-resume", move || run(app, file, generation, cancel));
    }

    /// Stops the run going, if any, and puts the card back to idle.
    /// The request in flight is stopped with it.
    pub fn cancel_resume_import(&self) {
        // The number moves on first: whatever the run is doing, its
        // result is no longer wanted.
        self.inner.import_generation.fetch_add(1, Ordering::Relaxed);
        if let Some((_, previous)) = lock(&self.inner.import_run).take() {
            previous.cancel();
        }
        self.lock().resume_import = ResumeImport::Idle;
    }

    /// Puts the profile back to what it was before the last import, as
    /// the card's Undo does, and takes the card back to idle.
    pub fn resume_undo(&self) {
        let previous = {
            let mut st = self.lock();
            let previous = st.profile_undo.pop();
            if let Some(previous) = &previous {
                st.profile = Some(previous.clone());
                st.profile_auto_filled = Vec::new();
            }
            previous.is_some()
        };
        if previous {
            self.save();
        }
        self.cancel_resume_import();
    }

    /// Clears exactly the fields the resume filled and the user has not
    /// edited since, as the card's Remove does.
    pub fn resume_remove(&self) {
        let removed = {
            let mut st = self.lock();
            let Some(profile) = st.profile.clone() else {
                return;
            };
            let was_filled: Vec<&str> = st.profile_auto_filled.iter().map(String::as_str).collect();
            let next = cloakiq_core::resume::remove_auto_filled(&profile, &was_filled);
            st.profile_undo.push(profile);
            if st.profile_undo.len() > 6 {
                st.profile_undo.remove(0);
            }
            st.profile = Some(next);
            st.profile_auto_filled = Vec::new();
            st.notice = Some(String::from("Resume details removed."));
            true
        };
        if removed {
            self.save();
        }
        self.cancel_resume_import();
    }

    /// Runs the last file again, as the card's "Try again" does. Nothing
    /// happens when no file has been picked yet.
    pub fn retry_resume_import(&self) {
        let Some(file) = lock(&self.inner.import_last).clone() else {
            return;
        };
        self.start_resume_import(file.bytes, file.file_name, file.mime);
    }
}

/// One run of the import, on its own thread. A panic is a failed run,
/// never a stuck card.
fn run(app: App, file: ImportFile, generation: u64, cancel: Cancel) {
    let outcome = catch_unwind(AssertUnwindSafe(|| work(&app, &file, generation, cancel)));
    if outcome.is_err() && live(&app, generation) {
        fail(
            &app,
            generation,
            &file.file_name,
            ResumeError::new(ErrorCode::AiFailed, UNEXPECTED, true),
        );
    }
}

/// Whether this run still owns the card: a newer start or a Cancel has
/// not moved the number on.
fn live(app: &App, generation: u64) -> bool {
    app.inner.import_generation.load(Ordering::Relaxed) == generation
}

/// The whole walk: read, analyze, fill. Every step checks that the run
/// is still the wanted one before it writes anything.
fn work(app: &App, file: &ImportFile, generation: u64, cancel: Cancel) {
    let extracted = match extract_resume(&file.bytes, &file.file_name, &file.mime, None) {
        Ok(extracted) => extracted,
        Err(error) => {
            fail(app, generation, &file.file_name, error);
            return;
        }
    };
    if !live(app, generation) {
        return;
    }
    {
        let mut st = app.lock();
        if let ResumeImport::Working {
            step,
            provider,
            note,
            ..
        } = &mut st.resume_import
        {
            *step = ImportStep::Analyzing;
            provider.clear();
            note.clear();
        }
    }

    let settings = app.lock().settings.clone();
    let mut health = lock(&app.inner.health).clone();
    let http = app.inner.platform.http();
    let mut opts = AnalyzeOptions::new(
        &settings,
        http.as_ref(),
        &mut health,
        cancel,
        now_ms() as f64,
    );
    let mut on_provider = |info: &ProviderInfo| {
        if live(app, generation) {
            let mut st = app.lock();
            if let ResumeImport::Working { provider, .. } = &mut st.resume_import {
                *provider = info.label.clone();
            }
        }
    };
    let mut on_note = |note: &str| {
        if live(app, generation) {
            let mut st = app.lock();
            if let ResumeImport::Working { note: slot, .. } = &mut st.resume_import {
                *slot = note.to_string();
            }
        }
    };
    opts.on_provider = Some(&mut on_provider);
    opts.on_note = Some(&mut on_note);
    let result = analyze_resume(&extracted, &mut opts);
    *lock(&app.inner.health) = health;

    let result = match result {
        Ok(result) => result,
        Err(error) => {
            fail(app, generation, &file.file_name, error);
            return;
        }
    };
    if !live(app, generation) {
        return;
    }

    // The profile is filled the moment the answer is in, and the card
    // shows "Filling your profile" over it for a moment, as in the
    // Electron app.
    {
        let mut st = app.lock();
        if let ResumeImport::Working {
            step,
            provider,
            note,
            ..
        } = &mut st.resume_import
        {
            *step = ImportStep::Filling;
            *provider = result.provider.label.clone();
            note.clear();
        }
        let before = st.profile.clone().unwrap_or_default();
        let was_filled: Vec<&str> = st.profile_auto_filled.iter().map(String::as_str).collect();
        let merged = merge_imported_profile(&before, &result.profile, &was_filled);
        st.profile_undo.push(before);
        if st.profile_undo.len() > 6 {
            st.profile_undo.remove(0);
        }
        st.profile = Some(merged.next);
        st.profile_auto_filled = merged.filled.iter().map(|key| (*key).to_string()).collect();
    }
    app.save();

    std::thread::sleep(Duration::from_millis(FILL_STEP_MS));
    if !live(app, generation) {
        return;
    }
    let mut st = app.lock();
    st.resume_import = ResumeImport::Done {
        file_name: file.file_name.clone(),
        provider: result.provider.label.clone(),
    };
}

/// Lands the card on the failure, unless a newer run or a Cancel has
/// taken the state over. A cancellation is an idle card, not an error.
fn fail(app: &App, generation: u64, file_name: &str, error: ResumeError) {
    if !live(app, generation) {
        return;
    }
    let mut st = app.lock();
    if error.code == ErrorCode::Cancelled {
        st.resume_import = ResumeImport::Idle;
        return;
    }
    st.resume_import = ResumeImport::Error {
        file_name: file_name.to_string(),
        code: error.code.as_str().to_string(),
        message: error.message,
        retryable: error.retryable,
    };
}
