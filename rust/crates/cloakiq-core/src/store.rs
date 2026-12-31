//! What the app keeps between runs, and how it is protected.
//!
//! The Rust app has its own store: a JSON document sealed with the Windows
//! Data Protection API, so only the signed-in user on this machine can read
//! it. It never writes the file the Electron app uses. It can read that file
//! to import an existing profile, history and settings: `electron-store`
//! encrypts it with a fixed key.
//!
//! The shapes are the ones in `src/store/useStore.ts`, so a store written by
//! either app can be read by the other.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::catalog::Provider;
use crate::crypto::{aes256_cbc_decrypt, pbkdf2_sha512};
use crate::json::{self, Value};
use crate::shortcuts::Shortcuts;

/// How many sessions are kept.
pub const HISTORY_LIMIT: usize = 30;

/// The key `electron-store` encrypts its file with (`electron/ipc.ts`).
pub const ELECTRON_STORE_KEY: &str = "cloakiq-secure-key-v1";
/// The Electron app's store file, inside its `userData` directory.
pub const ELECTRON_STORE_FILE: &str = "cloakiq-data.json";
/// The Rust app's store file.
pub const RUST_STORE_FILE: &str = "cloakiq-rust.store";
/// The directory both apps keep their files in, inside `%APPDATA%`.
pub const APP_DIRECTORY: &str = "CloakIQ";

const MAGIC: &[u8] = b"CLOAKIQ-RUST-STORE-1\n";
const MIN_OPACITY: f64 = 0.2;

/// Why a store could not be read or written.
#[derive(Debug)]
pub enum StoreError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The protector (Data Protection API) refused.
    Protect(String),
    /// The file is not a store this app wrote.
    NotAStore,
    /// The Electron app's file could not be decoded.
    Electron(String),
    /// The JSON inside could not be read.
    Json(json::ParseError),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            StoreError::Protect(detail) => write!(f, "the store could not be protected: {detail}"),
            StoreError::NotAStore => f.write_str("the file is not a CloakIQ store"),
            StoreError::Electron(detail) => {
                write!(f, "the Electron app's store could not be read: {detail}")
            }
            StoreError::Json(err) => write!(f, "the store's JSON is invalid: {err}"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StoreError::Io { source, .. } => Some(source),
            StoreError::Json(err) => Some(err),
            _ => None,
        }
    }
}

/// What seals and opens the store. On Windows this is the Data Protection
/// API; the tests use a stand-in.
pub trait Protector {
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, String>;
    fn unprotect(&self, sealed: &[u8]) -> Result<Vec<u8>, String>;
}

// --- The records -----------------------------------------------------------

/// The candidate's resume, as the user typed or imported it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CandidateProfile {
    pub full_name: String,
    pub email: String,
    pub phone: String,
    pub location: String,
    pub summary: String,
    /// Comma separated.
    pub skills: String,
    /// Free text: role, company, years.
    pub experience: String,
    pub projects: String,
    pub education: String,
    pub certifications: String,
    pub linkedin: String,
    pub github: String,
}

impl CandidateProfile {
    /// The field stored under `key`, or `""`.
    pub fn field(&self, key: &str) -> &str {
        match key {
            "fullName" => &self.full_name,
            "email" => &self.email,
            "phone" => &self.phone,
            "location" => &self.location,
            "summary" => &self.summary,
            "skills" => &self.skills,
            "experience" => &self.experience,
            "projects" => &self.projects,
            "education" => &self.education,
            "certifications" => &self.certifications,
            "linkedin" => &self.linkedin,
            "github" => &self.github,
            _ => "",
        }
    }

    /// Sets the field stored under `key`. The answer says whether there is
    /// such a field.
    pub fn set_field(&mut self, key: &str, value: &str) -> bool {
        let slot = match key {
            "fullName" => &mut self.full_name,
            "email" => &mut self.email,
            "phone" => &mut self.phone,
            "location" => &mut self.location,
            "summary" => &mut self.summary,
            "skills" => &mut self.skills,
            "experience" => &mut self.experience,
            "projects" => &mut self.projects,
            "education" => &mut self.education,
            "certifications" => &mut self.certifications,
            "linkedin" => &mut self.linkedin,
            "github" => &mut self.github,
            _ => return false,
        };
        *slot = value.to_string();
        true
    }

    pub fn from_json(value: &Value) -> CandidateProfile {
        CandidateProfile {
            full_name: value.str_at("fullName").to_string(),
            email: value.str_at("email").to_string(),
            phone: value.str_at("phone").to_string(),
            location: value.str_at("location").to_string(),
            summary: value.str_at("summary").to_string(),
            skills: value.str_at("skills").to_string(),
            experience: value.str_at("experience").to_string(),
            projects: value.str_at("projects").to_string(),
            education: value.str_at("education").to_string(),
            certifications: value.str_at("certifications").to_string(),
            linkedin: value.str_at("linkedin").to_string(),
            github: value.str_at("github").to_string(),
        }
    }

    pub fn to_json(&self) -> Value {
        json::object(vec![
            ("fullName", self.full_name.clone().into()),
            ("email", self.email.clone().into()),
            ("phone", self.phone.clone().into()),
            ("location", self.location.clone().into()),
            ("summary", self.summary.clone().into()),
            ("skills", self.skills.clone().into()),
            ("experience", self.experience.clone().into()),
            ("projects", self.projects.clone().into()),
            ("education", self.education.clone().into()),
            ("certifications", self.certifications.clone().into()),
            ("linkedin", self.linkedin.clone().into()),
            ("github", self.github.clone().into()),
        ])
    }
}

/// Whether a session is a job interview or a regular call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Interview,
    Call,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Interview => "interview",
            Mode::Call => "call",
        }
    }

    /// The mode a stored value stands for; anything but `call` is an interview.
    pub fn from_json(value: &Value) -> Mode {
        if value.as_str() == Some("call") {
            Mode::Call
        } else {
            Mode::Interview
        }
    }
}

/// What the user set up for the session that is running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterviewSession {
    pub mode: Mode,
    pub company_name: String,
    pub position: String,
    pub language: String,
    pub description: String,
    pub profile: Option<CandidateProfile>,
}

impl InterviewSession {
    pub fn from_json(value: &Value) -> InterviewSession {
        InterviewSession {
            mode: Mode::from_json(value.at("mode")),
            company_name: value.str_at("companyName").to_string(),
            position: value.str_at("position").to_string(),
            language: value.str_at("language").to_string(),
            description: value.str_at("description").to_string(),
            profile: value
                .get("profile")
                .filter(|profile| !profile.is_null())
                .map(CandidateProfile::from_json),
        }
    }

    pub fn to_json(&self) -> Value {
        json::object(vec![
            ("mode", self.mode.as_str().into()),
            ("companyName", self.company_name.clone().into()),
            ("position", self.position.clone().into()),
            ("language", self.language.clone().into()),
            ("description", self.description.clone().into()),
            (
                "profile",
                self.profile
                    .as_ref()
                    .map_or(Value::Null, CandidateProfile::to_json),
            ),
        ])
    }
}

/// One thing that was said, with the time it was said (milliseconds since
/// the Unix epoch).
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptSegment {
    pub at: f64,
    pub text: String,
}

impl TranscriptSegment {
    pub fn from_json(value: &Value) -> TranscriptSegment {
        TranscriptSegment {
            at: finite(value.at("at").as_f64()).unwrap_or(0.0),
            text: value.str_at("text").to_string(),
        }
    }

    pub fn to_json(&self) -> Value {
        json::object(vec![
            ("at", self.at.into()),
            ("text", self.text.clone().into()),
        ])
    }
}

/// How long one answer took.
#[derive(Debug, Clone, PartialEq)]
pub struct LatencyRecord {
    pub id: String,
    /// `live`, `screen`, `follow-up` or `chat`.
    pub kind: String,
    pub detected_at: f64,
    pub request_at: f64,
    pub first_token_at: Option<f64>,
    pub done_at: Option<f64>,
    pub provider: String,
    pub model: String,
    pub fallback: bool,
    pub reason: String,
    pub hedged: bool,
    pub first_token_ms: Option<f64>,
    pub total_ms: Option<f64>,
    pub detect_to_request_ms: f64,
}

impl LatencyRecord {
    pub fn from_json(value: &Value) -> LatencyRecord {
        LatencyRecord {
            id: value.str_at("id").to_string(),
            kind: value.str_at("kind").to_string(),
            detected_at: number_or(value, "detectedAt", 0.0),
            request_at: number_or(value, "requestAt", 0.0),
            first_token_at: opt_number(value, "firstTokenAt"),
            done_at: opt_number(value, "doneAt"),
            provider: value.str_at("provider").to_string(),
            model: value.str_at("model").to_string(),
            fallback: value.bool_at("fallback", false),
            reason: value.str_at("reason").to_string(),
            hedged: value.bool_at("hedged", false),
            first_token_ms: opt_number(value, "firstTokenMs"),
            total_ms: opt_number(value, "totalMs"),
            detect_to_request_ms: number_or(value, "detectToRequestMs", 0.0),
        }
    }

    pub fn to_json(&self) -> Value {
        json::object(vec![
            ("id", self.id.clone().into()),
            ("kind", self.kind.clone().into()),
            ("detectedAt", self.detected_at.into()),
            ("requestAt", self.request_at.into()),
            ("firstTokenAt", self.first_token_at.into()),
            ("doneAt", self.done_at.into()),
            ("provider", self.provider.clone().into()),
            ("model", self.model.clone().into()),
            ("fallback", self.fallback.into()),
            ("reason", self.reason.clone().into()),
            ("hedged", self.hedged.into()),
            ("firstTokenMs", self.first_token_ms.into()),
            ("totalMs", self.total_ms.into()),
            ("detectToRequestMs", self.detect_to_request_ms.into()),
        ])
    }
}

/// A question and the answer it got.
#[derive(Debug, Clone, PartialEq)]
pub struct QAPair {
    pub id: Option<String>,
    pub question: String,
    pub answer: String,
    /// `ai-answer`, `screen`, `chat` or `follow-up`.
    pub feature: String,
    pub timestamp: f64,
    pub latency: Option<LatencyRecord>,
    /// `up` or `down`.
    pub vote: Option<String>,
    pub marked: Option<bool>,
}

impl QAPair {
    pub fn from_json(value: &Value) -> QAPair {
        QAPair {
            id: opt_string(value, "id"),
            question: value.str_at("question").to_string(),
            answer: value.str_at("answer").to_string(),
            feature: value.str_at("feature").to_string(),
            timestamp: number_or(value, "timestamp", 0.0),
            latency: value
                .get("latency")
                .filter(|latency| !latency.is_null())
                .map(LatencyRecord::from_json),
            vote: opt_string(value, "vote"),
            marked: value.get("marked").and_then(Value::as_bool),
        }
    }

    pub fn to_json(&self) -> Value {
        let mut members = vec![
            ("question", Value::from(self.question.clone())),
            ("answer", Value::from(self.answer.clone())),
            ("feature", Value::from(self.feature.clone())),
            ("timestamp", Value::from(self.timestamp)),
        ];
        if let Some(id) = &self.id {
            members.insert(0, ("id", Value::from(id.clone())));
        }
        if let Some(latency) = &self.latency {
            members.push(("latency", latency.to_json()));
        }
        if let Some(vote) = &self.vote {
            members.push(("vote", Value::from(vote.clone())));
        }
        if let Some(marked) = self.marked {
            members.push(("marked", Value::from(marked)));
        }
        json::object(members)
    }
}

/// One finished session.
#[derive(Debug, Clone, PartialEq)]
pub struct Solution {
    pub id: String,
    pub timestamp: f64,
    pub screenshot_base64: Option<String>,
    pub solution: String,
    pub provider: String,
    pub model: String,
    pub interview_type: String,
    pub mode: Option<Mode>,
    pub language: Option<String>,
    pub company_name: Option<String>,
    pub position: Option<String>,
    pub duration_seconds: Option<f64>,
    /// `ai-answer`, `screen` and `chat`.
    pub features_used: Vec<String>,
    pub qa_history: Vec<QAPair>,
    pub transcript: Vec<TranscriptSegment>,
    pub notes: Option<String>,
}

impl Solution {
    pub fn from_json(value: &Value) -> Solution {
        Solution {
            id: value.str_at("id").to_string(),
            timestamp: number_or(value, "timestamp", 0.0),
            screenshot_base64: opt_string(value, "screenshotBase64"),
            solution: value.str_at("solution").to_string(),
            provider: value.str_at("provider").to_string(),
            model: value.str_at("model").to_string(),
            interview_type: value.str_at("interviewType").to_string(),
            mode: value
                .get("mode")
                .filter(|mode| !mode.is_null())
                .map(Mode::from_json),
            language: opt_string(value, "language"),
            company_name: opt_string(value, "companyName"),
            position: opt_string(value, "position"),
            duration_seconds: opt_number(value, "durationSeconds"),
            features_used: string_list(value.at("featuresUsed")),
            qa_history: array_of(value.at("qaHistory"), QAPair::from_json),
            transcript: array_of(value.at("transcript"), TranscriptSegment::from_json),
            notes: opt_string(value, "notes"),
        }
    }

    pub fn to_json(&self) -> Value {
        let mut members = vec![
            ("id", Value::from(self.id.clone())),
            ("timestamp", Value::from(self.timestamp)),
        ];
        if let Some(screenshot) = &self.screenshot_base64 {
            members.push(("screenshotBase64", Value::from(screenshot.clone())));
        }
        members.push(("solution", Value::from(self.solution.clone())));
        members.push(("provider", Value::from(self.provider.clone())));
        members.push(("model", Value::from(self.model.clone())));
        members.push(("interviewType", Value::from(self.interview_type.clone())));
        if let Some(mode) = self.mode {
            members.push(("mode", Value::from(mode.as_str())));
        }
        if let Some(language) = &self.language {
            members.push(("language", Value::from(language.clone())));
        }
        if let Some(company) = &self.company_name {
            members.push(("companyName", Value::from(company.clone())));
        }
        if let Some(position) = &self.position {
            members.push(("position", Value::from(position.clone())));
        }
        if let Some(seconds) = self.duration_seconds {
            members.push(("durationSeconds", Value::from(seconds)));
        }
        if !self.features_used.is_empty() {
            members.push((
                "featuresUsed",
                json::array(
                    self.features_used
                        .iter()
                        .map(|feature| Value::from(feature.as_str()))
                        .collect(),
                ),
            ));
        }
        if !self.qa_history.is_empty() {
            members.push((
                "qaHistory",
                json::array(self.qa_history.iter().map(QAPair::to_json).collect()),
            ));
        }
        if !self.transcript.is_empty() {
            members.push((
                "transcript",
                json::array(
                    self.transcript
                        .iter()
                        .map(TranscriptSegment::to_json)
                        .collect(),
                ),
            ));
        }
        if let Some(notes) = &self.notes {
            members.push(("notes", Value::from(notes.clone())));
        }
        json::object(members)
    }
}

/// Everything the user can set.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub active_provider: String,
    pub active_model: String,
    pub api_keys: BTreeMap<String, String>,
    pub disabled_providers: Vec<String>,
    pub deepgram_api_key: String,
    /// Empty means the speech engine's own default (English).
    pub deepgram_language: String,
    pub custom_instructions: String,
    pub auto_switch_provider: bool,
    pub mic_device_id: String,
    pub transcription_engine: String,
    /// The TinyASR language code (blank = English). Only used when the
    /// engine is TinyASR; Deepgram keeps its own `deepgram_language`.
    pub tinyasr_language: String,
    pub opacity: f64,
    pub auto_ai: bool,
    pub auto_scroll: bool,
    pub auto_jump_answers: bool,
    pub hedge_answers: bool,
    pub audio_16k: bool,
    /// Milliseconds to the first word, by `provider:model`.
    pub model_speed: BTreeMap<String, f64>,
    /// When each speed was measured, by `provider:model`.
    pub model_speed_at: BTreeMap<String, f64>,
    /// Whether the user picked the model themselves, by provider.
    pub model_chosen: BTreeMap<String, bool>,
    /// 12, 16, 20 or 24.
    pub answer_font_size: u32,
    pub auto_start_meetings: bool,
    pub detector_log: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            active_provider: "groq".to_string(),
            active_model: "openai/gpt-oss-120b".to_string(),
            api_keys: BTreeMap::new(),
            disabled_providers: Vec::new(),
            deepgram_api_key: String::new(),
            deepgram_language: String::new(),
            custom_instructions: String::new(),
            auto_switch_provider: true,
            mic_device_id: "default".to_string(),
            transcription_engine: "deepgram".to_string(),
            tinyasr_language: String::new(),
            opacity: 1.0,
            auto_ai: true,
            auto_scroll: true,
            auto_jump_answers: true,
            hedge_answers: true,
            audio_16k: true,
            model_speed: BTreeMap::new(),
            model_speed_at: BTreeMap::new(),
            model_chosen: BTreeMap::new(),
            answer_font_size: 16,
            auto_start_meetings: false,
            detector_log: false,
        }
    }
}

impl Settings {
    /// Reads settings, filling in the default for anything missing or of the
    /// wrong type, and makes sure the provider and model exist.
    pub fn from_json(value: &Value) -> Settings {
        let defaults = Settings::default();
        let mut settings = Settings {
            active_provider: string_or(value, "activeProvider", &defaults.active_provider),
            active_model: string_or(value, "activeModel", &defaults.active_model),
            api_keys: string_map(value.at("apiKeys")),
            disabled_providers: string_list(value.at("disabledProviders")),
            deepgram_api_key: string_or(value, "deepgramApiKey", &defaults.deepgram_api_key),
            deepgram_language: string_or(value, "deepgramLanguage", &defaults.deepgram_language),
            custom_instructions: string_or(
                value,
                "customInstructions",
                &defaults.custom_instructions,
            ),
            auto_switch_provider: value.bool_at("autoSwitchProvider", true),
            mic_device_id: string_or(value, "micDeviceId", &defaults.mic_device_id),
            transcription_engine: string_or(
                value,
                "transcriptionEngine",
                &defaults.transcription_engine,
            ),
            tinyasr_language: string_or(
                value,
                "tinyasrLanguage",
                &defaults.tinyasr_language,
            ),
            opacity: opt_number(value, "opacity")
                .unwrap_or(1.0)
                .clamp(MIN_OPACITY, 1.0),
            auto_ai: value.bool_at("autoAI", true),
            auto_scroll: value.bool_at("autoScroll", true),
            auto_jump_answers: value.bool_at("autoJumpAnswers", true),
            hedge_answers: value.bool_at("hedgeAnswers", true),
            audio_16k: value.bool_at("audio16k", true),
            model_speed: number_map(value.at("modelSpeed")),
            model_speed_at: number_map(value.at("modelSpeedAt")),
            model_chosen: bool_map(value.at("modelChosen")),
            answer_font_size: opt_number(value, "answerFontSize")
                .filter(|size| [12.0, 16.0, 20.0, 24.0].contains(size))
                .map_or(16, |size| size as u32),
            auto_start_meetings: value.bool_at("autoStartMeetings", false),
            detector_log: value.bool_at("detectorLog", false),
        };
        settings.normalize();
        settings
    }

    /// Replaces a provider or model that no longer exists with the provider's
    /// first model, the way the Electron app does when it loads its store.
    pub fn normalize(&mut self) {
        match Provider::from_name(&self.active_provider) {
            Some(provider) => {
                if !provider.has_model(&self.active_model) {
                    self.active_model = provider.default_model().to_string();
                }
            }
            None => {
                self.active_provider = Provider::Groq.name().to_string();
                self.active_model = Provider::Groq.default_model().to_string();
            }
        }
    }

    pub fn to_json(&self) -> Value {
        json::object(vec![
            ("activeProvider", self.active_provider.clone().into()),
            ("activeModel", self.active_model.clone().into()),
            (
                "apiKeys",
                map_to_json(&self.api_keys, |key| Value::from(key.clone())),
            ),
            (
                "disabledProviders",
                json::array(
                    self.disabled_providers
                        .iter()
                        .map(|name| Value::from(name.as_str()))
                        .collect(),
                ),
            ),
            ("deepgramApiKey", self.deepgram_api_key.clone().into()),
            ("deepgramLanguage", self.deepgram_language.clone().into()),
            (
                "customInstructions",
                self.custom_instructions.clone().into(),
            ),
            ("autoSwitchProvider", self.auto_switch_provider.into()),
            ("micDeviceId", self.mic_device_id.clone().into()),
            (
                "transcriptionEngine",
                self.transcription_engine.clone().into(),
            ),
            (
                "tinyasrLanguage",
                self.tinyasr_language.clone().into(),
            ),
            ("opacity", self.opacity.into()),
            ("autoAI", self.auto_ai.into()),
            ("autoScroll", self.auto_scroll.into()),
            ("autoJumpAnswers", self.auto_jump_answers.into()),
            ("hedgeAnswers", self.hedge_answers.into()),
            ("audio16k", self.audio_16k.into()),
            (
                "modelSpeed",
                map_to_json(&self.model_speed, |ms| Value::from(*ms)),
            ),
            (
                "modelSpeedAt",
                map_to_json(&self.model_speed_at, |at| Value::from(*at)),
            ),
            (
                "modelChosen",
                map_to_json(&self.model_chosen, |chosen| Value::from(*chosen)),
            ),
            ("answerFontSize", self.answer_font_size.into()),
            ("autoStartMeetings", self.auto_start_meetings.into()),
            ("detectorLog", self.detector_log.into()),
        ])
    }

    /// The key stored for a provider, or `""`.
    pub fn api_key(&self, provider: Provider) -> &str {
        self.api_keys
            .get(provider.name())
            .map_or("", String::as_str)
    }

    pub fn set_api_key(&mut self, provider: Provider, key: &str) {
        self.api_keys
            .insert(provider.name().to_string(), key.to_string());
    }

    pub fn is_disabled(&self, name: &str) -> bool {
        self.disabled_providers.iter().any(|p| p == name)
    }

    /// The key of the active provider, when it is usable: the provider is
    /// not switched off and the key is not blank.
    pub fn active_key(&self) -> Option<&str> {
        if self.is_disabled(&self.active_provider) {
            return None;
        }
        self.api_keys
            .get(&self.active_provider)
            .map(String::as_str)
            .filter(|key| !key.trim().is_empty())
    }

    /// The keys of the providers that could answer: known, not switched off
    /// and not blank.
    pub fn usable_keys(&self) -> Vec<(Provider, String)> {
        Provider::ALL
            .into_iter()
            .filter(|provider| !self.is_disabled(provider.name()))
            .filter_map(|provider| {
                let key = self.api_keys.get(provider.name())?;
                (!key.trim().is_empty()).then(|| (provider, key.clone()))
            })
            .collect()
    }

    /// The disabled providers with `provider` taken off the list.
    pub fn without_disabled(&self, provider: Provider) -> Vec<String> {
        self.disabled_providers
            .iter()
            .filter(|name| name.as_str() != provider.name())
            .cloned()
            .collect()
    }
}

/// The size of the overlay window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowSize {
    pub width: u32,
    pub height: u32,
}

impl WindowSize {
    pub fn from_json(value: &Value) -> Option<WindowSize> {
        let width = finite(value.at("width").as_f64())?;
        let height = finite(value.at("height").as_f64())?;
        Some(WindowSize {
            width: width.round().max(0.0) as u32,
            height: height.round().max(0.0) as u32,
        })
    }

    pub fn to_json(self) -> Value {
        json::object(vec![
            ("width", self.width.into()),
            ("height", self.height.into()),
        ])
    }
}

/// Everything in the store.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Data {
    pub settings: Settings,
    pub history: Vec<Solution>,
    pub saved_profile: Option<CandidateProfile>,
    pub shortcuts: Shortcuts,
    pub window_size: Option<WindowSize>,
}

impl Data {
    pub fn from_json(value: &Value) -> Data {
        Data {
            settings: Settings::from_json(value.at("settings")),
            history: array_of(value.at("history"), Solution::from_json),
            saved_profile: value
                .get("savedProfile")
                .filter(|profile| !profile.is_null())
                .map(CandidateProfile::from_json),
            shortcuts: Shortcuts::from_json(value.at("shortcuts")),
            window_size: value.get("windowSize").and_then(WindowSize::from_json),
        }
    }

    /// The store as JSON. Only the most recent [`HISTORY_LIMIT`] sessions
    /// are kept.
    pub fn to_json(&self) -> Value {
        json::object(vec![
            ("settings", self.settings.to_json()),
            (
                "history",
                json::array(
                    self.history
                        .iter()
                        .take(HISTORY_LIMIT)
                        .map(Solution::to_json)
                        .collect(),
                ),
            ),
            (
                "savedProfile",
                self.saved_profile
                    .as_ref()
                    .map_or(Value::Null, CandidateProfile::to_json),
            ),
            ("shortcuts", self.shortcuts.to_json()),
            (
                "windowSize",
                self.window_size.map_or(Value::Null, WindowSize::to_json),
            ),
        ])
    }
}

// --- Files -----------------------------------------------------------------

/// Where the Electron app keeps its store, given `%APPDATA%`.
pub fn electron_store_path(app_data: &Path) -> PathBuf {
    app_data.join(APP_DIRECTORY).join(ELECTRON_STORE_FILE)
}

/// Where the Rust app keeps its store, given `%APPDATA%`.
pub fn rust_store_path(app_data: &Path) -> PathBuf {
    app_data.join(APP_DIRECTORY).join(RUST_STORE_FILE)
}

/// Reads the store, or `None` when there is no file yet.
pub fn load(path: &Path, protector: &dyn Protector) -> Result<Option<Data>, StoreError> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(StoreError::Io {
                path: path.to_path_buf(),
                source,
            })
        }
    };
    let sealed = bytes.strip_prefix(MAGIC).ok_or(StoreError::NotAStore)?;
    let plain = protector.unprotect(sealed).map_err(StoreError::Protect)?;
    let text = String::from_utf8(plain).map_err(|_| StoreError::NotAStore)?;
    let value = json::parse(&text).map_err(StoreError::Json)?;
    Ok(Some(Data::from_json(&value)))
}

/// Writes the store. The new content replaces the old file in one step, so
/// a crash never leaves half a store behind.
pub fn save(path: &Path, data: &Data, protector: &dyn Protector) -> Result<(), StoreError> {
    let text = data.to_json().to_json();
    let sealed = protector
        .protect(text.as_bytes())
        .map_err(StoreError::Protect)?;
    let mut bytes = MAGIC.to_vec();
    bytes.extend_from_slice(&sealed);
    let io = |source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(io)?;
    }
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, &bytes).map_err(io)?;
    std::fs::rename(&temporary, path).map_err(io)?;
    Ok(())
}

/// Decodes the file `electron-store` wrote.
///
/// `conf` writes sixteen bytes of initialisation vector, a colon, and the
/// JSON encrypted with AES-256-CBC. The key is PBKDF2-HMAC-SHA512 over the
/// encryption key, salted with the initialisation vector read as text the
/// way Node reads a `Buffer`. A file without the colon is taken to be plain
/// JSON, which is what `conf` writes when it has no encryption key.
pub fn decode_electron_store(bytes: &[u8], encryption_key: &str) -> Result<String, StoreError> {
    if bytes.len() >= 17 && bytes[16] == b':' {
        let iv: [u8; 16] = bytes[..16].try_into().unwrap_or([0; 16]);
        let salt = String::from_utf8_lossy(&iv);
        let derived = pbkdf2_sha512(encryption_key.as_bytes(), salt.as_bytes(), 10_000, 32);
        let key: [u8; 32] = derived.try_into().unwrap_or([0; 32]);
        let plain = aes256_cbc_decrypt(&key, &iv, &bytes[17..])
            .map_err(|err| StoreError::Electron(err.to_string()))?;
        return String::from_utf8(plain)
            .map_err(|_| StoreError::Electron(String::from("the decrypted text is not UTF-8")));
    }
    String::from_utf8(bytes.to_vec()).map_err(|_| {
        StoreError::Electron(String::from(
            "the file is neither an encrypted store nor UTF-8 JSON",
        ))
    })
}

/// Reads the Electron app's store file.
pub fn import_electron_store(bytes: &[u8], encryption_key: &str) -> Result<Data, StoreError> {
    let text = decode_electron_store(bytes, encryption_key)?;
    let value = json::parse(&text).map_err(StoreError::Json)?;
    Ok(Data::from_json(&value))
}

// --- Reading JSON ----------------------------------------------------------

fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|number| number.is_finite())
}

fn number_or(value: &Value, key: &str, default: f64) -> f64 {
    finite(value.at(key).as_f64()).unwrap_or(default)
}

fn opt_number(value: &Value, key: &str) -> Option<f64> {
    finite(value.at(key).as_f64())
}

fn opt_string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

fn string_or(value: &Value, key: &str, default: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or(default)
        .to_string()
}

fn string_list(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn array_of<T>(value: &Value, read: impl Fn(&Value) -> T) -> Vec<T> {
    value
        .as_array()
        .unwrap_or_default()
        .iter()
        .map(read)
        .collect()
}

fn string_map(value: &Value) -> BTreeMap<String, String> {
    map_of(value, |member| member.as_str().map(str::to_string))
}

fn number_map(value: &Value) -> BTreeMap<String, f64> {
    map_of(value, |member| finite(member.as_f64()))
}

fn bool_map(value: &Value) -> BTreeMap<String, bool> {
    map_of(value, Value::as_bool)
}

fn map_of<T>(value: &Value, read: impl Fn(&Value) -> Option<T>) -> BTreeMap<String, T> {
    value
        .as_object()
        .unwrap_or_default()
        .iter()
        .filter_map(|(key, member)| read(member).map(|value| (key.clone(), value)))
        .collect()
}

fn map_to_json<T>(map: &BTreeMap<String, T>, write: impl Fn(&T) -> Value) -> Value {
    Value::Object(
        map.iter()
            .map(|(key, value)| (key.clone(), write(value)))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::Action;

    #[test]
    fn a_resume_field_is_read_and_written_by_its_stored_name() {
        let mut profile = CandidateProfile::default();
        assert!(profile.set_field("fullName", "Rahul Sharma"));
        assert!(profile.set_field("github", "github.com/rahul"));
        assert_eq!(profile.full_name, "Rahul Sharma");
        assert_eq!(profile.field("fullName"), "Rahul Sharma");
        assert_eq!(profile.field("github"), "github.com/rahul");
        assert!(!profile.set_field("nickname", "Rahul"));
        assert_eq!(profile.field("nickname"), "");
        // Every field that can be read can be written.
        for key in [
            "fullName",
            "email",
            "phone",
            "location",
            "summary",
            "skills",
            "experience",
            "projects",
            "education",
            "certifications",
            "linkedin",
            "github",
        ] {
            assert!(profile.set_field(key, "x"), "{key}");
            assert_eq!(profile.field(key), "x", "{key}");
        }
    }

    /// A protector that is not the Data Protection API: it reverses the
    /// bytes, which is enough to tell sealed text from plain text.
    struct Reverse;

    impl Protector for Reverse {
        fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
            Ok(plain.iter().rev().copied().collect())
        }

        fn unprotect(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
            Ok(sealed.iter().rev().copied().collect())
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cloakiq-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        dir
    }

    fn sample() -> Data {
        let mut data = Data {
            settings: Settings {
                active_provider: "gemini".to_string(),
                active_model: "gemini-3.1-flash-lite".to_string(),
                ..Settings::default()
            },
            ..Data::default()
        };
        data.settings.set_api_key(Provider::Gemini, "AIza-test");
        data.settings.set_api_key(Provider::Groq, "  ");
        data.settings.disabled_providers = vec!["grok".to_string()];
        data.settings.opacity = 0.65;
        data.settings
            .model_speed
            .insert("gemini:gemini-3.6-flash".to_string(), 412.0);
        data.settings
            .model_speed_at
            .insert("gemini:gemini-3.6-flash".to_string(), 1.7e12);
        data.settings
            .model_chosen
            .insert("gemini".to_string(), true);
        data.settings.answer_font_size = 20;
        data.saved_profile = Some(CandidateProfile {
            full_name: "Ada Lovelace".to_string(),
            skills: "Rust, C".to_string(),
            ..CandidateProfile::default()
        });
        data.history.push(Solution {
            id: "session-1".to_string(),
            timestamp: 1.7e12,
            screenshot_base64: None,
            solution: "First answer".to_string(),
            provider: "gemini".to_string(),
            model: "gemini-3.6-flash".to_string(),
            interview_type: "live-interview".to_string(),
            mode: Some(Mode::Call),
            language: None,
            company_name: Some("Acme".to_string()),
            position: Some("Engineer".to_string()),
            duration_seconds: Some(95.0),
            features_used: vec!["ai-answer".to_string(), "chat".to_string()],
            qa_history: vec![QAPair {
                id: Some("qa-1".to_string()),
                question: "Why Rust?".to_string(),
                answer: "Because of the borrow checker.".to_string(),
                feature: "ai-answer".to_string(),
                timestamp: 1.7e12 + 5_000.0,
                latency: Some(LatencyRecord {
                    id: "qa-1".to_string(),
                    kind: "live".to_string(),
                    detected_at: 1.0,
                    request_at: 2.0,
                    first_token_at: Some(3.0),
                    done_at: None,
                    provider: "gemini".to_string(),
                    model: "gemini-3.6-flash".to_string(),
                    fallback: true,
                    reason: "primary".to_string(),
                    hedged: false,
                    first_token_ms: Some(410.0),
                    total_ms: None,
                    detect_to_request_ms: 12.0,
                }),
                vote: Some("up".to_string()),
                marked: Some(true),
            }],
            transcript: vec![TranscriptSegment {
                at: 1.7e12 + 1_000.0,
                text: "why rust".to_string(),
            }],
            notes: Some("## Summary\nA short call.".to_string()),
        });
        data.shortcuts
            .set(Action::Solve, "CommandOrControl+Shift+A");
        data.window_size = Some(WindowSize {
            width: 820,
            height: 640,
        });
        data
    }

    #[test]
    fn a_store_round_trips_through_a_file() {
        let dir = temp_dir("round-trip");
        let path = dir.join("nested").join(RUST_STORE_FILE);
        assert_eq!(load(&path, &Reverse).expect("no store yet"), None);

        let data = sample();
        save(&path, &data, &Reverse).expect("the store is written");
        let read = load(&path, &Reverse).expect("the store is read");
        assert_eq!(read, Some(data));

        // The file is sealed: neither the marker nor the JSON is in it.
        let bytes = std::fs::read(&path).expect("the file exists");
        assert!(bytes.starts_with(MAGIC));
        assert!(!String::from_utf8_lossy(&bytes).contains("AIza-test"));
        assert!(!dir.join("nested").join("cloakiq-rust.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_is_not_a_store_is_refused() {
        let dir = temp_dir("not-a-store");
        let path = dir.join(RUST_STORE_FILE);
        std::fs::write(&path, b"{\"settings\":{}}").expect("written");
        assert!(matches!(load(&path, &Reverse), Err(StoreError::NotAStore)));

        std::fs::write(&path, b"CLOAKIQ-RUST-STORE-1\nnot json").expect("written");
        assert!(matches!(load(&path, &Reverse), Err(StoreError::Json(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_most_recent_sessions_are_kept() {
        let mut data = sample();
        let first = data.history[0].clone();
        for n in 0..HISTORY_LIMIT {
            let mut entry = first.clone();
            entry.id = format!("session-{n}");
            data.history.insert(0, entry);
        }
        let json = data.to_json();
        let history = json.at("history").as_array().expect("an array");
        assert_eq!(history.len(), HISTORY_LIMIT);
        assert_eq!(
            history[0].str_at("id"),
            format!("session-{}", HISTORY_LIMIT - 1)
        );
    }

    #[test]
    fn missing_and_mistyped_fields_fall_back_to_the_defaults() {
        let value = json::parse(
            r#"{"settings":{"activeProvider":"gemini","activeModel":"gemini-2.0-flash",
                "apiKeys":{"gemini":"key","groq":7,"nvidia":null},
                "disabledProviders":["grok",3],
                "opacity":0.05,"answerFontSize":18,"modelSpeed":{"a:b":10,"c:d":"x"},
                "autoAI":false,"hedgeAnswers":"yes"}}"#,
        )
        .expect("valid JSON");
        let settings = Settings::from_json(value.at("settings"));
        // A model that no longer exists is replaced by the provider's first.
        assert_eq!(settings.active_provider, "gemini");
        assert_eq!(settings.active_model, "gemini-3.6-flash");
        assert_eq!(
            settings.api_keys.get("gemini").map(String::as_str),
            Some("key")
        );
        assert_eq!(settings.api_keys.len(), 1);
        assert_eq!(settings.disabled_providers, ["grok"]);
        assert!((settings.opacity - MIN_OPACITY).abs() < f64::EPSILON);
        assert_eq!(settings.answer_font_size, 16);
        assert_eq!(settings.model_speed.get("a:b"), Some(&10.0));
        assert_eq!(settings.model_speed.len(), 1);
        assert!(!settings.auto_ai);
        // A string is not a boolean.
        assert!(settings.hedge_answers);
        assert!(settings.auto_switch_provider);
        assert_eq!(settings.deepgram_language, "");
    }

    #[test]
    fn an_unknown_provider_falls_back_to_the_default() {
        let value = json::parse(r#"{"activeProvider":"mistral","activeModel":"large"}"#)
            .expect("valid JSON");
        let settings = Settings::from_json(&value);
        assert_eq!(settings.active_provider, "groq");
        assert_eq!(settings.active_model, "openai/gpt-oss-120b");
    }

    #[test]
    fn which_keys_can_answer() {
        let mut settings = Settings {
            active_provider: "gemini".to_string(),
            ..Settings::default()
        };
        settings.set_api_key(Provider::Gemini, "AIza");
        settings.set_api_key(Provider::Groq, "gsk");
        settings.set_api_key(Provider::OpenAi, "   ");
        settings.set_api_key(Provider::Grok, "xai");
        settings.disabled_providers = vec!["grok".to_string(), "openai".to_string()];
        assert_eq!(settings.active_key(), Some("AIza"));

        settings.disabled_providers.push("gemini".to_string());
        assert_eq!(settings.active_key(), None);

        let usable = settings.usable_keys();
        assert_eq!(usable, [(Provider::Groq, "gsk".to_string())]);
        assert_eq!(
            settings.without_disabled(Provider::Grok),
            ["openai", "gemini"]
        );
    }

    #[test]
    fn a_plain_json_file_is_read_as_an_electron_store() {
        let data = import_electron_store(
            br#"{"settings":{"activeProvider":"groq"}}"#,
            ELECTRON_STORE_KEY,
        )
        .expect("plain JSON is accepted");
        assert_eq!(data.settings.active_provider, "groq");
        assert!(matches!(
            import_electron_store(&[0xff; 40], ELECTRON_STORE_KEY),
            Err(StoreError::Electron(_))
        ));
        assert!(matches!(
            import_electron_store(b"not json at all", ELECTRON_STORE_KEY),
            Err(StoreError::Json(_))
        ));
    }

    #[test]
    fn the_store_paths_sit_next_to_each_other_but_never_overlap() {
        let app_data = Path::new("C:/Users/ada/AppData/Roaming");
        assert_eq!(
            electron_store_path(app_data),
            app_data.join("CloakIQ").join("cloakiq-data.json")
        );
        assert_eq!(
            rust_store_path(app_data),
            app_data.join("CloakIQ").join("cloakiq-rust.store")
        );
        assert_ne!(electron_store_path(app_data), rust_store_path(app_data));
    }

    #[test]
    fn records_keep_what_was_stored() {
        let data = sample();
        let text = data.to_json().to_json();
        let value = json::parse(&text).expect("the store is valid JSON");
        assert_eq!(Data::from_json(&value), data);
        let first = |key: &str| {
            value
                .at("history")
                .as_array()
                .and_then(|items| items.first())
                .unwrap_or(&Value::Null)
                .at(key)
                .clone()
        };
        let session = first("qaHistory");
        let pair = session
            .as_array()
            .and_then(|items| items.first())
            .cloned()
            .unwrap_or(Value::Null);
        // Optional members that are not set are left out, not written as null.
        assert!(first("screenshotBase64").is_null());
        assert_eq!(pair.str_at("vote"), "up");
        assert_eq!(pair.str_at("question"), "Why Rust?");
        assert!(pair.at("latency").at("doneAt").is_null());
        assert_eq!(pair.at("latency").num_at("firstTokenMs", 0.0), 410.0);
    }
}
