//! Configurable keyboard shortcuts.
//!
//! Bindings are stored as human-editable strings ("Space", "Ctrl+O",
//! "Shift+Right") so that `config.json` stays readable and users can hand-edit
//! it. Matching is exact on modifiers to avoid "Ctrl+O also fires O" surprises.
//!
//! The key model is UI-toolkit independent: GPUI's `Keystroke.key` strings are
//! mapped onto [`Key`] in one place so the rest of the app never depends on a
//! particular GUI crate.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Every command that can be bound to a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    PlayPause,
    Stop,
    SeekBack5,
    SeekForward5,
    SeekBack30,
    SeekForward30,
    VolumeUp,
    VolumeDown,
    Mute,
    Fullscreen,
    OpenFile,
    TogglePlaylist,
    Screenshot,
    SpeedUp,
    SpeedDown,
    SpeedReset,
    NextTrack,
    PrevTrack,
    SubtitleNext,
    SubtitleToggle,
    SubtitleDelayUp,
    SubtitleDelayDown,
    ZoomCycle,
    FrameStep,
    ToggleFilters,
    Quit,
}

impl Action {
    /// Stable identifier persisted in the config file.
    pub fn id(self) -> &'static str {
        match self {
            Self::PlayPause => "play_pause",
            Self::Stop => "stop",
            // Historical ids kept so existing config.json bindings still resolve.
            Self::SeekBack5 => "seek_back_5",
            Self::SeekForward5 => "seek_forward_5",
            Self::SeekBack30 => "seek_back_30",
            Self::SeekForward30 => "seek_forward_30",
            Self::VolumeUp => "volume_up",
            Self::VolumeDown => "volume_down",
            Self::Mute => "mute",
            Self::Fullscreen => "fullscreen",
            Self::OpenFile => "open_file",
            Self::TogglePlaylist => "toggle_playlist",
            Self::Screenshot => "screenshot",
            Self::SpeedUp => "speed_up",
            Self::SpeedDown => "speed_down",
            Self::SpeedReset => "speed_reset",
            Self::NextTrack => "next_track",
            Self::PrevTrack => "prev_track",
            Self::SubtitleNext => "subtitle_next",
            Self::SubtitleToggle => "subtitle_toggle",
            Self::SubtitleDelayUp => "subtitle_delay_up",
            Self::SubtitleDelayDown => "subtitle_delay_down",
            Self::ZoomCycle => "zoom_cycle",
            Self::FrameStep => "frame_step",
            Self::ToggleFilters => "toggle_filters",
            Self::Quit => "quit",
        }
    }

    /// Label shown in the shortcut editor.
    pub fn label(self) -> &'static str {
        match self {
            Self::PlayPause => "播放 / 暂停",
            Self::Stop => "停止",
            Self::SeekBack5 => "后退 10 秒",
            Self::SeekForward5 => "前进 10 秒",
            Self::SeekBack30 => "后退 30 秒",
            Self::SeekForward30 => "前进 30 秒",
            Self::VolumeUp => "音量 +",
            Self::VolumeDown => "音量 -",
            Self::Mute => "静音",
            Self::Fullscreen => "全屏切换",
            Self::OpenFile => "打开文件",
            Self::TogglePlaylist => "显示/隐藏播放列表",
            Self::Screenshot => "截图",
            Self::SpeedUp => "倍速 +",
            Self::SpeedDown => "倍速 -",
            Self::SpeedReset => "恢复 1.0 倍速",
            Self::NextTrack => "下一个",
            Self::PrevTrack => "上一个",
            Self::SubtitleNext => "切换字幕轨道",
            Self::SubtitleToggle => "显示/隐藏字幕",
            Self::SubtitleDelayUp => "字幕延后 0.5 秒",
            Self::SubtitleDelayDown => "字幕提前 0.5 秒",
            Self::ZoomCycle => "切换缩放模式",
            Self::FrameStep => "逐帧前进",
            Self::ToggleFilters => "开关视频滤镜",
            Self::Quit => "退出",
        }
    }

    /// All actions, in the order shown by the editor.
    pub fn all() -> &'static [Action] {
        &[
            Self::PlayPause,
            Self::Stop,
            Self::SeekBack5,
            Self::SeekForward5,
            Self::SeekBack30,
            Self::SeekForward30,
            Self::VolumeUp,
            Self::VolumeDown,
            Self::Mute,
            Self::Fullscreen,
            Self::OpenFile,
            Self::TogglePlaylist,
            Self::Screenshot,
            Self::SpeedUp,
            Self::SpeedDown,
            Self::SpeedReset,
            Self::NextTrack,
            Self::PrevTrack,
            Self::SubtitleNext,
            Self::SubtitleToggle,
            Self::SubtitleDelayUp,
            Self::SubtitleDelayDown,
            Self::ZoomCycle,
            Self::FrameStep,
            Self::ToggleFilters,
            Self::Quit,
        ]
    }
}

/// A single key, represented by its canonical config name (e.g. "Space", "A").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key(&'static str);

#[expect(non_upper_case_globals, reason = "key constants mirror the Key::Space naming used in bindings")]
impl Key {
    pub const Space: Self = Self("Space");
    pub const Enter: Self = Self("Enter");
    pub const Escape: Self = Self("Esc");
    pub const Tab: Self = Self("Tab");
    pub const Backspace: Self = Self("Backspace");
    pub const Delete: Self = Self("Delete");
    pub const Insert: Self = Self("Insert");
    pub const Home: Self = Self("Home");
    pub const End: Self = Self("End");
    pub const PageUp: Self = Self("PageUp");
    pub const PageDown: Self = Self("PageDown");
    pub const ArrowUp: Self = Self("Up");
    pub const ArrowDown: Self = Self("Down");
    pub const ArrowLeft: Self = Self("Left");
    pub const ArrowRight: Self = Self("Right");
    pub const OpenBracket: Self = Self("[");
    pub const CloseBracket: Self = Self("]");
    pub const Comma: Self = Self(",");
    pub const Period: Self = Self(".");
    pub const Slash: Self = Self("/");
    pub const Backslash: Self = Self("\\");
    pub const Minus: Self = Self("-");
    pub const Equals: Self = Self("=");
    pub const Semicolon: Self = Self(";");
    pub const Quote: Self = Self("'");
    pub const Backtick: Self = Self("`");
    pub const A: Self = Self("A");
    pub const B: Self = Self("B");
    pub const C: Self = Self("C");
    pub const D: Self = Self("D");
    pub const E: Self = Self("E");
    pub const F: Self = Self("F");
    pub const G: Self = Self("G");
    pub const H: Self = Self("H");
    pub const I: Self = Self("I");
    pub const J: Self = Self("J");
    pub const K: Self = Self("K");
    pub const L: Self = Self("L");
    pub const M: Self = Self("M");
    pub const N: Self = Self("N");
    pub const O: Self = Self("O");
    pub const P: Self = Self("P");
    pub const Q: Self = Self("Q");
    pub const R: Self = Self("R");
    pub const S: Self = Self("S");
    pub const T: Self = Self("T");
    pub const U: Self = Self("U");
    pub const V: Self = Self("V");
    pub const W: Self = Self("W");
    pub const X: Self = Self("X");
    pub const Y: Self = Self("Y");
    pub const Z: Self = Self("Z");
    pub const Num0: Self = Self("0");
    pub const Num1: Self = Self("1");
    pub const Num2: Self = Self("2");
    pub const Num3: Self = Self("3");
    pub const Num4: Self = Self("4");
    pub const Num5: Self = Self("5");
    pub const Num6: Self = Self("6");
    pub const Num7: Self = Self("7");
    pub const Num8: Self = Self("8");
    pub const Num9: Self = Self("9");
    pub const F1: Self = Self("F1");
    pub const F2: Self = Self("F2");
    pub const F3: Self = Self("F3");
    pub const F4: Self = Self("F4");
    pub const F5: Self = Self("F5");
    pub const F6: Self = Self("F6");
    pub const F7: Self = Self("F7");
    pub const F8: Self = Self("F8");
    pub const F9: Self = Self("F9");
    pub const F10: Self = Self("F10");
    pub const F11: Self = Self("F11");
    pub const F12: Self = Self("F12");

    pub fn name(self) -> &'static str {
        self.0
    }

    /// Normalise a GPUI `Keystroke.key` (lowercase, layout independent).
    pub fn from_gpui(key: &str) -> Option<Self> {
        key_from_name(key)
    }
}

/// A single key plus its required modifier set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyCombo {
    pub key: Key,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl KeyCombo {
    pub const fn new(key: Key) -> Self {
        Self {
            key,
            ctrl: false,
            alt: false,
            shift: false,
        }
    }

    pub const fn with_mods(key: Key, ctrl: bool, alt: bool, shift: bool) -> Self {
        Self {
            key,
            ctrl,
            alt,
            shift,
        }
    }

    /// Parse "Ctrl+Shift+O"; returns None for unknown key names.
    pub fn parse(s: &str) -> Option<Self> {
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut key = None;
        for part in s.split('+').map(str::trim).filter(|p| !p.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                _ => key = key_from_name(part),
            }
        }
        key.map(|k| Self::with_mods(k, ctrl, alt, shift))
    }

    /// Format back into the persisted form.
    pub fn display(&self) -> String {
        let mut out = String::new();
        if self.ctrl {
            out.push_str("Ctrl+");
        }
        if self.alt {
            out.push_str("Alt+");
        }
        if self.shift {
            out.push_str("Shift+");
        }
        out.push_str(self.key.name());
        out
    }

    /// Exact-modifier match against a live key event.
    pub fn matches(&self, key: Key, ctrl: bool, alt: bool, shift: bool) -> bool {
        self.key == key && self.ctrl == ctrl && self.alt == alt && self.shift == shift
    }
}

/// Persisted map: action id -> combo string.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotkeyMap {
    pub bindings: BTreeMap<String, String>,
}

impl Default for HotkeyMap {
    fn default() -> Self {
        let mut bindings = BTreeMap::new();
        let defaults: &[(Action, KeyCombo)] = &[
            (Action::PlayPause, KeyCombo::new(Key::Space)),
            (Action::Stop, KeyCombo::new(Key::S)),
            (Action::SeekBack5, KeyCombo::new(Key::ArrowLeft)),
            (Action::SeekForward5, KeyCombo::new(Key::ArrowRight)),
            (
                Action::SeekBack30,
                KeyCombo::with_mods(Key::ArrowLeft, false, false, true),
            ),
            (
                Action::SeekForward30,
                KeyCombo::with_mods(Key::ArrowRight, false, false, true),
            ),
            (Action::VolumeUp, KeyCombo::new(Key::ArrowUp)),
            (Action::VolumeDown, KeyCombo::new(Key::ArrowDown)),
            (Action::Mute, KeyCombo::new(Key::M)),
            (Action::Fullscreen, KeyCombo::new(Key::F)),
            (
                Action::OpenFile,
                KeyCombo::with_mods(Key::O, true, false, false),
            ),
            (Action::TogglePlaylist, KeyCombo::new(Key::L)),
            (
                Action::Screenshot,
                KeyCombo::with_mods(Key::S, true, false, false),
            ),
            (Action::SpeedUp, KeyCombo::new(Key::CloseBracket)),
            (Action::SpeedDown, KeyCombo::new(Key::OpenBracket)),
            (Action::SpeedReset, KeyCombo::new(Key::Backspace)),
            (
                Action::NextTrack,
                KeyCombo::with_mods(Key::ArrowRight, true, false, false),
            ),
            (
                Action::PrevTrack,
                KeyCombo::with_mods(Key::ArrowLeft, true, false, false),
            ),
            (Action::SubtitleNext, KeyCombo::new(Key::V)),
            (Action::SubtitleToggle, KeyCombo::new(Key::C)),
            (Action::SubtitleDelayUp, KeyCombo::new(Key::Period)),
            (Action::SubtitleDelayDown, KeyCombo::new(Key::Comma)),
            (Action::ZoomCycle, KeyCombo::new(Key::Z)),
            (Action::FrameStep, KeyCombo::new(Key::D)),
            (Action::ToggleFilters, KeyCombo::new(Key::E)),
            (
                Action::Quit,
                KeyCombo::with_mods(Key::Q, true, false, false),
            ),
        ];
        for (a, c) in defaults {
            bindings.insert(a.id().to_string(), c.display());
        }
        Self { bindings }
    }
}

impl HotkeyMap {
    pub fn combo_for(&self, action: Action) -> Option<KeyCombo> {
        self.bindings
            .get(action.id())
            .and_then(|s| KeyCombo::parse(s))
    }

    pub fn set(&mut self, action: Action, combo: KeyCombo) {
        self.bindings
            .insert(action.id().to_string(), combo.display());
    }

    #[expect(dead_code, reason = "binding reset API kept for config editors")]
    pub fn clear(&mut self, action: Action) {
        self.bindings.remove(action.id());
    }

    /// Resolve a live key event to an action, if any binding matches.
    pub fn resolve(&self, key: Key, ctrl: bool, alt: bool, shift: bool) -> Option<Action> {
        for action in Action::all() {
            if let Some(c) = self.combo_for(*action) {
                if c.matches(key, ctrl, alt, shift) {
                    return Some(*action);
                }
            }
        }
        None
    }
}

/// Canonical name for a key as it appears in config strings.
#[expect(dead_code, reason = "key name helper kept for config UI")]
pub fn key_name(k: Key) -> &'static str {
    k.name()
}

/// Inverse of [`key_name`]; accepts GPUI's lowercase names too.
pub fn key_from_name(name: &str) -> Option<Key> {
    let n = name.trim();
    if n.is_empty() {
        return None;
    }
    let chars: Vec<char> = n.chars().collect();
    if chars.len() == 1 {
        let c = chars[0];
        if c.is_ascii_alphabetic() {
            return letter_key(c.to_ascii_uppercase());
        }
        return symbol_key(c);
    }
    let lower = n.to_ascii_lowercase();
    let key = match lower.as_str() {
        "space" => Key::Space,
        "enter" | "return" => Key::Enter,
        "esc" | "escape" => Key::Escape,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "insert" | "ins" => Key::Insert,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "page_up" => Key::PageUp,
        "pagedown" | "page_down" => Key::PageDown,
        "up" => Key::ArrowUp,
        "down" => Key::ArrowDown,
        "left" => Key::ArrowLeft,
        "right" => Key::ArrowRight,
        "bracketleft" => Key::OpenBracket,
        "bracketright" => Key::CloseBracket,
        "comma" => Key::Comma,
        "period" => Key::Period,
        "slash" => Key::Slash,
        "backslash" => Key::Backslash,
        "minus" => Key::Minus,
        "equal" => Key::Equals,
        "semicolon" => Key::Semicolon,
        "apostrophe" | "quote" => Key::Quote,
        "grave" | "backtick" => Key::Backtick,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        _ => return None,
    };
    Some(key)
}

fn letter_key(c: char) -> Option<Key> {
    Some(match c {
        'A' => Key::A,
        'B' => Key::B,
        'C' => Key::C,
        'D' => Key::D,
        'E' => Key::E,
        'F' => Key::F,
        'G' => Key::G,
        'H' => Key::H,
        'I' => Key::I,
        'J' => Key::J,
        'K' => Key::K,
        'L' => Key::L,
        'M' => Key::M,
        'N' => Key::N,
        'O' => Key::O,
        'P' => Key::P,
        'Q' => Key::Q,
        'R' => Key::R,
        'S' => Key::S,
        'T' => Key::T,
        'U' => Key::U,
        'V' => Key::V,
        'W' => Key::W,
        'X' => Key::X,
        'Y' => Key::Y,
        'Z' => Key::Z,
        _ => return None,
    })
}

fn symbol_key(c: char) -> Option<Key> {
    Some(match c {
        '[' => Key::OpenBracket,
        ']' => Key::CloseBracket,
        ',' => Key::Comma,
        '.' => Key::Period,
        '/' => Key::Slash,
        '\\' => Key::Backslash,
        '-' => Key::Minus,
        '=' => Key::Equals,
        ';' => Key::Semicolon,
        '\'' => Key::Quote,
        '`' => Key::Backtick,
        '0' => Key::Num0,
        '1' => Key::Num1,
        '2' => Key::Num2,
        '3' => Key::Num3,
        '4' => Key::Num4,
        '5' => Key::Num5,
        '6' => Key::Num6,
        '7' => Key::Num7,
        '8' => Key::Num8,
        '9' => Key::Num9,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_display_roundtrip() {
        let c = KeyCombo::parse("Ctrl+Shift+O").unwrap();
        assert_eq!(c.display(), "Ctrl+Shift+O");
        assert!(c.matches(Key::O, true, false, true));
        assert!(!c.matches(Key::O, true, false, false));
    }

    #[test]
    fn gpui_key_names_map() {
        assert_eq!(Key::from_gpui("left"), Some(Key::ArrowLeft));
        assert_eq!(Key::from_gpui("bracketright"), Some(Key::CloseBracket));
        assert_eq!(Key::from_gpui("a"), Some(Key::A));
        assert_eq!(Key::from_gpui("space"), Some(Key::Space));
    }
}
