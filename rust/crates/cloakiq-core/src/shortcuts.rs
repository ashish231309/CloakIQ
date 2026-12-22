//! The keyboard shortcuts that work while another window has the focus.
//!
//! Ported from `electron/hotkeys.ts` and `src/lib/shortcuts.ts`. The eight
//! actions can be rebound; moving and resizing the window, and three older
//! aliases, cannot.

use std::collections::BTreeMap;

use crate::json::Value;

/// Something a shortcut can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    /// Capture the screen and answer what is on it.
    CaptureAndSolve,
    /// Answer what was just said, or what was captured.
    Solve,
    ToggleVisibility,
    StartOver,
    /// Go to the newest answer.
    NextQuestion,
    /// Send what has been said so far.
    ManualSend,
    /// The answer before this one.
    PrevQuestion,
    /// The answer after this one.
    NextQuestionPage,
}

impl Action {
    pub const ALL: [Action; 8] = [
        Action::CaptureAndSolve,
        Action::Solve,
        Action::ToggleVisibility,
        Action::StartOver,
        Action::NextQuestion,
        Action::ManualSend,
        Action::PrevQuestion,
        Action::NextQuestionPage,
    ];

    /// The name the binding is stored under.
    pub fn key(self) -> &'static str {
        match self {
            Action::CaptureAndSolve => "captureAndSolve",
            Action::Solve => "solve",
            Action::ToggleVisibility => "toggleVisibility",
            Action::StartOver => "startOver",
            Action::NextQuestion => "nextQuestion",
            Action::ManualSend => "manualSend",
            Action::PrevQuestion => "prevQuestion",
            Action::NextQuestionPage => "nextQuestionPage",
        }
    }

    pub fn from_key(key: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|action| action.key() == key)
    }

    /// What the settings screen calls it.
    pub fn label(self) -> &'static str {
        match self {
            Action::CaptureAndSolve => "Screenshot",
            Action::Solve => "Ask AI",
            Action::ToggleVisibility => "Show / Hide",
            Action::StartOver => "Start Over",
            Action::NextQuestion => "Latest Answer",
            Action::ManualSend => "Send to AI",
            Action::PrevQuestion => "Previous Answer",
            Action::NextQuestionPage => "Next Answer",
        }
    }

    /// The binding a new installation starts with.
    pub fn default_accelerator(self) -> &'static str {
        match self {
            Action::CaptureAndSolve => "CommandOrControl+E",
            Action::Solve => "CommandOrControl+Return",
            Action::ToggleVisibility => "CommandOrControl+B",
            Action::StartOver => "CommandOrControl+G",
            Action::NextQuestion => "CommandOrControl+N",
            Action::ManualSend => "CommandOrControl+0",
            Action::PrevQuestion => "CommandOrControl+8",
            Action::NextQuestionPage => "CommandOrControl+2",
        }
    }
}

/// The bindings of the eight actions. Every action always has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcuts {
    bindings: BTreeMap<Action, String>,
}

impl Default for Shortcuts {
    fn default() -> Self {
        let mut bindings = BTreeMap::new();
        for action in Action::ALL {
            bindings.insert(action, action.default_accelerator().to_string());
        }
        Shortcuts { bindings }
    }
}

impl Shortcuts {
    pub fn get(&self, action: Action) -> &str {
        self.bindings
            .get(&action)
            .map_or_else(|| action.default_accelerator(), String::as_str)
    }

    pub fn set(&mut self, action: Action, accelerator: impl Into<String>) {
        self.bindings.insert(action, accelerator.into());
    }

    /// Reads the stored bindings over the defaults, so a store written
    /// before an action existed still gets that action's default.
    pub fn from_json(value: &Value) -> Shortcuts {
        let mut shortcuts = Shortcuts::default();
        for (key, member) in value.as_object().unwrap_or_default() {
            if let (Some(action), Some(accelerator)) = (Action::from_key(key), member.as_str()) {
                if !accelerator.is_empty() {
                    shortcuts.set(action, accelerator);
                }
            }
        }
        shortcuts
    }

    pub fn to_json(&self) -> Value {
        Value::Object(
            Action::ALL
                .into_iter()
                .map(|action| (action.key().to_string(), Value::from(self.get(action))))
                .collect(),
        )
    }
}

/// How many pixels one press moves the window.
pub const MOVE_STEP: i32 = 25;
/// How many pixels one press grows or shrinks the window.
pub const RESIZE_STEP: i32 = 50;

/// Moving and resizing the window, which cannot be rebound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fixed {
    MoveUp,
    MoveDown,
    MoveLeft,
    MoveRight,
    ResizeUp,
    ResizeDown,
    ResizeLeft,
    ResizeRight,
}

impl Fixed {
    pub const ALL: [Fixed; 8] = [
        Fixed::MoveUp,
        Fixed::MoveDown,
        Fixed::MoveLeft,
        Fixed::MoveRight,
        Fixed::ResizeUp,
        Fixed::ResizeDown,
        Fixed::ResizeLeft,
        Fixed::ResizeRight,
    ];

    pub fn accelerator(self) -> &'static str {
        match self {
            Fixed::MoveUp => "CommandOrControl+Up",
            Fixed::MoveDown => "CommandOrControl+Down",
            Fixed::MoveLeft => "CommandOrControl+Left",
            Fixed::MoveRight => "CommandOrControl+Right",
            Fixed::ResizeUp => "CommandOrControl+Shift+Up",
            Fixed::ResizeDown => "CommandOrControl+Shift+Down",
            Fixed::ResizeLeft => "CommandOrControl+Shift+Left",
            Fixed::ResizeRight => "CommandOrControl+Shift+Right",
        }
    }

    /// What the press does, as `(dx, dy)` for a move or a resize.
    pub fn step(self) -> (i32, i32) {
        match self {
            Fixed::MoveUp => (0, -MOVE_STEP),
            Fixed::MoveDown => (0, MOVE_STEP),
            Fixed::MoveLeft => (-MOVE_STEP, 0),
            Fixed::MoveRight => (MOVE_STEP, 0),
            Fixed::ResizeUp => (0, -RESIZE_STEP),
            Fixed::ResizeDown => (0, RESIZE_STEP),
            Fixed::ResizeLeft => (-RESIZE_STEP, 0),
            Fixed::ResizeRight => (RESIZE_STEP, 0),
        }
    }
}

/// Older shortcuts that still do what their action does.
pub const LEGACY_ALIASES: [(&str, Action); 3] = [
    ("CommandOrControl+Shift+S", Action::CaptureAndSolve),
    ("CommandOrControl+Shift+Return", Action::CaptureAndSolve),
    ("CommandOrControl+Shift+H", Action::ToggleVisibility),
];

/// A key that can be the last part of a shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A letter or a digit on the main keyboard.
    Char(char),
    /// F1 to F24.
    Function(u8),
    Return,
    Space,
    Tab,
    CapsLock,
    NumLock,
    ScrollLock,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Plus,
    PrintScreen,
    /// A digit on the numeric keypad.
    Numpad(u8),
    NumpadDecimal,
    NumpadAdd,
    NumpadSubtract,
    NumpadMultiply,
    NumpadDivide,
    VolumeUp,
    VolumeDown,
    VolumeMute,
    MediaNextTrack,
    MediaPreviousTrack,
    MediaStop,
    MediaPlayPause,
}

impl Key {
    /// The Windows virtual-key code.
    pub fn virtual_key(self) -> u16 {
        match self {
            Key::Char(c) => u16::from(c as u8),
            Key::Function(n) => 0x6f + u16::from(n),
            Key::Return => 0x0d,
            Key::Space => 0x20,
            Key::Tab => 0x09,
            Key::CapsLock => 0x14,
            Key::NumLock => 0x90,
            Key::ScrollLock => 0x91,
            Key::Backspace => 0x08,
            Key::Delete => 0x2e,
            Key::Insert => 0x2d,
            Key::Home => 0x24,
            Key::End => 0x23,
            Key::PageUp => 0x21,
            Key::PageDown => 0x22,
            Key::Escape => 0x1b,
            Key::Up => 0x26,
            Key::Down => 0x28,
            Key::Left => 0x25,
            Key::Right => 0x27,
            Key::Plus => 0xbb,
            Key::PrintScreen => 0x2c,
            Key::Numpad(n) => 0x60 + u16::from(n),
            Key::NumpadDecimal => 0x6e,
            Key::NumpadAdd => 0x6b,
            Key::NumpadSubtract => 0x6d,
            Key::NumpadMultiply => 0x6a,
            Key::NumpadDivide => 0x6f,
            Key::VolumeUp => 0xaf,
            Key::VolumeDown => 0xae,
            Key::VolumeMute => 0xad,
            Key::MediaNextTrack => 0xb0,
            Key::MediaPreviousTrack => 0xb1,
            Key::MediaStop => 0xb2,
            Key::MediaPlayPause => 0xb3,
        }
    }
}

/// A shortcut: modifiers and a key, as `RegisterHotKey` takes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accelerator {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    /// The Windows key, or Command on macOS.
    pub command: bool,
    pub key: Key,
}

const MOD_ALT: u32 = 0x0001;
const MOD_CONTROL: u32 = 0x0002;
const MOD_SHIFT: u32 = 0x0004;
const MOD_WIN: u32 = 0x0008;

impl Accelerator {
    /// Reads an Electron accelerator such as `CommandOrControl+Shift+Return`.
    /// Returns `None` when a part is not a modifier or a key Electron knows,
    /// and when there is no modifier: a bare key would be taken from every
    /// window on the system.
    pub fn parse(text: &str) -> Option<Accelerator> {
        let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let key = parse_key(parts.pop()?)?;
        if parts.is_empty() || parts.iter().any(|part| part.is_empty()) {
            return None;
        }
        let mut accelerator = Accelerator {
            control: false,
            alt: false,
            shift: false,
            command: false,
            key,
        };
        for part in parts {
            match part.to_ascii_lowercase().as_str() {
                "commandorcontrol" | "cmdorctrl" | "control" | "ctrl" => accelerator.control = true,
                "command" | "cmd" | "super" | "meta" => accelerator.command = true,
                "alt" | "option" => accelerator.alt = true,
                "shift" => accelerator.shift = true,
                _ => return None,
            }
        }
        Some(accelerator)
    }

    /// The `fsModifiers` value for `RegisterHotKey`.
    pub fn win32_modifiers(&self) -> u32 {
        let mut modifiers = 0;
        if self.alt {
            modifiers |= MOD_ALT;
        }
        if self.control {
            modifiers |= MOD_CONTROL;
        }
        if self.shift {
            modifiers |= MOD_SHIFT;
        }
        if self.command {
            modifiers |= MOD_WIN;
        }
        modifiers
    }
}

fn parse_key(text: &str) -> Option<Key> {
    let mut chars = text.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphabetic() {
            return Some(Key::Char(c.to_ascii_uppercase()));
        }
        if c.is_ascii_digit() {
            return Some(Key::Char(c));
        }
    }
    if let Some(number) = text
        .strip_prefix('F')
        .or_else(|| text.strip_prefix('f'))
        .and_then(|digits| digits.parse::<u8>().ok())
    {
        if (1..=24).contains(&number) {
            return Some(Key::Function(number));
        }
    }
    if let Some(digit) = text
        .strip_prefix("num")
        .and_then(|digits| digits.parse::<u8>().ok())
    {
        if digit <= 9 {
            return Some(Key::Numpad(digit));
        }
    }
    Some(match text {
        "Return" | "Enter" => Key::Return,
        "Space" => Key::Space,
        "Tab" => Key::Tab,
        "Capslock" => Key::CapsLock,
        "Numlock" => Key::NumLock,
        "Scrolllock" => Key::ScrollLock,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "Insert" => Key::Insert,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "Escape" | "Esc" => Key::Escape,
        "Up" => Key::Up,
        "Down" => Key::Down,
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Plus" => Key::Plus,
        "PrintScreen" => Key::PrintScreen,
        "numdec" => Key::NumpadDecimal,
        "numadd" => Key::NumpadAdd,
        "numsub" => Key::NumpadSubtract,
        "nummult" => Key::NumpadMultiply,
        "numdiv" => Key::NumpadDivide,
        "VolumeUp" => Key::VolumeUp,
        "VolumeDown" => Key::VolumeDown,
        "VolumeMute" => Key::VolumeMute,
        "MediaNextTrack" => Key::MediaNextTrack,
        "MediaPreviousTrack" => Key::MediaPreviousTrack,
        "MediaStop" => Key::MediaStop,
        "MediaPlayPause" => Key::MediaPlayPause,
        _ => return None,
    })
}

/// How a shortcut is shown in the settings screen: `Ctrl + ↵`.
pub fn format_accelerator(accelerator: &str) -> String {
    accelerator
        .split('+')
        .map(|part| match part {
            "CommandOrControl" => "Ctrl",
            "Return" => "↵",
            other => other,
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    #[test]
    fn the_defaults_are_what_they_have_always_been() {
        let shortcuts = Shortcuts::default();
        assert_eq!(shortcuts.get(Action::CaptureAndSolve), "CommandOrControl+E");
        assert_eq!(shortcuts.get(Action::Solve), "CommandOrControl+Return");
        assert_eq!(
            shortcuts.get(Action::ToggleVisibility),
            "CommandOrControl+B"
        );
        assert_eq!(shortcuts.get(Action::StartOver), "CommandOrControl+G");
        assert_eq!(shortcuts.get(Action::NextQuestion), "CommandOrControl+N");
        assert_eq!(shortcuts.get(Action::ManualSend), "CommandOrControl+0");
        assert_eq!(shortcuts.get(Action::PrevQuestion), "CommandOrControl+8");
        assert_eq!(
            shortcuts.get(Action::NextQuestionPage),
            "CommandOrControl+2"
        );
        for action in Action::ALL {
            assert!(Accelerator::parse(shortcuts.get(action)).is_some());
        }
    }

    #[test]
    fn stored_bindings_are_read_over_the_defaults() {
        let value = json::parse(
            r#"{"solve":"CommandOrControl+Shift+A","startOver":"","unknown":"X",
                "manualSend":7,"nextQuestion":"CommandOrControl+Alt+N"}"#,
        )
        .expect("valid JSON");
        let shortcuts = Shortcuts::from_json(&value);
        assert_eq!(shortcuts.get(Action::Solve), "CommandOrControl+Shift+A");
        assert_eq!(
            shortcuts.get(Action::NextQuestion),
            "CommandOrControl+Alt+N"
        );
        // Blank, unknown and mistyped entries keep the default.
        assert_eq!(shortcuts.get(Action::StartOver), "CommandOrControl+G");
        assert_eq!(shortcuts.get(Action::ManualSend), "CommandOrControl+0");
        assert_eq!(shortcuts.get(Action::CaptureAndSolve), "CommandOrControl+E");

        let text = shortcuts.to_json().to_json();
        let read = Shortcuts::from_json(&json::parse(&text).expect("valid JSON"));
        assert_eq!(read, shortcuts);
    }

    #[test]
    fn every_fixed_shortcut_and_alias_can_be_registered() {
        for fixed in Fixed::ALL {
            let accelerator = Accelerator::parse(fixed.accelerator())
                .unwrap_or_else(|| panic!("{}", fixed.accelerator()));
            assert!(accelerator.control);
            assert_eq!(
                accelerator.shift,
                matches!(
                    fixed,
                    Fixed::ResizeUp | Fixed::ResizeDown | Fixed::ResizeLeft | Fixed::ResizeRight
                )
            );
        }
        for (text, _) in LEGACY_ALIASES {
            assert!(Accelerator::parse(text).is_some(), "{text}");
        }
        assert_eq!(Fixed::MoveLeft.step(), (-25, 0));
        assert_eq!(Fixed::ResizeDown.step(), (0, 50));
    }

    #[test]
    fn accelerators_become_modifiers_and_a_virtual_key() {
        let accelerator = Accelerator::parse("CommandOrControl+Return").expect("parsed");
        assert_eq!(
            accelerator,
            Accelerator {
                control: true,
                alt: false,
                shift: false,
                command: false,
                key: Key::Return,
            }
        );
        assert_eq!(accelerator.win32_modifiers(), MOD_CONTROL);
        assert_eq!(accelerator.key.virtual_key(), 0x0d);

        let accelerator = Accelerator::parse("Ctrl+Alt+Shift+Super+F5").expect("parsed");
        assert_eq!(
            accelerator.win32_modifiers(),
            MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN
        );
        assert_eq!(accelerator.key.virtual_key(), 0x74);

        assert_eq!(
            Accelerator::parse("commandorcontrol+e").map(|a| a.key),
            Some(Key::Char('E'))
        );
        assert_eq!(
            Accelerator::parse("CommandOrControl+0").map(|a| a.key.virtual_key()),
            Some(0x30)
        );
        assert_eq!(
            Accelerator::parse("CommandOrControl+num7").map(|a| a.key.virtual_key()),
            Some(0x67)
        );
        assert_eq!(
            Accelerator::parse("CommandOrControl+PageDown").map(|a| a.key.virtual_key()),
            Some(0x22)
        );
    }

    #[test]
    fn things_that_are_not_accelerators_are_refused() {
        for text in [
            "",
            "E",
            "CommandOrControl+",
            "+E",
            "CommandOrControl+Hyper",
            "Hyper+E",
            "CommandOrControl+F25",
            "CommandOrControl+num12",
            "CommandOrControl+Shift+",
        ] {
            assert_eq!(Accelerator::parse(text), None, "{text}");
        }
    }

    #[test]
    fn shortcuts_are_shown_with_ctrl_and_the_return_symbol() {
        assert_eq!(format_accelerator("CommandOrControl+Return"), "Ctrl + ↵");
        assert_eq!(
            format_accelerator("CommandOrControl+Shift+Up"),
            "Ctrl + Shift + Up"
        );
        assert_eq!(format_accelerator("CommandOrControl+E"), "Ctrl + E");
    }
}
