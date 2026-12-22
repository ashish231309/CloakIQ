//! Fonts for the text layer: what pdf.js's `translateFont` builds, with
//! only the widths and Unicode a glyph needs to be shown as text.

use std::collections::HashMap;

use super::pdf_read::{Dict, Obj, Pdf};
use super::pdf_tables::{
    EXPERT_ENCODING, GLYPHS_UNICODE, MAC_EXPERT_ENCODING, MAC_ROMAN_ENCODING, METRICS_GLYPH,
    METRICS_MONO, SERIF_FONTS, STANDARD_ENCODING, STD_FONT_MAP, SYMBOLS_FONTS, SYMBOL_SET_ENCODING,
    WIN_ANSI_ENCODING, ZAPF_DINGBATS_ENCODING,
};
use super::{ErrorCode, ResumeError, BAD_PDF};

fn bad_pdf() -> ResumeError {
    ResumeError::new(ErrorCode::Corrupt, BAD_PDF, false)
}

/// One glyph of a shown string: its Unicode and how wide it is in glyph
/// space units, with the categories pdf.js sorts it by.
pub(crate) struct Glyph {
    pub unicode: String,
    pub width: i64,
    pub whitespace: bool,
    pub zero_width_mark: bool,
    pub invisible: bool,
}

enum ToUnicode {
    Map(HashMap<u32, String>),
    Identity(u32, u32),
}

/// A translated font.
pub(crate) struct Font {
    widths: HashMap<u64, i64>,
    default_width: i64,
    to_unicode: ToUnicode,
    composite: bool,
    /// The font program is absent: pdf.js only adjusts a few glyphs then.
    missing_file: bool,
    /// `properties.type === "Type1"`, which gates those adjustments.
    type1: bool,
    differences: HashMap<u64, String>,
    default_encoding: Vec<String>,
    space_width: Option<i64>,
    font_matrix: [f64; 6],
    type3: bool,
    type3_bbox: Option<[f64; 4]>,
    is_char_bbox: bool,
}

impl Clone for Font {
    fn clone(&self) -> Font {
        clone_font(self)
    }
}

impl Font {
    /// `charsToGlyphs`: every glyph of a shown string, in order.
    pub(crate) fn chars_to_glyphs(&mut self, bytes: &[u8]) -> Vec<Glyph> {
        let space_width = match self.space_width {
            Some(width) => width,
            None => {
                let width = self.compute_space_width();
                self.space_width = Some(width);
                width
            }
        };
        let mut glyphs = Vec::with_capacity(bytes.len());
        if self.composite {
            // Identity CMap: two bytes per code, one byte only at the end.
            let mut i = 0;
            while i < bytes.len() {
                let (code, length) = if i + 1 < bytes.len() {
                    ((u32::from(bytes[i]) << 8) | u32::from(bytes[i + 1]), 2)
                } else {
                    (u32::from(bytes[i]), 1)
                };
                i += length;
                let is_space = length == 1 && bytes[i - 1] == 0x20;
                glyphs.push(self.char_to_glyph(code, is_space, space_width));
            }
        } else {
            for &byte in bytes {
                glyphs.push(self.char_to_glyph(u32::from(byte), byte == 0x20, space_width));
            }
        }
        glyphs
    }

    fn char_to_glyph(&self, code: u32, _is_space: bool, space_width: i64) -> Glyph {
        let width = match self.widths.get(&u64::from(code)) {
            Some(width) => *width,
            None => self.default_width,
        };
        let mut width = width;
        let mut unicode = match &self.to_unicode {
            ToUnicode::Map(map) => map.get(&code).cloned().unwrap_or_default(),
            ToUnicode::Identity(low, high) if (*low..=*high).contains(&code) => {
                char::from_u32(code).map(String::from).unwrap_or_default()
            }
            ToUnicode::Identity(_, _) => String::new(),
        };
        if unicode.is_empty() {
            // `toUnicode.get(charcode) || charcode` — an empty string falls
            // back to the code itself.
            unicode = char::from_u32(code)
                .map(String::from)
                .unwrap_or_else(|| String::from_utf16_lossy(&[code as u16]));
        }
        if self.missing_file {
            let glyph_name = self
                .differences
                .get(&u64::from(code))
                .cloned()
                .or_else(|| self.default_encoding.get(code as usize).cloned())
                .unwrap_or_default();
            if (glyph_name.is_empty() || glyph_name == ".notdef") && self.type1 {
                // .notdef is invisible in a program-less Type1 font: show a
                // space, with the space's width when the name was empty.
                if glyph_name.is_empty() && width == 0 {
                    width = space_width;
                }
                if glyph_name.is_empty() {
                    unicode = String::from(" ");
                }
            }
        }
        let (whitespace, zero_width_mark, invisible) = unicode_category(&unicode);
        Glyph {
            unicode,
            width,
            whitespace,
            zero_width_mark,
            invisible,
        }
    }

    /// `_spaceWidth`: the first non-zero width of a plausible space glyph.
    fn compute_space_width(&self) -> i64 {
        for name in ["space", "minus", "one", "i", "I"] {
            let Some(unicode) = glyphlist_lookup(name) else {
                continue;
            };
            let code = self.char_code_of(unicode).unwrap_or(unicode);
            if code > 0 {
                if let Some(width) = self.widths.get(&u64::from(code)) {
                    if *width > 0 {
                        return *width;
                    }
                }
            }
        }
        self.default_width
    }

    /// `toUnicode.charCodeOf`: the code a Unicode string maps from.
    fn char_code_of(&self, unicode: u32) -> Option<u32> {
        let mut buf = [0u8; 4];
        let needle = char::from_u32(unicode)?.encode_utf8(&mut buf);
        let needle = needle.to_string();
        match &self.to_unicode {
            ToUnicode::Map(map) => map
                .iter()
                .find(|(_, value)| value.as_str() == needle)
                .map(|(code, _)| *code),
            ToUnicode::Identity(low, high) if (*low..=*high).contains(&unicode) => Some(unicode),
            ToUnicode::Identity(_, _) => None,
        }
    }

    pub(crate) fn font_matrix(&self) -> [f64; 6] {
        self.font_matrix
    }

    pub(crate) fn is_type3(&self) -> bool {
        self.type3
    }

    pub(crate) fn type3_bbox(&self) -> Option<[f64; 4]> {
        self.type3_bbox
    }

    pub(crate) fn char_bbox(&self) -> bool {
        self.is_char_bbox
    }
}

/// The three categories `getCharUnicodeCategory` sorts a glyph's Unicode
/// by, as the anchored-else pattern reads it: a leading whitespace, a
/// nonspacing mark anywhere, or a format mark at the end — earliest match
/// wins, ties go in that order.
fn unicode_category(unicode: &str) -> (bool, bool, bool) {
    let chars: Vec<char> = unicode.chars().collect();
    if chars.is_empty() {
        return (false, false, false);
    }
    for (index, &ch) in chars.iter().enumerate() {
        if index == 0 && js_is_space(ch) {
            return (true, false, false);
        }
        if is_mark(ch) {
            return (false, true, false);
        }
        if index == chars.len() - 1 && is_format(ch) {
            return (false, false, true);
        }
    }
    (false, false, false)
}

/// JavaScript's `\s`, character for character.
pub(crate) fn js_is_space(ch: char) -> bool {
    matches!(
        ch,
        '\u{9}'
            | '\u{a}'
            | '\u{b}'
            | '\u{c}'
            | '\u{d}'
            | '\u{20}'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// \p{Mn}, the nonspacing marks, over the ranges a resume's scripts use.
fn is_mark(ch: char) -> bool {
    matches!(ch as u32,
        0x0300..=0x036f | 0x0483..=0x0489 | 0x0591..=0x05bd | 0x05bf | 0x05c1..=0x05c2
        | 0x05c4..=0x05c5 | 0x05c7 | 0x0610..=0x061a | 0x064b..=0x065f | 0x0670
        | 0x06d6..=0x06dc | 0x06df..=0x06e4 | 0x06e7..=0x06e8 | 0x06ea..=0x06ed
        | 0x0711 | 0x0730..=0x074a | 0x07a6..=0x07b0 | 0x07eb..=0x07f3 | 0x0816..=0x0819
        | 0x081b..=0x0823 | 0x0825..=0x0827 | 0x0829..=0x082d | 0x0859..=0x085b
        | 0x08e3..=0x0902 | 0x093a | 0x093c | 0x0941..=0x0948 | 0x094d | 0x0951..=0x0957
        | 0x0962..=0x0963 | 0x0981 | 0x09bc | 0x09c1..=0x09c4 | 0x09cd | 0x09e2..=0x09e3
        | 0x0a01..=0x0a02 | 0x0a3c | 0x0a41..=0x0a42 | 0x0a47..=0x0a48 | 0x0a4b..=0x0a4d
        | 0x0a51 | 0x0a70..=0x0a71 | 0x0a75 | 0x0a81..=0x0a82 | 0x0abc | 0x0ac1..=0x0ac5
        | 0x0ac7..=0x0ac8 | 0x0acd | 0x0ae2..=0x0ae3 | 0x0b01 | 0x0b3c | 0x0b3f
        | 0x0b41..=0x0b44 | 0x0b4d | 0x0b56 | 0x0b62..=0x0b63 | 0x0b82 | 0x0bc0
        | 0x0bcd | 0x0c00 | 0x0c3e..=0x0c40 | 0x0c46..=0x0c48 | 0x0c4a..=0x0c4d
        | 0x0c55..=0x0c56 | 0x0c62..=0x0c63 | 0x0c81 | 0x0cbc | 0x0cbf | 0x0cc6
        | 0x0ccc..=0x0ccd | 0x0ce2..=0x0ce3 | 0x0d01 | 0x0d41..=0x0d44 | 0x0d4d
        | 0x0d62..=0x0d63 | 0x0dca | 0x0dd2..=0x0dd4 | 0x0dd6 | 0x0e31
        | 0x0e34..=0x0e3a | 0x0e47..=0x0e4e | 0x0eb1 | 0x0eb4..=0x0eb9 | 0x0ebb..=0x0ebc
        | 0x0ec8..=0x0ecd | 0x0f18..=0x0f19 | 0x0f35 | 0x0f37 | 0x0f39 | 0x0f71..=0x0f7e
        | 0x0f80..=0x0f84 | 0x0f86..=0x0f87 | 0x0f8d..=0x0f97 | 0x0f99..=0x0fbc
        | 0x0fc6 | 0x102d..=0x1030 | 0x1032..=0x1037 | 0x1039..=0x103a | 0x103d..=0x103e
        | 0x1058..=0x1059 | 0x105e..=0x1060 | 0x1071..=0x1074 | 0x1082 | 0x1085..=0x1086
        | 0x108d | 0x109d | 0x135d..=0x135f | 0x1712..=0x1714 | 0x1732..=0x1734
        | 0x1752..=0x1753 | 0x1772..=0x1773 | 0x17b4..=0x17b5 | 0x17b7..=0x17bd
        | 0x17c6 | 0x17c9..=0x17d3 | 0x17dd | 0x180b..=0x180e | 0x18a9 | 0x1920..=0x1922
        | 0x1927..=0x1928 | 0x1932 | 0x1939..=0x193b | 0x1a17..=0x1a18 | 0x1a1b
        | 0x1a56 | 0x1a58..=0x1a5e | 0x1a60 | 0x1a62 | 0x1a65..=0x1a6c | 0x1a73..=0x1a7c
        | 0x1a7f | 0x1ab0..=0x1abe | 0x1b00..=0x1b03 | 0x1b34 | 0x1b36..=0x1b3a
        | 0x1b3c | 0x1b42 | 0x1b6b..=0x1b73 | 0x1b80..=0x1b81 | 0x1ba2..=0x1ba5
        | 0x1ba8..=0x1ba9 | 0x1bab..=0x1bad | 0x1be6 | 0x1be8..=0x1be9 | 0x1bed
        | 0x1bef..=0x1bf1 | 0x1c2c..=0x1c33 | 0x1c36..=0x1c37 | 0x1cd0..=0x1cd2
        | 0x1cd4..=0x1ce0 | 0x1ce2..=0x1ce8 | 0x1ced | 0x1cf4 | 0x1cf8..=0x1cf9
        | 0x1dc0..=0x1df5 | 0x1dfc..=0x1dff | 0x20d0..=0x20f0 | 0x2cef..=0x2cf1
        | 0x2d7f | 0x2de0..=0x2dff | 0x302a..=0x302d | 0x3099..=0x309a | 0xa66f..=0xa672
        | 0xa674..=0xa67d | 0xa69e..=0xa69f | 0xa6f0..=0xa6f1 | 0xa802 | 0xa806 | 0xa80b
        | 0xa825..=0xa826 | 0xa8c4 | 0xa8e0..=0xa8f1 | 0xa926 | 0xa92d | 0xa947..=0xa951
        | 0xa980..=0xa982 | 0xa9b3 | 0xa9b6..=0xa9b9 | 0xa9bc | 0xa9e5 | 0xaa29..=0xaa2e
        | 0xaa31..=0xaa32 | 0xaa35..=0xaa36 | 0xaa43 | 0xaa4c | 0xaa7c | 0xaab0 | 0xaab2..=0xaab4
        | 0xaab7..=0xaab8 | 0xaabe..=0xaabf | 0xaac1 | 0xaaec..=0xaaed | 0xaaf6 | 0xabe5
        | 0xabe8..=0xabe9 | 0xabed | 0xfb1e | 0xfe00..=0xfe0f | 0xfe20..=0xfe2f
        | 0x101fd | 0x102e0 | 0x10376..=0x1037a | 0x10a01..=0x10a03 | 0x10a05..=0x10a06
        | 0x10a0c..=0x10a0f | 0x10a38..=0x10a3a | 0x10a3f | 0x10ae5..=0x10ae6
        | 0x11001 | 0x11038..=0x11046 | 0x1107f..=0x11081 | 0x110b3..=0x110b6
        | 0x110b9..=0x110ba | 0x11100..=0x11102 | 0x11127..=0x1112b
        | 0x1112d..=0x11134 | 0x11173 | 0x11180..=0x11181 | 0x111b6..=0x111be
        | 0x111ca..=0x111cc | 0x1122f..=0x11231 | 0x11234 | 0x11236..=0x11237
        | 0x112df | 0x112e3..=0x112ea | 0x11300..=0x11301 | 0x1133c | 0x11340
        | 0x11366..=0x1136c | 0x11370..=0x11374 | 0x11438..=0x1143f
        | 0x11442..=0x11444 | 0x11446 | 0x1145e | 0x114b3..=0x114b8 | 0x114ba
        | 0x114bf..=0x114c0 | 0x114c2..=0x114c3 | 0x115b2..=0x115b5
        | 0x115bc..=0x115bd | 0x115bf..=0x115c0 | 0x115dc..=0x115dd
        | 0x11633..=0x1163a | 0x1163d | 0x1163f..=0x11640 | 0x116ab | 0x116ad
        | 0x116b0..=0x116b5 | 0x116b7 | 0x1171d..=0x1171f | 0x11722..=0x11725
        | 0x11727..=0x1172b | 0x11c30..=0x11c36 | 0x11c38..=0x11c3d | 0x11c3f
        | 0x11c92..=0x11ca7 | 0x11caa..=0x11cb0 | 0x11cb2..=0x11cb3
        | 0x11cb5..=0x11cb6 | 0x16af0..=0x16af4 | 0x16b30..=0x16b36
        | 0x1bc9d..=0x1bc9e | 0x1d167..=0x1d169 | 0x1d17b..=0x1d182
        | 0x1d185..=0x1d18b | 0x1d1aa..=0x1d1ad | 0x1d242..=0x1d244
        | 0x1da00..=0x1da36 | 0x1da3b..=0x1da6c | 0x1da75 | 0x1da84
        | 0x1da9b..=0x1da9f | 0x1daa1..=0x1daaf | 0x1e8d0..=0x1e8d6
        | 0xe0001 | 0xe0020..=0xe007f | 0xe0100..=0xe01ef)
}

/// \p{Cf}, the format characters.
fn is_format(ch: char) -> bool {
    matches!(ch as u32,
        0x00ad | 0x0600..=0x0605 | 0x061c | 0x06dd | 0x070f | 0x180e | 0x200b..=0x200f
        | 0x202a..=0x202e | 0x2060..=0x2064 | 0x2066..=0x206f | 0xfeff | 0xfff9..=0xfffb
        | 0x110bd | 0x110cd | 0x13430..=0x13438 | 0x1bc9d | 0x1bc9e | 0x1bca0..=0x1bca3
        | 0x1d173..=0x1d17a | 0xe0001 | 0xe0020..=0xe007f)
}

fn glyphlist_lookup(name: &str) -> Option<u32> {
    GLYPHS_UNICODE
        .binary_search_by(|(key, _)| key.cmp(&name))
        .ok()
        .map(|index| GLYPHS_UNICODE[index].1)
}

/// `getUnicodeForGlyph`: the map first, then a `uniXXXX`/`uXXXX{XX}` name
/// whose hex digits are upper-case — leading digits only, as `parseInt`
/// reads them.
fn unicode_for_glyph(name: &str) -> i64 {
    if let Some(value) = glyphlist_lookup(name) {
        return i64::from(value);
    }
    if name.is_empty() {
        return -1;
    }
    let bytes = name.as_bytes();
    if bytes[0] != b'u' {
        return -1;
    }
    let hex = if name.len() == 7 && bytes[1] == b'n' && bytes[2] == b'i' {
        &name[3..]
    } else if (5..=7).contains(&name.len()) {
        &name[1..]
    } else {
        return -1;
    };
    if hex != hex.to_uppercase() {
        return -1;
    }
    let digits: String = hex.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    if digits.is_empty() {
        return -1;
    }
    match i64::from_str_radix(&digits, 16) {
        Ok(value) if value >= 0 => value,
        _ => -1,
    }
}

/// `_simpleFontToUnicode`, including the second pass some `C123` glyph
/// names force.
fn simple_font_to_unicode(properties: &SimpleProperties) -> HashMap<u32, String> {
    let mut encoding = properties.default_encoding.clone();
    for (code, glyph_name) in &properties.differences {
        if glyph_name == ".notdef" {
            continue;
        }
        let index = *code as usize;
        if index >= encoding.len() {
            encoding.resize(index + 1, String::new());
        }
        encoding[index] = glyph_name.clone();
    }
    let mut out: HashMap<u32, String> = HashMap::new();
    for (code, glyph_name) in encoding.iter().enumerate() {
        if glyph_name.is_empty() {
            continue;
        }
        if let Some(value) = glyphlist_lookup(glyph_name) {
            if let Some(ch) = char::from_u32(value) {
                out.insert(code as u32, ch.to_string());
            }
            continue;
        }
        let mut code_value: i64 = 0;
        let bytes = glyph_name.as_bytes();
        match bytes[0] {
            b'G' if glyph_name.len() == 3 => {
                code_value = i64::from_str_radix(&glyph_name[1..], 16).unwrap_or(-1);
            }
            b'g' if glyph_name.len() == 5 => {
                code_value = i64::from_str_radix(&glyph_name[1..], 16).unwrap_or(-1);
            }
            b'C' | b'c' if (3..=4).contains(&glyph_name.len()) => {
                let digits = &glyph_name[1..];
                if properties.force {
                    code_value = i64::from_str_radix(digits, 16).unwrap_or(-1);
                } else {
                    // Usually decimal, but some files hold hex: re-parse the
                    // whole encoding in hex mode, as pdf.js does.
                    code_value = digits.parse::<i64>().unwrap_or(-1);
                    let as_hex = digits.chars().take_while(|c| c.is_ascii_hexdigit()).count()
                        == digits.len()
                        && !digits.is_empty();
                    if digits.parse::<i64>().is_err() && as_hex {
                        let mut rebuilt = properties.clone();
                        rebuilt.force = true;
                        return simple_font_to_unicode(&rebuilt);
                    }
                }
            }
            b'u' => {
                let value = unicode_for_glyph(glyph_name);
                if value != -1 {
                    code_value = value;
                }
            }
            _ => {
                if matches!(glyph_name.as_str(), "f_h" | "f_t" | "T_h") {
                    out.insert(code as u32, glyph_name.replace('_', ""));
                    continue;
                }
            }
        }
        if code_value > 0 && code_value <= 0x10ffff {
            if properties.base_encoding_name.is_some() && code_value == code as i64 {
                if let Some(base) = properties.base_encoding {
                    if let Some(name) = base.get(code) {
                        if !name.is_empty() {
                            let value = glyphlist_lookup(name).unwrap_or(0);
                            if let Some(ch) = char::from_u32(value) {
                                out.insert(code as u32, ch.to_string());
                                continue;
                            }
                        }
                    }
                }
            }
            if let Some(ch) = char::from_u32(code_value as u32) {
                out.insert(code as u32, ch.to_string());
            }
        }
    }
    out
}

#[derive(Clone)]
struct SimpleProperties {
    default_encoding: Vec<String>,
    differences: HashMap<u64, String>,
    base_encoding_name: Option<String>,
    base_encoding: Option<&'static [&'static str]>,
    force: bool,
}

/// The glyph names an encoding table holds, as owned strings.
fn encoding_names(table: &[&str]) -> Vec<String> {
    table.iter().map(|name| (*name).to_string()).collect()
}

fn encoding_table(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "WinAnsiEncoding" => Some(WIN_ANSI_ENCODING),
        "StandardEncoding" => Some(STANDARD_ENCODING),
        "MacRomanEncoding" => Some(MAC_ROMAN_ENCODING),
        "SymbolSetEncoding" => Some(SYMBOL_SET_ENCODING),
        "ZapfDingbatsEncoding" => Some(ZAPF_DINGBATS_ENCODING),
        "ExpertEncoding" => Some(EXPERT_ENCODING),
        "MacExpertEncoding" => Some(MAC_EXPERT_ENCODING),
        _ => None,
    }
}

/// `extractDataStructures`' encoding decision: the three base encodings
/// that survive, else the fallbacks by font kind.
fn default_encoding(
    base_encoding_name: Option<&str>,
    flags: u32,
    type_name: &str,
    font_name: &str,
    non_embedded: bool,
    symbols_name: bool,
) -> Vec<String> {
    if let Some(name) = base_encoding_name {
        if let Some(table) = encoding_table(name) {
            return encoding_names(table);
        }
    }
    let nonsymbolic = flags & 32 != 0;
    let symbolic = flags & 4 != 0;
    let mut table = STANDARD_ENCODING;
    if type_name == "TrueType" && !nonsymbolic {
        table = WIN_ANSI_ENCODING;
    }
    if symbolic || symbols_name {
        table = MAC_ROMAN_ENCODING;
        if non_embedded {
            if font_name.contains("Symbol") {
                table = SYMBOL_SET_ENCODING;
            } else if font_name.contains("Dingbats") {
                table = ZAPF_DINGBATS_ENCODING;
            } else if font_name.contains("Wingdings") {
                table = WIN_ANSI_ENCODING;
            }
        }
    }
    encoding_names(table)
}

fn is_serif_font(base_font_name: &str) -> bool {
    let without_style = base_font_name.split('-').next().unwrap_or(base_font_name);
    SERIF_FONTS.contains(&without_style) || without_style.to_lowercase().contains("serif")
}

fn is_symbols_font(name: &str) -> bool {
    SYMBOLS_FONTS.contains(&name)
}

/// `getBaseFontMetrics`: the standard font's metrics, by glyph name, with
/// a mono font's fixed width beside them.
fn base_font_metrics(name: &str) -> (Option<i64>, &'static [(&'static str, i64)]) {
    let lookup = STD_FONT_MAP
        .binary_search_by(|(key, _)| key.cmp(&name))
        .ok()
        .map(|index| STD_FONT_MAP[index].1)
        .unwrap_or(name);
    let mut lookup = lookup.to_string();
    let known = METRICS_MONO.iter().any(|(key, _)| *key == lookup)
        || METRICS_GLYPH.iter().any(|(key, _)| *key == lookup);
    if !known {
        lookup = if is_serif_font(name) {
            "Times-Roman".to_string()
        } else {
            "Helvetica".to_string()
        };
    }
    if let Some((_, width)) = METRICS_MONO.iter().find(|(key, _)| *key == lookup) {
        return (Some(*width), &[]);
    }
    let table = METRICS_GLYPH
        .iter()
        .find(|(key, _)| *key == lookup)
        .map(|(_, table)| *table)
        .unwrap_or(&[]);
    (None, table)
}

/// `buildCharCodeToWidth`: a byte's width from the differences first, then
/// the encoding's glyph name, both looked up in the metrics table.
fn char_code_to_width(
    metrics: &[(&str, i64)],
    differences: &HashMap<u64, String>,
    encoding: &[String],
) -> HashMap<u64, i64> {
    let mut widths = HashMap::new();
    let in_metrics = |name: &String| {
        metrics
            .iter()
            .find(|(key, _)| *key == name.as_str())
            .map(|(_, width)| *width)
    };
    for code in 0..256u32 {
        // Differences first, but only when the name has a metric; otherwise
        // the encoding's name is tried (pdf.js's `widthsByGlyphName[...]`
        // truthy check).
        let width = differences
            .get(&u64::from(code))
            .and_then(in_metrics)
            .or_else(|| encoding.get(code as usize).and_then(in_metrics));
        if let Some(width) = width {
            widths.insert(u64::from(code), width);
        }
    }
    widths
}

/// Reads a `/ToUnicode` CMap stream: the `bfchar` and `bfrange` blocks.
fn read_to_unicode(bytes: &[u8]) -> HashMap<u32, String> {
    let text = String::from_utf8_lossy(bytes);
    let lower = text.to_ascii_lowercase();
    let mut map: HashMap<u32, String> = HashMap::new();
    let mut cursor = 0usize;
    while let Some(found) = lower[cursor..].find("beginbf") {
        let start = cursor + found + "begin".len();
        let kind = lower[start..(start + 6).min(lower.len())].to_string();
        let block_end = lower[start..]
            .find("endbf")
            .map(|at| start + at)
            .unwrap_or(lower.len());
        let block = text[start..block_end].to_string();
        match kind.as_str() {
            "bfchar" => {
                let tokens = hex_sequences(&block);
                let mut tokens = tokens.into_iter();
                while let (Some(src), Some(dst)) = (tokens.next(), tokens.next()) {
                    if let Some(code) = bytes_to_code(&src) {
                        map.insert(code, utf16be_to_string(&dst));
                    }
                }
            }
            "bfrange" => {
                let tokens = hex_sequences(&block);
                let mut tokens = tokens.into_iter();
                while let (Some(lo), Some(hi)) = (tokens.next(), tokens.next()) {
                    let (Some(lo_code), Some(hi_code)) = (bytes_to_code(&lo), bytes_to_code(&hi))
                    else {
                        break;
                    };
                    let next = tokens.next();
                    if next
                        .as_ref()
                        .is_some_and(|item| item.first() == Some(&b'['))
                    {
                        let mut dsts: Vec<Vec<u8>> = Vec::new();
                        for token in tokens.by_ref() {
                            if token.first() == Some(&b']') {
                                break;
                            }
                            dsts.push(token);
                        }
                        for (offset, dst) in dsts.iter().enumerate() {
                            let code = lo_code + offset as u32;
                            if code > hi_code {
                                break;
                            }
                            map.insert(code, utf16be_to_string(dst));
                        }
                    } else if let Some(dst) = next {
                        let mut current = utf16be_to_string(&dst);
                        let mut code = lo_code;
                        while code <= hi_code {
                            map.insert(code, current.clone());
                            code += 1;
                            if code > hi_code {
                                break;
                            }
                            increment_utf16be(&mut current);
                        }
                    } else {
                        break;
                    }
                }
            }
            _ => {}
        }
        cursor = block_end.max(cursor + 1);
    }
    map
}

/// The `<…>` sequences of a CMap block, in order; `[` and `]` are their
/// own tokens so array destinations group.
fn hex_sequences(block: &str) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut chars = block.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '<' {
            let mut hex = String::new();
            for ch in chars.by_ref() {
                if ch == '>' {
                    break;
                }
                if ch.is_ascii_hexdigit() {
                    hex.push(ch);
                }
            }
            if hex.len() % 2 == 1 {
                hex.insert(0, '0');
            }
            let mut bytes = Vec::with_capacity(hex.len() / 2);
            for pair in hex.as_bytes().chunks(2) {
                let text = std::str::from_utf8(pair).unwrap_or("00");
                bytes.push(u8::from_str_radix(text, 16).unwrap_or(0));
            }
            out.push(bytes);
        } else if ch == '[' {
            out.push(vec![b'[']);
        } else if ch == ']' {
            out.push(vec![b']']);
        }
    }
    out
}

fn bytes_to_code(bytes: &[u8]) -> Option<u32> {
    let mut code = 0u32;
    for &byte in bytes {
        code = (code << 8) | u32::from(byte);
    }
    Some(code)
}

/// A CMap destination as a string: bytes are UTF-16BE, an odd length pads
/// in front, surrogate pairs join.
fn utf16be_to_string(bytes: &[u8]) -> String {
    let mut padded: Vec<u8>;
    let bytes = if !bytes.len().is_multiple_of(2) {
        padded = vec![0u8];
        padded.extend_from_slice(bytes);
        &padded
    } else {
        bytes
    };
    let mut units: Vec<u16> = Vec::with_capacity(bytes.len() / 2);
    let (pairs, _rest) = bytes.as_chunks::<2>();
    let mut iter = pairs.iter();
    while let Some(pair) = iter.next() {
        let unit = (u16::from(pair[0]) << 8) | u16::from(pair[1]);
        if (0xd800..0xdc00).contains(&unit) {
            if let Some(next) = iter.next() {
                let low = (u16::from(next[0]) << 8) | u16::from(next[1]);
                let joined = 0x10000 + ((u32::from(unit & 0x3ff) << 10) | u32::from(low & 0x3ff));
                if let Some(ch) = char::from_u32(joined) {
                    let mut buf = [0u16; 2];
                    let encoded = ch.encode_utf16(&mut buf);
                    units.extend_from_slice(encoded);
                    continue;
                }
            }
            units.push(unit);
        } else {
            units.push(unit);
        }
    }
    String::from_utf16_lossy(&units)
}

/// `bfrange`'s sequential destinations: add one, carrying left, as the
/// CMap specification says.
fn increment_utf16be(text: &mut String) {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    let mut index = units.len();
    while index > 0 {
        index -= 1;
        let value = u32::from(units[index]) + 1;
        if value > 0xffff {
            units[index] = 0;
            continue;
        }
        units[index] = value as u16;
        break;
    }
    *text = String::from_utf16_lossy(&units);
}

/// How a font is read, given the file's objects.
pub(crate) struct FontReader<'a> {
    pdf: &'a Pdf,
    cache: HashMap<(u32, u16), Option<Font>>,
}

impl<'a> FontReader<'a> {
    pub(crate) fn new(pdf: &'a Pdf) -> FontReader<'a> {
        FontReader {
            pdf,
            cache: HashMap::new(),
        }
    }

    /// `loadFont`: the named resource, translated once per reference.
    /// `None` means the resource is missing: pdf.js warns and skips the
    /// text that wanted it.
    pub(crate) fn load(&mut self, resources: &Dict, name: &str) -> Option<Font> {
        let font_res = match resources.get("Font") {
            Some(Obj::Dict(dict)) => dict.clone(),
            _ => return self.fallback_font(),
        };
        let reference = match font_res.get(name) {
            Some(Obj::Ref(number, gen)) => (*number, *gen),
            // `loadFont` in pdf.js falls back to its default Helvetica when
            // the name is not in the resources; a missing /Font dict does
            // the same.
            _ => return self.fallback_font(),
        };
        self.load_ref(reference)
    }

    /// pdf.js's `fallbackFontDict`: Helvetica with WinAnsiEncoding, used
    /// whenever a font cannot be resolved.
    fn fallback_font(&mut self) -> Option<Font> {
        let mut dict = Dict::default();
        dict.set("BaseFont".to_string(), Obj::Name("Helvetica".to_string()));
        dict.set("Subtype".to_string(), Obj::Name("FallbackType".to_string()));
        dict.set(
            "Encoding".to_string(),
            Obj::Name("WinAnsiEncoding".to_string()),
        );
        self.translate(&Obj::Dict(dict)).ok()
    }

    /// The same, by reference — an ExtGState `/Font` entry holds one.
    pub(crate) fn load_ref(&mut self, reference: (u32, u16)) -> Option<Font> {
        if let Some(font) = self.cache.get(&reference) {
            return font.as_ref().map(clone_font);
        }
        let fetched = self.pdf.fetch(reference.0, reference.1).ok();
        let font = fetched
            .and_then(|object| self.translate(&object).ok())
            .or_else(|| self.fallback_font());
        self.cache.insert(reference, font.as_ref().map(clone_font));
        font
    }

    /// `translateFont`, over the paths a resume file takes: a standard
    /// font without a descriptor, a simple font with one, a composite
    /// Type0, and a Type3.
    fn translate(&mut self, object: &Obj) -> Result<Font, ResumeError> {
        let Obj::Dict(base_dict) = object else {
            return Err(bad_pdf());
        };
        let subtype = match base_dict.get("Subtype") {
            Some(Obj::Name(name)) => name.clone(),
            _ => return Err(bad_pdf()),
        };
        if subtype == "Type3" {
            return self.translate_type3(base_dict);
        }
        let mut dict = base_dict.clone();
        let mut composite = false;
        if subtype == "Type0" {
            // Identity-H/V is the encoding a resume file uses; anything
            // else needs a built-in CMap file this reader has not.
            match base_dict.get("Encoding") {
                Some(Obj::Name(name)) if name == "Identity-H" || name == "Identity-V" => {}
                _ => return Err(bad_pdf()),
            }
            let descendants = match base_dict.get("DescendantFonts") {
                Some(Obj::Array(items)) if !items.is_empty() => items[0].clone(),
                Some(value) => value.clone(),
                None => return Err(bad_pdf()),
            };
            let Obj::Dict(descendant) = self.pdf.resolve(&descendants).clone() else {
                return Err(bad_pdf());
            };
            dict = descendant;
            composite = true;
        }
        let first_char = match dict.get("FirstChar") {
            Some(Obj::Int(value)) if *value >= 0 => *value as u32,
            _ => 0,
        };
        let type_name = match dict.get("Subtype") {
            Some(Obj::Name(name)) => name.clone(),
            _ => subtype.clone(),
        };
        let descriptor = dict.get("FontDescriptor").cloned();
        let (_flags, base_encoding_name, differences, encoding) =
            self.structures(base_dict, &dict, &type_name, descriptor.as_ref());

        let (default_width, widths) = match descriptor.as_ref() {
            Some(descriptor) => {
                self.widths_with_descriptor(&dict, descriptor, composite, &encoding, &differences)?
            }
            None => {
                let base_font = base_font_name(base_dict).replace([',', '_'], "-");
                let (mono, metrics) = base_font_metrics(&base_font);
                match base_dict.get("Widths") {
                    Some(Obj::Array(items)) => {
                        let mut widths = HashMap::new();
                        for (slot, item) in items.iter().enumerate() {
                            if let Obj::Int(width) = item {
                                widths.insert(u64::from(first_char + slot as u32), *width);
                            }
                        }
                        (mono.unwrap_or(0), widths)
                    }
                    _ => (
                        mono.unwrap_or(0),
                        char_code_to_width(metrics, &differences, &encoding),
                    ),
                }
            }
        };

        let base_properties = SimpleProperties {
            default_encoding: encoding.clone(),
            differences: differences.clone(),
            base_encoding_name: base_encoding_name.clone(),
            base_encoding: base_encoding_name.as_deref().and_then(encoding_table),
            force: false,
        };
        let to_unicode = self.to_unicode(
            dict.get("ToUnicode").or_else(|| base_dict.get("ToUnicode")),
            composite,
            &base_properties,
            &differences,
            &encoding,
            base_encoding_name.as_deref(),
        )?;
        let font_matrix = font_matrix_of(&dict);
        let missing_file = match descriptor.as_ref() {
            Some(descriptor) => !has_font_file(descriptor),
            // Without a descriptor pdf.js still fetches the standard font
            // data, and with no `standardFontDataUrl` that always fails.
            None => true,
        };
        Ok(Font {
            widths,
            default_width,
            to_unicode,
            composite,
            missing_file,
            type1: type_name == "Type1",
            differences,
            default_encoding: encoding,
            space_width: None,
            font_matrix,
            type3: false,
            type3_bbox: None,
            is_char_bbox: false,
        })
    }

    /// A Type3 font: no program to read, its own matrix for the size.
    fn translate_type3(&mut self, dict: &Dict) -> Result<Font, ResumeError> {
        let first_char = match dict.get("FirstChar") {
            Some(Obj::Int(value)) if *value >= 0 => *value as u32,
            _ => 0,
        };
        let (_flags, base_encoding_name, differences, encoding) =
            self.structures(dict, dict, "Type3", None);
        let default_width = 0;
        let mut widths = HashMap::new();
        if let Some(Obj::Array(items)) = dict.get("Widths") {
            for (slot, item) in items.iter().enumerate() {
                if let Obj::Int(width) = item {
                    widths.insert(u64::from(first_char + slot as u32), *width);
                }
            }
        }
        let base_properties = SimpleProperties {
            default_encoding: encoding.clone(),
            differences: differences.clone(),
            base_encoding_name: base_encoding_name.clone(),
            base_encoding: base_encoding_name.as_deref().and_then(encoding_table),
            force: false,
        };
        let to_unicode = self.to_unicode(
            dict.get("ToUnicode"),
            false,
            &base_properties,
            &differences,
            &encoding,
            base_encoding_name.as_deref(),
        )?;
        Ok(Font {
            widths,
            default_width,
            to_unicode,
            composite: false,
            missing_file: false,
            type1: false,
            differences,
            default_encoding: encoding,
            space_width: None,
            font_matrix: font_matrix_of(dict),
            type3: true,
            type3_bbox: bbox_of(dict),
            is_char_bbox: false,
        })
    }

    /// `extractDataStructures`: differences, the surviving base encoding,
    /// and the flags the fallbacks hang on.
    fn structures(
        &self,
        base_dict: &Dict,
        dict: &Dict,
        type_name: &str,
        descriptor: Option<&Obj>,
    ) -> (u32, Option<String>, HashMap<u64, String>, Vec<String>) {
        let mut base_encoding_name = None;
        let mut differences: HashMap<u64, String> = HashMap::new();
        match base_dict.get("Encoding").or_else(|| dict.get("Encoding")) {
            Some(Obj::Name(name)) => {
                base_encoding_name = Some(name.clone());
            }
            Some(Obj::Dict(encoding_dict)) => {
                if let Some(Obj::Name(name)) = encoding_dict.get("BaseEncoding") {
                    base_encoding_name = Some(name.clone());
                }
                if let Some(Obj::Array(items)) = encoding_dict.get("Differences") {
                    let mut index = 0u64;
                    for item in items {
                        match item {
                            Obj::Int(value) if *value >= 0 => index = *value as u64,
                            Obj::Name(name) => {
                                differences.insert(index, name.clone());
                                index += 1;
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
        if !matches!(
            base_encoding_name.as_deref(),
            Some("MacRomanEncoding") | Some("MacExpertEncoding") | Some("WinAnsiEncoding")
        ) {
            base_encoding_name = None;
        }
        let base_font = base_font_name(base_dict).replace([',', '_'], "-");
        let font_family = base_font.split('-').next().unwrap_or("").to_string();
        let symbols_name = is_symbols_font(&font_family);
        let non_embedded = match descriptor {
            Some(descriptor) => !has_font_file(descriptor),
            None => true,
        };
        // Ignore an incorrectly specified named encoding for non-embedded
        // symbol fonts (issue16464): /Symbol with /WinAnsiEncoding still
        // gets the Symbol set.
        if base_encoding_name.is_some() && non_embedded && symbols_name {
            base_encoding_name = None;
        }
        // The descriptor's own flags when there is one, the simulated
        // set when there is not.
        let mut flags: u32 = match descriptor {
            Some(Obj::Dict(descriptor)) => match descriptor.get("Flags") {
                Some(Obj::Int(value)) if *value >= 0 => *value as u32,
                _ => 0,
            },
            _ => 0,
        };
        if descriptor.is_none() {
            flags = 0;
            if is_serif_font(&font_family) {
                flags |= 2;
            }
            if base_font_metrics(&base_font).0.is_some() {
                flags |= 1;
            }
            if symbols_name {
                flags |= 4;
            } else {
                flags |= 32;
            }
        }
        let encoding = default_encoding(
            base_encoding_name.as_deref(),
            flags,
            type_name,
            &base_font,
            non_embedded,
            symbols_name,
        );
        (flags, base_encoding_name, differences, encoding)
    }

    /// `extractWidths` for a font with a descriptor: the `/W` table of a
    /// composite, the `/Widths` array of a simple one, the standard
    /// metrics when neither is there.
    fn widths_with_descriptor(
        &self,
        dict: &Dict,
        descriptor: &Obj,
        composite: bool,
        encoding: &[String],
        differences: &HashMap<u64, String>,
    ) -> Result<(i64, HashMap<u64, i64>), ResumeError> {
        if composite {
            let default = match dict.get("DW") {
                Some(Obj::Int(value)) if *value > 0 => *value,
                _ => 1000,
            };
            let mut widths = HashMap::new();
            if let Some(Obj::Array(items)) = dict.get("W") {
                let mut i = 0;
                while i < items.len() {
                    let start = match self.pdf.resolve(&items[i]) {
                        Obj::Int(value) if *value >= 0 => *value as u64,
                        _ => break,
                    };
                    i += 1;
                    if i >= items.len() {
                        break;
                    }
                    match self.pdf.resolve(&items[i]) {
                        Obj::Array(group) => {
                            for (offset, item) in group.iter().enumerate() {
                                if let Obj::Int(width) = self.pdf.resolve(item) {
                                    widths.insert(start + offset as u64, *width);
                                }
                            }
                            i += 1;
                        }
                        Obj::Int(last) if *last >= start as i64 => {
                            i += 1;
                            if i >= items.len() {
                                break;
                            }
                            if let Obj::Int(width) = self.pdf.resolve(&items[i]) {
                                for code in start..=*last as u64 {
                                    widths.insert(code, *width);
                                }
                            }
                            i += 1;
                        }
                        _ => break,
                    }
                }
            }
            return Ok((default, widths));
        }
        if let Some(Obj::Array(items)) = dict.get("Widths") {
            let first = match dict.get("FirstChar") {
                Some(Obj::Int(value)) if *value >= 0 => *value as u64,
                _ => 0,
            };
            let mut widths = HashMap::new();
            for (slot, item) in items.iter().enumerate() {
                if let Obj::Int(width) = item {
                    widths.insert(first + slot as u64, *width);
                }
            }
            let missing = match descriptor {
                Obj::Dict(descriptor) => match descriptor.get("MissingWidth") {
                    Some(Obj::Int(value)) => *value,
                    _ => 0,
                },
                _ => 0,
            };
            return Ok((missing, widths));
        }
        let base_font = base_font_name(dict).replace([',', '_'], "-");
        let (mono, metrics) = base_font_metrics(&base_font);
        Ok((
            mono.unwrap_or(0),
            char_code_to_width(metrics, differences, encoding),
        ))
    }

    /// The Unicode map of a font: the file's own when it has one (with the
    /// encoding's glyph names filling its gaps), the encoding's glyph names
    /// when it is simple, the code itself when it is composite.
    fn to_unicode(
        &self,
        object: Option<&Obj>,
        composite: bool,
        properties: &SimpleProperties,
        _differences: &HashMap<u64, String>,
        _encoding: &[String],
        _base_encoding_name: Option<&str>,
    ) -> Result<ToUnicode, ResumeError> {
        // pdf.js's Dict.get resolves references; a /ToUnicode 7 0 R arrives
        // here as a Ref and must be followed to its stream.
        let included = match object.map(|value| self.pdf.resolve(value).clone()) {
            Some(Obj::Stream(_, raw)) => {
                let map = read_to_unicode(&raw);
                if map.is_empty() {
                    None
                } else {
                    Some(map)
                }
            }
            Some(Obj::Name(name)) if name == "Identity-H" || name == "Identity-V" => {
                Some((0..=0xffff).fold(HashMap::new(), |mut map, code| {
                    if let Some(ch) = char::from_u32(code) {
                        map.insert(code, ch.to_string());
                    }
                    map
                }))
            }
            _ => None,
        };
        if let Some(mut map) = included {
            let has_encoding =
                properties.base_encoding_name.is_some() || !properties.differences.is_empty();
            if !composite && has_encoding {
                // `fallbackToUnicode`: the simple map fills the gaps an
                // incomplete ToUnicode left (issue8229).
                let simple = simple_font_to_unicode(properties);
                for (code, value) in simple {
                    map.entry(code).or_insert(value);
                }
            }
            return Ok(ToUnicode::Map(map));
        }
        if !composite {
            return Ok(ToUnicode::Map(simple_font_to_unicode(properties)));
        }
        Ok(ToUnicode::Identity(0, 0xffff))
    }
}

fn font_matrix_of(dict: &Dict) -> [f64; 6] {
    match dict.get("FontMatrix") {
        Some(Obj::Array(items)) if items.len() == 6 => {
            let mut matrix = [0.001, 0.0, 0.0, 0.001, 0.0, 0.0];
            for (slot, item) in items.iter().enumerate() {
                matrix[slot] = match item {
                    Obj::Int(value) => *value as f64,
                    Obj::Real(value) => *value,
                    _ => 0.0,
                };
            }
            matrix
        }
        _ => [0.001, 0.0, 0.0, 0.001, 0.0, 0.0],
    }
}

fn bbox_of(dict: &Dict) -> Option<[f64; 4]> {
    match dict.get("FontBBox") {
        Some(Obj::Array(items)) if items.len() == 4 => {
            let mut bbox = [0.0; 4];
            for (slot, item) in items.iter().enumerate() {
                bbox[slot] = match item {
                    Obj::Int(value) => *value as f64,
                    Obj::Real(value) => *value,
                    _ => 0.0,
                };
            }
            Some(bbox)
        }
        _ => None,
    }
}

fn base_font_name(dict: &Dict) -> String {
    match dict.get("BaseFont") {
        Some(Obj::Name(name)) => name.clone(),
        _ => String::new(),
    }
}

fn has_font_file(descriptor: &Obj) -> bool {
    match descriptor {
        Obj::Dict(dict) => matches!(
            dict.get("FontFile")
                .or_else(|| dict.get("FontFile2"))
                .or_else(|| dict.get("FontFile3")),
            Some(Obj::Stream(..))
        ),
        _ => false,
    }
}

/// Clones a font for a caller that keeps it.
fn clone_font(font: &Font) -> Font {
    Font {
        widths: font.widths.clone(),
        default_width: font.default_width,
        to_unicode: match &font.to_unicode {
            ToUnicode::Map(map) => ToUnicode::Map(map.clone()),
            ToUnicode::Identity(low, high) => ToUnicode::Identity(*low, *high),
        },
        composite: font.composite,
        missing_file: font.missing_file,
        type1: font.type1,
        differences: font.differences.clone(),
        default_encoding: font.default_encoding.clone(),
        space_width: font.space_width,
        font_matrix: font.font_matrix,
        type3: font.type3,
        type3_bbox: font.type3_bbox,
        is_char_bbox: font.is_char_bbox,
    }
}
