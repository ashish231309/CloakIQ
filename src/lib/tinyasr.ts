// TinyASR on-device speech recognition: which model pack holds a
// language, and what the packs are called. Mirrors
// `rust/crates/cloakiq-core/src/tinyasr.rs` (the Rust app runs the same
// recognizer in-process; Electron drives it through the
// cloakiq-tinyasr-helper sidecar — see electron/tinyasr.ts).

/** Where the model files are published (gzipped; unzipped on download). */
export const TINYASR_MODELS_BASE_URL =
  "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models";

/** The voice-activity file every pack is paired with. */
export const TINYASR_VAD_FILE = "silero_vad.onnx";

/** The language of a code as the model files name it: the part before
 * any `-` or `_`, lower-cased (`"en-IN"` -> `"en"`, `"ZH_cn"` -> `"zh"`). */
export function tinyasrBaseLanguage(code: string): string {
  return (code.trim().split(/[-_]/)[0] ?? "").toLowerCase();
}

/** The language a TinyASR session should recognise in: the base code of
 * the setting, or English when blank (the Deepgram default). */
export function tinyasrSessionLanguage(setting: string): string {
  const base = tinyasrBaseLanguage(setting);
  return base === "" ? "en" : base;
}

// Every language a TinyASR pack has, in picker order.
export const TINYASR_LANGUAGES: ReadonlyArray<{ code: string; name: string }> = [
  { code: "en", name: "English" },
  { code: "es", name: "Spanish" },
  { code: "fr", name: "French" },
  { code: "de", name: "German" },
  { code: "it", name: "Italian" },
  { code: "pt", name: "Portuguese" },
  { code: "nl", name: "Dutch" },
  { code: "hi", name: "Hindi" },
  { code: "ru", name: "Russian" },
  { code: "tr", name: "Turkish" },
  { code: "pl", name: "Polish" },
  { code: "uk", name: "Ukrainian" },
  { code: "sv", name: "Swedish" },
  { code: "da", name: "Danish" },
  { code: "no", name: "Norwegian" },
  { code: "fi", name: "Finnish" },
  { code: "cs", name: "Czech" },
  { code: "el", name: "Greek" },
  { code: "ro", name: "Romanian" },
  { code: "hu", name: "Hungarian" },
  { code: "bg", name: "Bulgarian" },
  { code: "hr", name: "Croatian" },
  { code: "sr", name: "Serbian" },
  { code: "sk", name: "Slovak" },
  { code: "sl", name: "Slovenian" },
  { code: "lt", name: "Lithuanian" },
  { code: "lv", name: "Latvian" },
  { code: "et", name: "Estonian" },
  { code: "is", name: "Icelandic" },
  { code: "af", name: "Afrikaans" },
  { code: "sq", name: "Albanian" },
  { code: "mk", name: "Macedonian" },
  { code: "bs", name: "Bosnian" },
  { code: "id", name: "Indonesian" },
  { code: "ms", name: "Malay" },
  { code: "vi", name: "Vietnamese" },
  { code: "th", name: "Thai" },
  { code: "zh", name: "Chinese" },
  { code: "ja", name: "Japanese" },
  { code: "ko", name: "Korean" },
  { code: "ar", name: "Arabic" },
  { code: "he", name: "Hebrew" },
  { code: "fa", name: "Persian" },
  { code: "ta", name: "Tamil" },
  { code: "te", name: "Telugu" },
  { code: "kn", name: "Kannada" },
  { code: "ml", name: "Malayalam" },
  { code: "mr", name: "Marathi" },
  { code: "bn", name: "Bengali" },
  { code: "gu", name: "Gujarati" },
  { code: "pa", name: "Punjabi" },
  { code: "ur", name: "Urdu" },
  { code: "si", name: "Sinhala" },
  { code: "km", name: "Khmer" },
  { code: "lo", name: "Lao" },
  { code: "my", name: "Burmese" },
  { code: "am", name: "Amharic" },
  { code: "az", name: "Azerbaijani" },
  { code: "ka", name: "Georgian" },
  { code: "hy", name: "Armenian" },
  { code: "uz", name: "Uzbek" },
  { code: "kk", name: "Kazakh" },
  { code: "mn", name: "Mongolian" },
  { code: "tg", name: "Tajik" },
  { code: "tk", name: "Turkmen" },
  { code: "tt", name: "Tatar" },
  { code: "ba", name: "Bashkir" },
  { code: "or", name: "Odia" },
  { code: "as", name: "Assamese" },
  { code: "yue", name: "Cantonese" },
];

// The pack holding each language. Packs overlap (English is in four);
// the first listed for a language is the one offered.
const PACK_FOR_LANGUAGE: Record<string, string[]> = {
  "en-es-it-pt": ["en", "es", "it", "pt"],
  "fa": ["fa"],
  "en-km": ["km"],
  "en-ru-uk": ["ru", "uk"],
  "fr-de": ["fr", "de"],
  "hi-mr-ur": ["hi", "mr", "ur"],
  "bn": ["bn"],
  "gu-bn-pa-si-or-as": ["gu", "pa", "si", "or", "as"],
  "am": ["am"],
  "ar": ["ar"],
  "be": ["be"],
  "el": ["el"],
  "he": ["he"],
  "ja": ["ja"],
  "ko": ["ko"],
  "ku": ["ku"],
  "mn": ["mn"],
  "my": ["my"],
  "tg": ["tg"],
  "tk": ["tk"],
  "bg-sr-hr-bs-sl-mk": ["bg", "sr", "hr", "bs", "sl", "mk"],
  "pl-cs-sk": ["cs", "sk", "pl"],
  "ro-sq": ["ro", "sq"],
  "ta-te-kn-ml": ["ta", "te", "kn", "ml"],
  "th-lo": ["th", "lo"],
  "uz": ["uz"],
  "vi": ["vi"],
  "yue": ["yue"],
  "zh": ["zh"],
  "id-ms": ["id", "ms"],
  "hu-fi-et": ["hu", "fi", "et"],
  "ka-hy": ["ka", "hy"],
  "kk-ky": ["kk", "ky"],
  "lt-lv": ["lt", "lv"],
  "nl-sv-no-da-is-af": ["nl", "sv", "no", "da", "is", "af"],
  "tt-ba": ["tt", "ba"],
  "tr-az": ["az", "tr"],
};

const LANGUAGE_TO_PACK: Record<string, string> = Object.fromEntries(
  Object.entries(PACK_FOR_LANGUAGE).flatMap(([pack, codes]) =>
    codes.map((code) => [code, pack]),
  ),
);

/** The model pack holding a language (the base code of `code`), or
 * `null` when no pack has it — Deepgram covers those instead. */
export function tinyasrPackForLanguage(code: string): string | null {
  return LANGUAGE_TO_PACK[tinyasrBaseLanguage(code)] ?? null;
}

/** Whether any TinyASR pack has this language. */
export function tinyasrLanguageKnown(code: string): boolean {
  return tinyasrPackForLanguage(code) !== null;
}

/** "Hindi · Marathi · Urdu" for the hi-mr-ur pack: the names of every
 * language whose offered pack this is, in picker order. */
export function tinyasrPackLabel(pack: string): string {
  return TINYASR_LANGUAGES.filter((l) => tinyasrPackForLanguage(l.code) === pack)
    .map((l) => l.name)
    .join(" · ");
}

/** What the main process reports about the downloaded models. */
export interface TinyAsrStatus {
  /** The session language the status was computed for. */
  language: string;
  /** The pack that language needs, or null when it has none. */
  pack: string | null;
  label: string | null;
  /** Whether a pack has the language at all. */
  known: boolean;
  /** The needed pack and the voice-activity file are both present. */
  ready: boolean;
  /** Total bytes of downloaded model files. */
  bytes: number;
  /** Every pack with a downloaded model file. */
  packs: Array<{ pack: string; label: string; bytes: number }>;
}

/** The download's progress, broadcast by the main process. */
export interface TinyAsrDownloadState {
  received: number;
  done: boolean;
  active: boolean;
  error: string | null;
}
