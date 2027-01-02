//! On-device speech recognition (TinyASR) alongside Deepgram.
//!
//! CloakIQ can transcribe two ways: Deepgram (cloud, needs a key) or
//! TinyASR (Telegram's INT4 Zipformer models, running on this device —
//! no key, no network, no per-minute cost). The user picks one in setup;
//! [`crate::store::Settings::transcription_engine`] holds the choice.
//!
//! This module is everything the two ways share: which downloaded model
//! file a language needs, where the files live, how they are fetched
//! (Hugging Face, gunzipped on arrival — the workspace carries no
//! compression dependency, so inflation lives here), and how TinyASR's
//! streaming events are translated into the Deepgram-shaped messages
//! the transcript and the question detector already understand, so
//! nothing downstream of the engine changes.
//!
//! The recognizer itself is the vendored `tinyasr` crate
//! (`rust/vendor/tinyasr`, Apache-2.0); the Electron app runs it in a
//! small helper process instead — same events, same translation. The
//! TypeScript mirror is `src/lib/tinyasr.ts`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::json::{self, Value};
use crate::languages::Language;
use crate::provider::{Cancel, Http, HttpRequest, TransportError};

/// The voice-activity model every pack is loaded with.
pub const VAD_FILE: &str = "silero_vad.onnx";

/// Where the model files are published (gzipped; unzipped on download).
pub const MODELS_BASE_URL: &str =
    "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models";

/// The language of a code as the model files name it: the part before
/// any `-` or `_`, lower-cased (`"en-IN"` → `"en"`, `"ZH_cn"` → `"zh"`).
/// Empty in, empty out.
pub fn base_language(code: &str) -> String {
    let head = code.trim().split(['-', '_']).next().unwrap_or_default();
    head.to_ascii_lowercase()
}

/// The language a TinyASR session should recognise in: the base code of
/// the setting, or English when the setting is blank (the Deepgram
/// default this mirrors).
pub fn session_language(setting: &str) -> String {
    let base = base_language(setting);
    if base.is_empty() {
        "en".to_string()
    } else {
        base
    }
}

/// The model pack holding a language (the base code of `code`), or
/// `None` when no pack has it — the picker then offers Deepgram for
/// that language instead. Packs overlap (English is in four); the
/// first listed here for a language is the one offered.
pub fn pack_for_language(code: &str) -> Option<&'static str> {
    Some(match base_language(code).as_str() {
        "en" | "es" | "it" | "pt" => "en-es-it-pt",
        "fa" => "fa",
        "km" => "en-km",
        "ru" | "uk" => "en-ru-uk",
        "fr" | "de" => "fr-de",
        "hi" | "mr" | "ur" => "hi-mr-ur",
        "bn" => "bn",
        "gu" | "pa" | "si" | "or" | "as" => "gu-bn-pa-si-or-as",
        "am" => "am",
        "ar" => "ar",
        "be" => "be",
        "el" => "el",
        "he" => "he",
        "ja" => "ja",
        "ko" => "ko",
        "ku" => "ku",
        "mn" => "mn",
        "my" => "my",
        "tg" => "tg",
        "tk" => "tk",
        "bg" | "sr" | "hr" | "bs" | "sl" | "mk" => "bg-sr-hr-bs-sl-mk",
        "cs" | "sk" | "pl" => "pl-cs-sk",
        "ro" | "sq" => "ro-sq",
        "ta" | "te" | "kn" | "ml" => "ta-te-kn-ml",
        "th" | "lo" => "th-lo",
        "uz" => "uz",
        "vi" => "vi",
        "yue" => "yue",
        "zh" => "zh",
        "id" | "ms" => "id-ms",
        "hu" | "fi" | "et" => "hu-fi-et",
        "ka" | "hy" => "ka-hy",
        "kk" | "ky" => "kk-ky",
        "lt" | "lv" => "lt-lv",
        "nl" | "sv" | "no" | "da" | "is" | "af" => "nl-sv-no-da-is-af",
        "tt" | "ba" => "tt-ba",
        "az" | "tr" => "tr-az",
        _ => return None,
    })
}

/// Every language a TinyASR pack has, in the order the picker lists
/// them. Mirrors `TINYASR_LANGUAGES` in `src/lib/tinyasr.ts`.
pub const TINYASR_LANGUAGES: &[Language] = &[
    Language {
        code: "en",
        name: "English",
    },
    Language {
        code: "es",
        name: "Spanish",
    },
    Language {
        code: "fr",
        name: "French",
    },
    Language {
        code: "de",
        name: "German",
    },
    Language {
        code: "it",
        name: "Italian",
    },
    Language {
        code: "pt",
        name: "Portuguese",
    },
    Language {
        code: "nl",
        name: "Dutch",
    },
    Language {
        code: "hi",
        name: "Hindi",
    },
    Language {
        code: "ru",
        name: "Russian",
    },
    Language {
        code: "tr",
        name: "Turkish",
    },
    Language {
        code: "pl",
        name: "Polish",
    },
    Language {
        code: "uk",
        name: "Ukrainian",
    },
    Language {
        code: "sv",
        name: "Swedish",
    },
    Language {
        code: "da",
        name: "Danish",
    },
    Language {
        code: "no",
        name: "Norwegian",
    },
    Language {
        code: "fi",
        name: "Finnish",
    },
    Language {
        code: "cs",
        name: "Czech",
    },
    Language {
        code: "el",
        name: "Greek",
    },
    Language {
        code: "ro",
        name: "Romanian",
    },
    Language {
        code: "hu",
        name: "Hungarian",
    },
    Language {
        code: "bg",
        name: "Bulgarian",
    },
    Language {
        code: "hr",
        name: "Croatian",
    },
    Language {
        code: "sr",
        name: "Serbian",
    },
    Language {
        code: "sk",
        name: "Slovak",
    },
    Language {
        code: "sl",
        name: "Slovenian",
    },
    Language {
        code: "lt",
        name: "Lithuanian",
    },
    Language {
        code: "lv",
        name: "Latvian",
    },
    Language {
        code: "et",
        name: "Estonian",
    },
    Language {
        code: "is",
        name: "Icelandic",
    },
    Language {
        code: "af",
        name: "Afrikaans",
    },
    Language {
        code: "sq",
        name: "Albanian",
    },
    Language {
        code: "mk",
        name: "Macedonian",
    },
    Language {
        code: "bs",
        name: "Bosnian",
    },
    Language {
        code: "id",
        name: "Indonesian",
    },
    Language {
        code: "ms",
        name: "Malay",
    },
    Language {
        code: "vi",
        name: "Vietnamese",
    },
    Language {
        code: "th",
        name: "Thai",
    },
    Language {
        code: "zh",
        name: "Chinese",
    },
    Language {
        code: "ja",
        name: "Japanese",
    },
    Language {
        code: "ko",
        name: "Korean",
    },
    Language {
        code: "ar",
        name: "Arabic",
    },
    Language {
        code: "he",
        name: "Hebrew",
    },
    Language {
        code: "fa",
        name: "Persian",
    },
    Language {
        code: "ta",
        name: "Tamil",
    },
    Language {
        code: "te",
        name: "Telugu",
    },
    Language {
        code: "kn",
        name: "Kannada",
    },
    Language {
        code: "ml",
        name: "Malayalam",
    },
    Language {
        code: "mr",
        name: "Marathi",
    },
    Language {
        code: "bn",
        name: "Bengali",
    },
    Language {
        code: "gu",
        name: "Gujarati",
    },
    Language {
        code: "pa",
        name: "Punjabi",
    },
    Language {
        code: "ur",
        name: "Urdu",
    },
    Language {
        code: "si",
        name: "Sinhala",
    },
    Language {
        code: "km",
        name: "Khmer",
    },
    Language {
        code: "lo",
        name: "Lao",
    },
    Language {
        code: "my",
        name: "Burmese",
    },
    Language {
        code: "am",
        name: "Amharic",
    },
    Language {
        code: "az",
        name: "Azerbaijani",
    },
    Language {
        code: "ka",
        name: "Georgian",
    },
    Language {
        code: "hy",
        name: "Armenian",
    },
    Language {
        code: "uz",
        name: "Uzbek",
    },
    Language {
        code: "kk",
        name: "Kazakh",
    },
    Language {
        code: "mn",
        name: "Mongolian",
    },
    Language {
        code: "tg",
        name: "Tajik",
    },
    Language {
        code: "tk",
        name: "Turkmen",
    },
    Language {
        code: "tt",
        name: "Tatar",
    },
    Language {
        code: "ba",
        name: "Bashkir",
    },
    Language {
        code: "or",
        name: "Odia",
    },
    Language {
        code: "as",
        name: "Assamese",
    },
    Language {
        code: "yue",
        name: "Cantonese",
    },
];

/// What a pack holds, for the setup and settings screens: the names of
/// its languages joined ("Hindi · Marathi · Urdu").
pub fn pack_label(pack: &str) -> String {
    TINYASR_LANGUAGES
        .iter()
        .filter(|language| pack_for_language(language.code) == Some(pack))
        .map(|language| language.name)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The directory the downloaded models live in, inside the app's data
/// directory — the same place in both apps, so a model fetched by one
/// is found by the other.
pub fn tinyasr_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("tinyasr")
}

/// The recognizer file of a pack inside `dir` (`<pack>.tzf`).
pub fn pack_path(dir: &Path, pack: &str) -> PathBuf {
    dir.join(format!("{pack}.tzf"))
}

/// The voice-activity file inside `dir`.
pub fn vad_path(dir: &Path) -> PathBuf {
    dir.join(VAD_FILE)
}

fn non_empty(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

/// Whether `pack` can be loaded from `dir` right now: recognizer and
/// voice-activity file both present.
pub fn is_ready(dir: &Path, pack: &str) -> bool {
    non_empty(&pack_path(dir, pack)) && non_empty(&vad_path(dir))
}

/// The packs downloaded in `dir`, sorted. A leftover `.part` file from
/// an interrupted download is not a pack.
pub fn downloaded_packs(dir: &Path) -> Vec<String> {
    let mut packs = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(pack) = name.strip_suffix(".tzf") {
                if !pack.is_empty() && non_empty(&entry.path()) {
                    packs.push(pack.to_string());
                }
            }
        }
    }
    packs.sort();
    packs
}

/// How many bytes of downloaded models `dir` holds (packs, the voice
/// activity file and any interrupted leftovers).
pub fn model_bytes(dir: &Path) -> u64 {
    let mut total = 0;
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    total += meta.len();
                }
            }
        }
    }
    total
}

/// Deletes every downloaded model in `dir`, freeing the space. Returns
/// the bytes freed. A missing directory frees nothing.
pub fn delete_models(dir: &Path) -> std::io::Result<u64> {
    let freed = model_bytes(dir);
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let _ = fs::remove_file(entry.path());
        }
    }
    let _ = fs::remove_dir(dir);
    Ok(freed)
}

/// Fetches one gzipped model file, unzips it and writes it to `path`
/// (through a `.part` sibling, so an interrupted download never looks
/// finished). `on_progress` gets the gzipped bytes received so far in
/// this file.
/// Turns a redirect's `Location` into the next address to try:
/// absolute as-is, `//host` under the current scheme, `/path` on the
/// current host, anything else beside the current address.
fn resolve_redirect(current: &str, location: &str) -> String {
    if location.starts_with("http://") || location.starts_with("https://") {
        return location.to_string();
    }
    let Some(scheme_end) = current.find("://") else {
        return location.to_string();
    };
    let scheme = &current[..scheme_end];
    if let Some(rest) = location.strip_prefix("//") {
        return format!("{scheme}://{rest}");
    }
    let after_host = scheme_end + 3;
    let path_start = current[after_host..]
        .find('/')
        .map_or(current.len(), |index| after_host + index);
    let origin = &current[..path_start];
    if location.starts_with('/') {
        return format!("{origin}{location}");
    }
    let path = current[path_start..].split(['?', '#']).next().unwrap_or("");
    match path.rfind('/') {
        Some(slash) => format!("{origin}{}{location}", &path[..=slash]),
        None => format!("{origin}/{location}"),
    }
}

fn fetch_model_file(
    http: &dyn Http,
    url: &str,
    path: &Path,
    cancel: &Cancel,
    on_progress: &mut dyn FnMut(u64),
) -> Result<(), String> {
    let mut hops = 0;
    // The model host answers with a redirect to its file CDN — the
    // transports only follow those within the same host, which this
    // is not, so they are followed here, hop by hop, with the same
    // plain headers (nothing sensitive is ever sent).
    let mut current = url.to_string();
    let mut response = loop {
        let request = HttpRequest {
            method: "GET",
            url: current.clone(),
            headers: vec![
                ("Accept-Encoding".to_string(), "identity".to_string()),
                ("User-Agent".to_string(), "CloakIQ".to_string()),
            ],
            body: Vec::new(),
            cancel: cancel.clone(),
        };
        let sent = http.send(&request).map_err(|error| match error {
            TransportError::Failed(message) | TransportError::Aborted(message) => message,
        })?;
        if !matches!(sent.status(), 301 | 302 | 303 | 307 | 308) {
            break sent;
        }
        let Some(location) = sent.header("Location") else {
            break sent;
        };
        if cancel.is_cancelled() {
            return Err("Download stopped.".to_string());
        }
        hops += 1;
        if hops > 5 {
            return Err("The model server kept redirecting.".to_string());
        }
        current = resolve_redirect(&current, location.trim());
    };
    if response.status() != 200 {
        return Err(format!(
            "The model server answered HTTP {}.",
            response.status()
        ));
    }
    let mut received: u64 = 0;
    let mut gz: Vec<u8> = Vec::new();
    let stopped = cancel.clone();
    response
        .read(&mut |chunk: &[u8]| {
            gz.extend_from_slice(chunk);
            received += chunk.len() as u64;
            on_progress(received);
            !stopped.is_cancelled()
        })
        .map_err(|error| match error {
            TransportError::Failed(message) | TransportError::Aborted(message) => message,
        })?;
    if cancel.is_cancelled() {
        return Err("Download stopped.".to_string());
    }
    if cancel.is_cancelled() {
        return Err("Download stopped.".to_string());
    }
    let plain = gunzip(&gz)?;
    if cancel.is_cancelled() {
        return Err("Download stopped.".to_string());
    }
    let mut part = path.as_os_str().to_os_string();
    part.push(".part");
    let part = PathBuf::from(part);
    let write = |target: &Path| -> Result<(), String> {
        fs::write(target, &plain)
            .map_err(|error| format!("The model file could not be written: {error}"))
    };
    if let Err(message) = write(&part) {
        let _ = fs::remove_file(&part);
        return Err(message);
    }
    let _ = fs::remove_file(path);
    fs::rename(&part, path).map_err(|error| {
        let _ = fs::remove_file(&part);
        format!("The model file could not be saved: {error}")
    })
}

/// Downloads the voice-activity file (if missing) and then `pack`'s
/// recognizer into `dir`, ready for `tinyasr::Models::load_file`.
/// `on_progress` reports gzipped bytes received in the file currently
/// fetched, so the screens can show how much has come down.
pub fn download_model(
    http: &dyn Http,
    dir: &Path,
    pack: &str,
    cancel: &Cancel,
    on_progress: &mut dyn FnMut(u64),
) -> Result<(), String> {
    fs::create_dir_all(dir)
        .map_err(|error| format!("The models folder could not be created: {error}"))?;
    if !non_empty(&vad_path(dir)) {
        fetch_model_file(
            http,
            &format!("{MODELS_BASE_URL}/{VAD_FILE}.gz"),
            &vad_path(dir),
            cancel,
            on_progress,
        )?;
    }
    fetch_model_file(
        http,
        &format!("{MODELS_BASE_URL}/{pack}.tzf.gz"),
        &pack_path(dir, pack),
        cancel,
        on_progress,
    )
}

// --- TinyASR events, as Deepgram-shaped messages ----------------------------

/// A recognised word. Only what the transcript needs: TinyASR reports
/// no per-word confidence, so the messages built here carry the words
/// without any — the detector treats a missing confidence as unknown.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    /// Written without a space before it (a syllable or character of
    /// the word before it, in scripts written that way).
    pub join: bool,
}

/// What the recognizer reports, mirroring `tinyasr::Event` without
/// taking the dependency into this crate.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Final words of a finished sentence; they never change.
    Commit(Vec<Word>),
    /// A full-context rewrite of everything committed so far (only
    /// with the optional paragraph model, which CloakIQ does not load).
    Replace(Vec<Word>),
    /// The words not final yet, replacing the previous partial.
    Partial { open: Vec<Word>, tail: Vec<Word> },
    /// The end-of-turn head at a pause: the time in seconds and
    /// P(the speaker has finished).
    Eou { at: f32, p: f32 },
}

/// Joins words the way they are read: a space before each, except a
/// word marked `join` and the first word.
fn join_words<'a>(words: impl Iterator<Item = &'a Word>) -> String {
    let mut out = String::new();
    for word in words {
        if word.text.is_empty() {
            continue;
        }
        if !out.is_empty() && !word.join {
            out.push(' ');
        }
        out.push_str(&word.text);
    }
    out
}

/// One Deepgram-shaped result message, as `Transcript::feed` reads
/// them: interim by default, final (and speech-final) for a commit.
fn result_message(transcript: &str, is_final: bool, speech_final: bool) -> String {
    json::object(vec![
        (
            "channel",
            json::object(vec![(
                "alternatives",
                json::array(vec![json::object(vec![(
                    "transcript",
                    Value::String(transcript.to_string()),
                )])]),
            )]),
        ),
        ("is_final", is_final.into()),
        ("speech_final", speech_final.into()),
    ])
    .to_json()
}

/// Turns recognizer events into the messages the transcript already
/// understands, as Deepgram would have sent them:
///
/// - a commit is a final result that also ends the utterance
///   (`speech_final`), which is what starts an answer;
/// - a partial is an interim result; the first partial after a commit
///   is preceded by a `SpeechStarted`, Deepgram's voice-activity
///   signal, so hearing new words cancels a pending answer the same
///   way it does today;
/// - an end-of-turn above the halfway mark is an `UtteranceEnd` on its
///   own, for the pause where the head is sure but the sentence has
///   not committed yet.
#[derive(Debug, Default)]
pub struct Translator {
    /// A sentence committed and no new speech seen since: the next
    /// partial is someone starting again.
    restart_pending: bool,
}

impl Translator {
    pub fn new() -> Translator {
        Translator::default()
    }

    /// A fresh recognizer session (started, or restarted for a new
    /// language): the next partial is not a restart.
    pub fn reset(&mut self) {
        self.restart_pending = false;
    }

    /// The messages for one batch of events, in order.
    pub fn events(&mut self, events: &[Event]) -> Vec<String> {
        let mut out = Vec::new();
        for event in events {
            match event {
                Event::Partial { open, tail } => {
                    let text = join_words(open.iter().chain(tail.iter()));
                    if text.is_empty() {
                        continue;
                    }
                    if self.restart_pending {
                        out.push("{\"type\":\"SpeechStarted\"}".to_string());
                        self.restart_pending = false;
                    }
                    out.push(result_message(&text, false, false));
                }
                Event::Commit(words) => {
                    let text = join_words(words.iter());
                    if !text.is_empty() {
                        out.push(result_message(&text, true, true));
                        self.restart_pending = true;
                    }
                }
                Event::Replace(words) => {
                    let text = join_words(words.iter());
                    if !text.is_empty() {
                        out.push(result_message(&text, true, false));
                        self.restart_pending = true;
                    }
                }
                Event::Eou { p, .. } => {
                    if *p > 0.5 {
                        out.push("{\"type\":\"UtteranceEnd\"}".to_string());
                    }
                }
            }
        }
        out
    }
}

// --- gzip / DEFLATE ----------------------------------------------------------
//
// The model files are published gzipped and the workspace has no
// compression dependency (crates.io is unreachable from the build), so
// inflation is implemented here: RFC 1951 DEFLATE inside the RFC 1952
// gzip wrapper, CRC-verified. Whole-buffer by design — a model file is
// tens of megabytes, fetched before anything needs its first bytes.

/// Unzips one gzip stream (all members, in order). The messages say
/// what was wrong without naming bytes.
pub fn gunzip(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        let (member, used) = gunzip_member(rest)?;
        out.extend_from_slice(&member);
        rest = &rest[used..];
    }
    Ok(out)
}

fn gunzip_member(data: &[u8]) -> Result<(Vec<u8>, usize), String> {
    if data.len() < 18 {
        return Err("The downloaded model file is incomplete.".to_string());
    }
    if data[0] != 0x1f || data[1] != 0x8b || data[2] != 0x08 {
        return Err("The downloaded model file is damaged.".to_string());
    }
    let flags = data[3];
    let mut pos = 10;
    if flags & 0x04 != 0 {
        // FEXTRA
        if pos + 2 > data.len() {
            return Err("The downloaded model file is damaged.".to_string());
        }
        let xlen = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
        pos += 2 + xlen;
    }
    if flags & 0x08 != 0 || flags & 0x10 != 0 {
        // FNAME / FCOMMENT: zero-terminated.
        while pos < data.len() && data[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if flags & 0x02 != 0 {
        // FHCRC
        pos += 2;
    }
    if pos > data.len() {
        return Err("The downloaded model file is damaged.".to_string());
    }
    let (plain, used) = inflate(&data[pos..])?;
    let tail = pos + used;
    if tail + 8 > data.len() {
        return Err("The downloaded model file is incomplete.".to_string());
    }
    let crc = u32::from_le_bytes([data[tail], data[tail + 1], data[tail + 2], data[tail + 3]]);
    let size = u32::from_le_bytes([
        data[tail + 4],
        data[tail + 5],
        data[tail + 6],
        data[tail + 7],
    ]);
    if crc32(&plain) != crc || plain.len() as u32 != size {
        return Err("The downloaded model file is damaged (checksum mismatch).".to_string());
    }
    Ok((plain, tail + 8))
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc = CRC_TABLE[((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

/// A forward bit reader over the compressed bytes (DEFLATE packs bits
/// LSB-first within each byte).
struct Bits<'a> {
    data: &'a [u8],
    next: usize,
    buf: u32,
    have: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Bits<'a> {
        Bits {
            data,
            next: 0,
            buf: 0,
            have: 0,
        }
    }

    fn need(&mut self, count: u32) -> Result<u32, String> {
        while self.have < count {
            if self.next >= self.data.len() {
                return Err("The downloaded model file is incomplete.".to_string());
            }
            self.buf |= u32::from(self.data[self.next]) << self.have;
            self.next += 1;
            self.have += 8;
        }
        let value = if count == 0 {
            0
        } else {
            self.buf & ((1u32 << count) - 1)
        };
        self.buf >>= count;
        self.have -= count;
        Ok(value)
    }

    /// Drops bits up to the next byte boundary (stored blocks).
    fn align(&mut self) {
        let drop = self.have % 8;
        self.buf >>= drop;
        self.have -= drop;
    }

    fn byte(&mut self) -> Result<u8, String> {
        self.align();
        Ok(self.need(8)? as u8)
    }

    /// Whole input bytes the bits taken so far occupy.
    fn consumed(&self) -> usize {
        (self.next * 8 - self.have as usize).div_ceil(8)
    }
}

/// A canonical Huffman code (RFC 1951 §3.2.2).
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Huffman, String> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            if len > 15 {
                return Err("The downloaded model file is damaged.".to_string());
            }
            counts[len as usize] += 1;
        }
        if counts[0] as usize == lengths.len() {
            return Err("The downloaded model file is damaged.".to_string());
        }
        let mut left: i32 = 1;
        for count in counts.iter().skip(1) {
            left <<= 1;
            left -= i32::from(*count);
            if left < 0 {
                return Err("The downloaded model file is damaged.".to_string());
            }
        }
        let mut offsets = [0u16; 16];
        for len in 1..15 {
            offsets[len + 1] = offsets[len] + counts[len];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (symbol, &len) in lengths.iter().enumerate() {
            if len != 0 {
                symbols[offsets[len as usize] as usize] = symbol as u16;
                offsets[len as usize] += 1;
            }
        }
        Ok(Huffman { counts, symbols })
    }

    fn decode(&self, bits: &mut Bits) -> Result<u16, String> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= bits.need(1)? as i32;
            let count = i32::from(self.counts[len]);
            if code - count < first {
                let at = (index + (code - first)) as usize;
                return self
                    .symbols
                    .get(at)
                    .copied()
                    .ok_or_else(|| "The downloaded model file is damaged.".to_string());
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("The downloaded model file is damaged.".to_string())
    }
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn inflate_block(
    bits: &mut Bits,
    out: &mut Vec<u8>,
    litlen: &Huffman,
    dist: &Huffman,
) -> Result<(), String> {
    loop {
        let symbol = litlen.decode(bits)?;
        match symbol {
            256 => return Ok(()),
            0..=255 => out.push(symbol as u8),
            257..=285 => {
                let at = (symbol - 257) as usize;
                let length = LENGTH_BASE[at] as usize + bits.need(LENGTH_EXTRA[at])? as usize;
                let dist_symbol = dist.decode(bits)?;
                if dist_symbol > 29 {
                    return Err("The downloaded model file is damaged.".to_string());
                }
                let at = dist_symbol as usize;
                let distance = DIST_BASE[at] as usize + bits.need(DIST_EXTRA[at])? as usize;
                if distance > out.len() {
                    return Err("The downloaded model file is damaged.".to_string());
                }
                let start = out.len() - distance;
                for i in 0..length {
                    let byte = out[start + i];
                    out.push(byte);
                }
            }
            _ => return Err("The downloaded model file is damaged.".to_string()),
        }
    }
}

/// Inflates one raw DEFLATE stream. Returns the output and how many
/// input bytes it occupied (the gzip wrapper needs the boundary to
/// find its checksum).
fn inflate(data: &[u8]) -> Result<(Vec<u8>, usize), String> {
    let mut bits = Bits::new(data);
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = bits.need(1)?;
        match bits.need(2)? {
            0 => {
                // Stored: skip to a byte boundary, then LEN/NLEN + bytes.
                let lo = bits.byte()?;
                let hi = bits.byte()?;
                let len = u16::from_le_bytes([lo, hi]) as usize;
                let nlo = bits.byte()?;
                let nhi = bits.byte()?;
                if u16::from_le_bytes([nlo, nhi]) != !(len as u16) {
                    return Err("The downloaded model file is damaged.".to_string());
                }
                for _ in 0..len {
                    out.push(bits.byte()?);
                }
            }
            1 => {
                let mut litlen_lengths = [0u8; 288];
                for (i, len) in litlen_lengths.iter_mut().enumerate() {
                    *len = match i {
                        0..=143 => 8,
                        144..=255 => 9,
                        256..=279 => 7,
                        _ => 8,
                    };
                }
                let dist = Huffman::new(&[5u8; 32])?;
                let litlen = Huffman::new(&litlen_lengths)?;
                inflate_block(&mut bits, &mut out, &litlen, &dist)?;
            }
            2 => {
                let hlit = bits.need(5)? as usize + 257;
                let hdist = bits.need(5)? as usize + 1;
                let hclen = bits.need(4)? as usize + 4;
                const ORDER: [usize; 19] = [
                    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                ];
                let mut code_lengths = [0u8; 19];
                for &at in ORDER.iter().take(hclen) {
                    code_lengths[at] = bits.need(3)? as u8;
                }
                let code = Huffman::new(&code_lengths)?;
                let total = hlit + hdist;
                let mut lengths = vec![0u8; total];
                let mut i = 0;
                while i < total {
                    match code.decode(&mut bits)? {
                        symbol @ 0..=15 => {
                            lengths[i] = symbol as u8;
                            i += 1;
                        }
                        16 => {
                            if i == 0 {
                                return Err("The downloaded model file is damaged.".to_string());
                            }
                            let repeat = 3 + bits.need(2)? as usize;
                            let prev = lengths[i - 1];
                            if i + repeat > total {
                                return Err("The downloaded model file is damaged.".to_string());
                            }
                            for _ in 0..repeat {
                                lengths[i] = prev;
                                i += 1;
                            }
                        }
                        17 => {
                            let repeat = 3 + bits.need(3)? as usize;
                            if i + repeat > total {
                                return Err("The downloaded model file is damaged.".to_string());
                            }
                            i += repeat;
                        }
                        18 => {
                            let repeat = 11 + bits.need(7)? as usize;
                            if i + repeat > total {
                                return Err("The downloaded model file is damaged.".to_string());
                            }
                            i += repeat;
                        }
                        _ => return Err("The downloaded model file is damaged.".to_string()),
                    }
                }
                // One distance code may legitimately be incomplete when
                // there is a single one; the builder accepts it.
                let litlen = Huffman::new(&lengths[..hlit])?;
                let dist = Huffman::new(&lengths[hlit..])?;
                inflate_block(&mut bits, &mut out, &litlen, &dist)?;
            }
            _ => return Err("The downloaded model file is damaged.".to_string()),
        }
        if last == 1 {
            break;
        }
    }
    Ok((out, bits.consumed()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{HttpRequest, Response};
    use std::sync::Mutex;

    fn gz_empty() -> Vec<u8> {
        vec![
            0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0x03, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ]
    }

    fn gz_hello() -> Vec<u8> {
        vec![
            0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xcb, 0x48, 0xcd, 0xc9,
            0xc9, 0x57, 0xc8, 0x40, 0x22, 0xcb, 0xf3, 0x8b, 0x72, 0x52, 0x14, 0x01, 0xc8, 0x20,
            0xe7, 0x4c, 0x18, 0x00, 0x00, 0x00,
        ]
    }

    fn gz_stored() -> Vec<u8> {
        vec![
            0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0x01, 0x2f, 0x00, 0xd0,
            0xff, 0x73, 0x74, 0x6f, 0x72, 0x65, 0x64, 0x2c, 0x20, 0x6e, 0x6f, 0x74, 0x20, 0x63,
            0x6f, 0x6d, 0x70, 0x72, 0x65, 0x73, 0x73, 0x65, 0x64, 0x20, 0x61, 0x74, 0x20, 0x61,
            0x6c, 0x6c, 0x2c, 0x20, 0x70, 0x6c, 0x61, 0x69, 0x6e, 0x20, 0x62, 0x79, 0x74, 0x65,
            0x73, 0x20, 0x68, 0x65, 0x72, 0x65, 0xef, 0x45, 0x48, 0xd5, 0x2f, 0x00, 0x00, 0x00,
        ]
    }

    fn gz_pattern() -> Vec<u8> {
        vec![
            0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xed, 0xc5, 0x31, 0x01,
            0x00, 0x20, 0x08, 0x00, 0xb0, 0x4c, 0x08, 0x85, 0x50, 0xfa, 0x67, 0x30, 0x06, 0xcf,
            0xf6, 0xac, 0xef, 0x9b, 0x38, 0x59, 0x6d, 0xdb, 0xb6, 0x6d, 0xdb, 0xb6, 0x6d, 0xdb,
            0xb6, 0x6d, 0xdb, 0xb6, 0x6d, 0xdb, 0xb6, 0x6d, 0xdb, 0xb6, 0x6d, 0xdb, 0xb6, 0x6d,
            0xdb, 0xb6, 0x6d, 0xdb, 0xb6, 0x6d, 0xdb, 0x5e, 0xfd, 0x03, 0xfc, 0x9d, 0x0b, 0xc5,
            0x20, 0x4e, 0x00, 0x00,
        ]
    }

    #[test]
    fn gzip_round_trips() {
        assert_eq!(gunzip(&gz_empty()).unwrap(), Vec::<u8>::new());
        assert_eq!(gunzip(&gz_hello()).unwrap(), b"hello hello hello world!");
        assert_eq!(
            gunzip(&gz_stored()).unwrap(),
            b"stored, not compressed at all, plain bytes here"
        );
        let mut repeated = gz_hello();
        repeated.extend_from_slice(&gz_hello());
        assert_eq!(
            gunzip(&repeated).unwrap(),
            b"hello hello hello world!hello hello hello world!"
        );
        let pattern: Vec<u8> = b"abcd1234".repeat(2500);
        assert_eq!(gunzip(&gz_pattern()).unwrap(), pattern);
    }

    #[test]
    fn damaged_gzip_is_refused() {
        // A flipped byte in the compressed body.
        let mut bad = gz_hello();
        bad[15] ^= 0xFF;
        assert!(gunzip(&bad).is_err());
        // A flipped checksum byte.
        let mut bad_crc = gz_hello();
        let at = bad_crc.len() - 5;
        bad_crc[at] ^= 0xFF;
        assert!(gunzip(&bad_crc).is_err());
        // Truncated.
        assert!(gunzip(&gz_hello()[..12]).is_err());
        // Not gzip at all.
        assert!(gunzip(b"not a model file at all........").is_err());
    }

    #[test]
    fn languages_map_to_their_packs() {
        assert_eq!(base_language("en-IN"), "en");
        assert_eq!(base_language("ZH_cn"), "zh");
        assert_eq!(base_language(""), "");
        assert_eq!(session_language(""), "en");
        assert_eq!(session_language("hi"), "hi");
        assert_eq!(pack_for_language("en-US"), Some("en-es-it-pt"));
        assert_eq!(pack_for_language("hi"), Some("hi-mr-ur"));
        assert_eq!(pack_for_language("mr-IN"), Some("hi-mr-ur"));
        assert_eq!(pack_for_language("zh-TW"), Some("zh"));
        assert_eq!(pack_for_language("fa"), Some("fa"));
        assert_eq!(pack_for_language("ne"), None);
        assert_eq!(pack_for_language(""), None);
        assert_eq!(pack_label("hi-mr-ur"), "Hindi · Marathi · Urdu");
        assert_eq!(
            pack_label("en-es-it-pt"),
            "English · Spanish · Italian · Portuguese"
        );
        // Every offered language has a pack.
        for language in TINYASR_LANGUAGES {
            assert!(
                pack_for_language(language.code).is_some(),
                "{}",
                language.code
            );
        }
    }

    fn word(text: &str) -> Word {
        Word {
            text: text.to_string(),
            join: false,
        }
    }

    #[test]
    fn commits_become_final_results_that_end_the_utterance() {
        let mut translator = Translator::new();
        let out = translator.events(&[Event::Commit(vec![word("Hello,"), word("world.")])]);
        assert_eq!(out.len(), 1);
        let data = json::parse(&out[0]).unwrap();
        assert!(data.bool_at("is_final", false));
        assert!(data.bool_at("speech_final", false));
        let transcript = data.at("channel").at("alternatives").as_array().unwrap()[0]
            .at("transcript")
            .as_str()
            .unwrap();
        assert_eq!(transcript, "Hello, world.");
    }

    #[test]
    fn partials_are_interim_and_a_restart_is_announced_once() {
        let mut translator = Translator::new();
        translator.events(&[Event::Commit(vec![word("done.")])]);
        let out = translator.events(&[
            Event::Partial {
                open: vec![word("Next")],
                tail: vec![word("question")],
            },
            Event::Partial {
                open: vec![word("Next"), word("question")],
                tail: vec![],
            },
        ]);
        // SpeechStarted once, then two interim results.
        assert_eq!(out[0], "{\"type\":\"SpeechStarted\"}");
        assert_eq!(out.len(), 3);
        let second = json::parse(&out[2]).unwrap();
        assert!(!second.bool_at("is_final", true));
        // A reset (new session or language) forgets the restart.
        translator.reset();
        let out = translator.events(&[Event::Partial {
            open: vec![word("again")],
            tail: vec![],
        }]);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn joined_words_have_no_space_before_them() {
        let joined = Word {
            text: "こんにちは".to_string(),
            join: false,
        };
        let piece = Word {
            text: "世界".to_string(),
            join: true,
        };
        let mut translator = Translator::new();
        let out = translator.events(&[Event::Commit(vec![joined, piece])]);
        let data = json::parse(&out[0]).unwrap();
        let transcript = data.at("channel").at("alternatives").as_array().unwrap()[0]
            .at("transcript")
            .as_str()
            .unwrap();
        assert_eq!(transcript, "こんにちは世界");
    }

    #[test]
    fn unsure_end_of_turn_is_silent_sure_one_is_an_utterance_end() {
        let mut translator = Translator::new();
        assert!(translator
            .events(&[Event::Eou { at: 1.0, p: 0.4 }])
            .is_empty());
        assert_eq!(
            translator.events(&[Event::Eou { at: 2.0, p: 0.9 }]),
            vec!["{\"type\":\"UtteranceEnd\"}".to_string()]
        );
        // An empty commit says nothing and starts no restart.
        assert!(translator.events(&[Event::Commit(vec![])]).is_empty());
        assert!(translator
            .events(&[Event::Partial {
                open: vec![],
                tail: vec![],
            }])
            .is_empty());
    }

    struct FakeResponse {
        body: Vec<u8>,
        status: u16,
        headers: Vec<(String, String)>,
    }

    impl Response for FakeResponse {
        fn status(&self) -> u16 {
            self.status
        }

        fn status_text(&self) -> &str {
            "Fake"
        }

        fn header(&self, name: &str) -> Option<String> {
            self.headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.clone())
        }

        fn read(&mut self, on_chunk: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), TransportError> {
            for chunk in self.body.chunks(3) {
                if !on_chunk(chunk) {
                    return Ok(());
                }
            }
            Ok(())
        }
    }

    struct FakeHttp {
        body: Vec<u8>,
        status: u16,
        /// When set, addresses outside the CDN are answered with a
        /// redirect here, like the real model host does.
        location: Option<String>,
        urls: Mutex<Vec<String>>,
    }

    impl Http for FakeHttp {
        fn send(&self, request: &HttpRequest) -> Result<Box<dyn Response>, TransportError> {
            self.urls.lock().unwrap().push(request.url.clone());
            if let Some(location) = &self.location {
                if !request.url.contains("cdn.example") {
                    return Ok(Box::new(FakeResponse {
                        body: Vec::new(),
                        status: 302,
                        headers: vec![("Location".to_string(), location.clone())],
                    }) as Box<dyn Response>);
                }
            }
            Ok(Box::new(FakeResponse {
                body: self.body.clone(),
                status: self.status,
                headers: Vec::new(),
            }) as Box<dyn Response>)
        }
    }

    fn scratch_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("cloakiq-tinyasr-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn downloading_writes_both_files_and_reports_progress() {
        let dir = scratch_dir("download");
        let http = FakeHttp {
            body: gz_hello(),
            status: 200,
            location: None,
            urls: Mutex::new(Vec::new()),
        };
        let mut progress: Vec<u64> = Vec::new();
        download_model(&http, &dir, "hi-mr-ur", &Cancel::new(), &mut |got| {
            progress.push(got)
        })
        .unwrap();
        assert_eq!(
            fs::read(pack_path(&dir, "hi-mr-ur")).unwrap(),
            b"hello hello hello world!"
        );
        assert_eq!(
            fs::read(vad_path(&dir)).unwrap(),
            b"hello hello hello world!"
        );
        assert!(!progress.is_empty());
        assert_eq!(*progress.last().unwrap(), gz_hello().len() as u64);
        let urls = http.urls.lock().unwrap().clone();
        assert_eq!(urls.len(), 2);
        assert!(urls[0].ends_with("/silero_vad.onnx.gz"), "{}", urls[0]);
        assert!(urls[1].ends_with("/hi-mr-ur.tzf.gz"), "{}", urls[1]);
        assert!(is_ready(&dir, "hi-mr-ur"));
        assert_eq!(downloaded_packs(&dir), vec!["hi-mr-ur".to_string()]);
        assert_eq!(model_bytes(&dir), 48);

        // The voice-activity file is fetched once, not per pack.
        download_model(&http, &dir, "en-es-it-pt", &Cancel::new(), &mut |_| {}).unwrap();
        assert_eq!(http.urls.lock().unwrap().len(), 3);
        assert_eq!(downloaded_packs(&dir).len(), 2);

        // Deleting frees everything.
        assert_eq!(delete_models(&dir).unwrap(), 72);
        assert!(!dir.exists());
        assert_eq!(model_bytes(&dir), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_redirected_download_still_lands() {
        // The model host answers 302 to its CDN; the download must
        // follow it (the transports only follow same-host redirects).
        let dir = scratch_dir("redirect");
        let http = FakeHttp {
            body: gz_hello(),
            status: 200,
            location: Some("https://cdn.example/files/model.gz".to_string()),
            urls: Mutex::new(Vec::new()),
        };
        download_model(&http, &dir, "hi-mr-ur", &Cancel::new(), &mut |_| {}).unwrap();
        assert_eq!(
            fs::read(pack_path(&dir, "hi-mr-ur")).unwrap(),
            b"hello hello hello world!"
        );
        let urls = http.urls.lock().unwrap().clone();
        assert_eq!(urls.len(), 4, "{urls:?}");
        assert!(urls[0].ends_with("/silero_vad.onnx.gz"), "{}", urls[0]);
        assert_eq!(urls[1], "https://cdn.example/files/model.gz");
        assert!(urls[2].ends_with("/hi-mr-ur.tzf.gz"), "{}", urls[2]);
        assert_eq!(urls[3], "https://cdn.example/files/model.gz");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn redirect_locations_resolve_against_the_current_address() {
        let base = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/x.tzf.gz";
        assert_eq!(
            resolve_redirect(base, "https://cdn.example/a.gz"),
            "https://cdn.example/a.gz"
        );
        assert_eq!(
            resolve_redirect(base, "//cdn.example/a.gz"),
            "https://cdn.example/a.gz"
        );
        assert_eq!(
            resolve_redirect(base, "/other/a.gz"),
            "https://huggingface.co/other/a.gz"
        );
        assert_eq!(
            resolve_redirect(base, "a.gz"),
            "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/a.gz"
        );
    }

    #[test]
    fn a_failed_download_writes_nothing_usable() {
        let dir = scratch_dir("failed");
        let http = FakeHttp {
            body: Vec::new(),
            location: None,
            status: 503,
            urls: Mutex::new(Vec::new()),
        };
        let error =
            download_model(&http, &dir, "hi-mr-ur", &Cancel::new(), &mut |_| {}).unwrap_err();
        assert!(error.contains("503"), "{error}");
        assert!(!is_ready(&dir, "hi-mr-ur"));
        assert!(downloaded_packs(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
