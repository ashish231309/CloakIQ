//! The languages the speech engine can be told to listen in.
//!
//! Ported from `src/lib/languages.ts`.

/// A language: the code the speech engine knows, and its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Language {
    pub code: &'static str,
    pub name: &'static str,
}

/// Every language, in the order the picker lists them.
pub const LANGUAGES: [Language; 85] = [
    Language {
        code: "en",
        name: "English",
    },
    Language {
        code: "en-US",
        name: "English (US)",
    },
    Language {
        code: "en-GB",
        name: "English (UK)",
    },
    Language {
        code: "en-AU",
        name: "English (Australia)",
    },
    Language {
        code: "en-IN",
        name: "English (India)",
    },
    Language {
        code: "en-NZ",
        name: "English (New Zealand)",
    },
    Language {
        code: "es",
        name: "Spanish",
    },
    Language {
        code: "es-419",
        name: "Spanish (Latin America)",
    },
    Language {
        code: "fr",
        name: "French",
    },
    Language {
        code: "fr-CA",
        name: "French (Canada)",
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
        code: "pt-BR",
        name: "Portuguese (Brazil)",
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
        code: "ca",
        name: "Catalan",
    },
    Language {
        code: "eu",
        name: "Basque",
    },
    Language {
        code: "gl",
        name: "Galician",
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
        code: "be",
        name: "Belarusian",
    },
    Language {
        code: "mt",
        name: "Maltese",
    },
    Language {
        code: "cy",
        name: "Welsh",
    },
    Language {
        code: "ga",
        name: "Irish",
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
        code: "zh-CN",
        name: "Chinese (Simplified)",
    },
    Language {
        code: "zh-TW",
        name: "Chinese (Traditional)",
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
        code: "ne",
        name: "Nepali",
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
        code: "fil",
        name: "Filipino",
    },
    Language {
        code: "sw",
        name: "Swahili",
    },
    Language {
        code: "am",
        name: "Amharic",
    },
    Language {
        code: "ha",
        name: "Hausa",
    },
    Language {
        code: "yo",
        name: "Yoruba",
    },
    Language {
        code: "zu",
        name: "Zulu",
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
];

/// The name of a language, or the code itself when it is not in the list.
pub fn language_name(code: &str) -> &str {
    let code = code.trim();
    if code.is_empty() {
        return "English";
    }
    LANGUAGES
        .iter()
        .find(|language| language.code.eq_ignore_ascii_case(code))
        .map_or(code, |language| language.name)
}

/// The short form shown on the button that opens the picker.
pub fn language_short(code: &str) -> String {
    let code = code.trim();
    if code.is_empty() {
        return String::from("EN");
    }
    code.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_starts_with_english_and_has_no_duplicates() {
        assert_eq!(LANGUAGES[0].code, "en");
        assert_eq!(LANGUAGES[0].name, "English");
        let mut codes: Vec<&str> = LANGUAGES.iter().map(|language| language.code).collect();
        codes.sort_unstable();
        let count = codes.len();
        codes.dedup();
        assert_eq!(codes.len(), count);
        assert!(LANGUAGES.iter().all(|language| !language.name.is_empty()));
    }

    #[test]
    fn names_and_short_forms() {
        assert_eq!(language_name("en-IN"), "English (India)");
        assert_eq!(language_name("EN-in"), "English (India)");
        assert_eq!(language_name("hi"), "Hindi");
        assert_eq!(language_name("xx"), "xx");
        assert_eq!(language_name(""), "English");
        assert_eq!(language_name("  "), "English");
        assert_eq!(language_short("en-IN"), "EN-IN");
        assert_eq!(language_short("hi"), "HI");
        assert_eq!(language_short(""), "EN");
    }
}
