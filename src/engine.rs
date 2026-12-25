//! Key presses in, replacement typing out.
//!
//! The engine sees one key event at a time. It keeps which keys are
//! held and, through the matcher, the last few typed characters. It never
//! records, logs or sends a key.

use crate::config::MacroDef;
use crate::matcher::{Matcher, Trigger};
use crate::{expand, keymap};
use chrono::{DateTime, Local};
use evdev::KeyCode;
use std::collections::HashSet;
use std::io;
use std::time::Duration;

/// Where the engine types. The real one is a virtual keyboard.
pub trait Sink {
    fn key(&mut self, key: KeyCode, down: bool) -> io::Result<()>;
    fn wait(&mut self, d: Duration) {
        std::thread::sleep(d);
    }
}

fn is_shift(k: KeyCode) -> bool {
    k == KeyCode::KEY_LEFTSHIFT || k == KeyCode::KEY_RIGHTSHIFT
}

fn is_command_modifier(k: KeyCode) -> bool {
    [
        KeyCode::KEY_LEFTCTRL,
        KeyCode::KEY_RIGHTCTRL,
        KeyCode::KEY_LEFTALT,
        KeyCode::KEY_RIGHTALT,
        KeyCode::KEY_LEFTMETA,
        KeyCode::KEY_RIGHTMETA,
    ]
    .contains(&k)
}

/// Erase `erase` characters, then type `text`.
pub fn type_out(sink: &mut dyn Sink, erase: usize, text: &str, delay: Duration) -> io::Result<()> {
    let tap = |sink: &mut dyn Sink, key: KeyCode, shift: bool| -> io::Result<()> {
        if shift {
            sink.key(KeyCode::KEY_LEFTSHIFT, true)?;
            sink.wait(delay);
        }
        sink.key(key, true)?;
        sink.wait(delay);
        sink.key(key, false)?;
        sink.wait(delay);
        if shift {
            sink.key(KeyCode::KEY_LEFTSHIFT, false)?;
            sink.wait(delay);
        }
        Ok(())
    };
    for _ in 0..erase {
        tap(sink, KeyCode::KEY_BACKSPACE, false)?;
    }
    for c in text.chars() {
        if let Some((key, shift)) = keymap::from_char(c) {
            tap(sink, key, shift)?;
        }
    }
    Ok(())
}

pub struct Engine {
    macros: Vec<MacroDef>,
    matcher: Matcher,
    /// The keys that are down right now.
    held: HashSet<u16>,
    /// A match waiting for keys to be let go: Shift, so the text is not typed
    /// shifted, and any key the text needs, because the desktop drops a press
    /// of a key that another keyboard is already holding down.
    pending: Option<usize>,
    key_delay: Duration,
    pub expansions: u64,
    clock: Box<dyn Fn() -> DateTime<Local>>,
}

impl Engine {
    pub fn new(macros: Vec<MacroDef>, key_delay_ms: u64) -> Self {
        let triggers = macros
            .iter()
            .map(|m| Trigger {
                text: m.trigger.chars().collect(),
                word: m.word,
            })
            .collect();
        Engine {
            macros,
            matcher: Matcher::new(triggers),
            held: HashSet::new(),
            pending: None,
            key_delay: Duration::from_millis(key_delay_ms.min(50)),
            expansions: 0,
            clock: Box::new(Local::now),
        }
    }

    #[cfg(test)]
    pub fn with_clock(mut self, clock: impl Fn() -> DateTime<Local> + 'static) -> Self {
        self.clock = Box::new(clock);
        self
    }

    pub fn macro_count(&self) -> usize {
        self.macros.len()
    }

    /// Forget typed characters and held keys, for example when focus moves.
    pub fn forget(&mut self) {
        self.matcher.reset();
        self.pending = None;
    }

    /// Also forget which keys are down, when the keyboards are closed.
    pub fn forget_all(&mut self) {
        self.forget();
        self.held.clear();
    }

    fn shift_held(&self) -> bool {
        self.held.iter().any(|c| is_shift(KeyCode::new(*c)))
    }

    fn command_held(&self) -> bool {
        self.held
            .iter()
            .any(|c| is_command_modifier(KeyCode::new(*c)))
    }

    /// Whether a macro's text can be typed with the keys that are down now.
    fn clear_to_type(&self, index: usize) -> bool {
        if self.shift_held() {
            return false;
        }
        let text = expand::render(&self.macros[index].replace, &(self.clock)()).unwrap_or_default();
        !text
            .chars()
            .filter_map(keymap::from_char)
            .any(|(key, _)| self.held.contains(&key.code()))
    }

    /// Type the match if nothing is in its way, or keep it for the next release.
    fn fire_or_wait(&mut self, index: usize, sink: &mut dyn Sink) -> io::Result<()> {
        if self.clear_to_type(index) {
            return self.fire(index, sink);
        }
        self.pending = Some(index);
        Ok(())
    }

    fn fire(&mut self, index: usize, sink: &mut dyn Sink) -> io::Result<()> {
        let m = &self.macros[index];
        let erase = m.trigger.chars().count();
        let text = expand::render(&m.replace, &(self.clock)()).unwrap_or_default();
        self.matcher.reset();
        if text.is_empty() {
            return Ok(());
        }
        self.expansions += 1;
        type_out(sink, erase, &text, self.key_delay)
    }

    /// One key event: `value` is 0 for release, 1 for press, 2 for repeat.
    pub fn on_key(
        &mut self,
        code: u16,
        value: i32,
        caps: bool,
        sink: &mut dyn Sink,
    ) -> io::Result<()> {
        let key = KeyCode::new(code);
        if value == 0 {
            self.held.remove(&code);
            return match self.pending.take() {
                Some(i) => self.fire_or_wait(i, sink),
                None => Ok(()),
            };
        }
        self.held.insert(code);
        if is_shift(key) || key == KeyCode::KEY_CAPSLOCK {
            return Ok(());
        }
        if is_command_modifier(key) {
            self.forget();
            return Ok(());
        }
        if self.pending.take().is_some() {
            // Typing went on before the keys were let go: give up on that match.
            self.matcher.reset();
        }
        if self.command_held() {
            self.forget();
            return Ok(());
        }
        if key == KeyCode::KEY_BACKSPACE {
            self.matcher.backspace();
            return Ok(());
        }
        match keymap::to_char(key, self.shift_held(), caps) {
            Some(c) => {
                if let Some(i) = self.matcher.push(c) {
                    return self.fire_or_wait(i, sink);
                }
            }
            // Enter, Tab, arrows, Escape and every other key break the word.
            None => self.matcher.reset(),
        }
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use chrono::TimeZone;

    /// Records what would be typed, as the text an app would end up with.
    #[derive(Default)]
    pub struct Recorder {
        pub backspaces: usize,
        pub text: String,
        shift: bool,
    }

    impl Sink for Recorder {
        fn key(&mut self, key: KeyCode, down: bool) -> io::Result<()> {
            if key == KeyCode::KEY_LEFTSHIFT {
                self.shift = down;
            } else if down && key == KeyCode::KEY_BACKSPACE {
                self.backspaces += 1;
            } else if down && key == KeyCode::KEY_ENTER {
                self.text.push('\n');
            } else if down {
                self.text
                    .push(keymap::to_char(key, self.shift, false).unwrap());
            }
            Ok(())
        }
        fn wait(&mut self, _: Duration) {}
    }

    fn engine(macros: &[(&str, &str)]) -> Engine {
        let defs = macros
            .iter()
            .map(|(t, r)| MacroDef {
                trigger: t.to_string(),
                replace: r.to_string(),
                word: true,
                enabled: true,
            })
            .collect();
        Engine::new(defs, 0).with_clock(|| Local.with_ymd_and_hms(2026, 12, 24, 16, 4, 12).unwrap())
    }

    fn rdate() -> Engine {
        engine(&[("/rdate", "{date:%Y-%m-%d %I%M %p} - ")])
    }

    fn tap(e: &mut Engine, r: &mut Recorder, key: KeyCode) {
        e.on_key(key.code(), 1, false, r).unwrap();
        e.on_key(key.code(), 0, false, r).unwrap();
    }

    fn type_str(e: &mut Engine, r: &mut Recorder, s: &str) {
        for c in s.chars() {
            let (key, shift) = keymap::from_char(c).unwrap();
            if shift {
                e.on_key(KeyCode::KEY_LEFTSHIFT.code(), 1, false, r)
                    .unwrap();
            }
            tap(e, r, key);
            if shift {
                e.on_key(KeyCode::KEY_LEFTSHIFT.code(), 0, false, r)
                    .unwrap();
            }
        }
    }

    #[test]
    fn rdate_erases_the_slash_and_word_and_types_the_stamp() {
        let (mut e, mut r) = (rdate(), Recorder::default());
        type_str(&mut e, &mut r, "/rdate");
        assert_eq!(r.backspaces, 6);
        assert_eq!(r.text, "2026-12-24 0404 PM - ");
        assert_eq!(e.expansions, 1);
    }

    #[test]
    fn fires_twice_in_a_row() {
        let (mut e, mut r) = (rdate(), Recorder::default());
        type_str(&mut e, &mut r, "/rdate");
        type_str(&mut e, &mut r, "note /rdate");
        assert_eq!(e.expansions, 2);
    }

    #[test]
    fn nothing_is_typed_without_a_match() {
        let (mut e, mut r) = (rdate(), Recorder::default());
        type_str(
            &mut e,
            &mut r,
            "the update is ready, harddate rdate and/rdate /rdat",
        );
        assert_eq!((r.backspaces, r.text.as_str()), (0, ""));
    }

    #[test]
    fn a_shortcut_breaks_the_word() {
        let (mut e, mut r) = (rdate(), Recorder::default());
        type_str(&mut e, &mut r, "/rda");
        e.on_key(KeyCode::KEY_LEFTCTRL.code(), 1, false, &mut r)
            .unwrap();
        tap(&mut e, &mut r, KeyCode::KEY_T);
        e.on_key(KeyCode::KEY_LEFTCTRL.code(), 0, false, &mut r)
            .unwrap();
        type_str(&mut e, &mut r, "te");
        assert_eq!(e.expansions, 0);
    }

    #[test]
    fn enter_and_arrows_break_the_word() {
        for key in [
            KeyCode::KEY_ENTER,
            KeyCode::KEY_LEFT,
            KeyCode::KEY_ESC,
            KeyCode::KEY_TAB,
        ] {
            let (mut e, mut r) = (rdate(), Recorder::default());
            type_str(&mut e, &mut r, "/rda");
            tap(&mut e, &mut r, key);
            type_str(&mut e, &mut r, "te");
            assert_eq!(e.expansions, 0, "{key:?}");
        }
    }

    #[test]
    fn focus_change_breaks_the_word() {
        let (mut e, mut r) = (rdate(), Recorder::default());
        type_str(&mut e, &mut r, "/rda");
        e.forget();
        type_str(&mut e, &mut r, "te");
        assert_eq!(e.expansions, 0);
    }

    #[test]
    fn caps_lock_does_not_match_a_lowercase_trigger() {
        let (mut e, mut r) = (rdate(), Recorder::default());
        for c in "/rdate".chars() {
            let (key, _) = keymap::from_char(c).unwrap();
            e.on_key(key.code(), 1, true, &mut r).unwrap();
        }
        assert_eq!(e.expansions, 0);
    }

    #[test]
    fn a_shifted_trigger_waits_for_shift_to_lift() {
        let (mut e, mut r) = (engine(&[("RD", "Luke")]), Recorder::default());
        let shift = KeyCode::KEY_LEFTSHIFT.code();
        e.on_key(shift, 1, false, &mut r).unwrap();
        tap(&mut e, &mut r, KeyCode::KEY_R);
        tap(&mut e, &mut r, KeyCode::KEY_D);
        assert_eq!(r.text, "", "must not type while Shift is down");
        e.on_key(shift, 0, false, &mut r).unwrap();
        assert_eq!((r.backspaces, r.text.as_str()), (2, "Luke"));
    }

    #[test]
    fn waits_for_a_held_key_that_the_text_needs() {
        let (mut e, mut r) = (engine(&[("/ab7", "67 Elm")]), Recorder::default());
        type_str(&mut e, &mut r, "/ab");
        let seven = KeyCode::KEY_7.code();
        e.on_key(seven, 1, false, &mut r).unwrap();
        assert_eq!((r.backspaces, r.text.as_str()), (0, ""), "7 is still down");
        e.on_key(seven, 0, false, &mut r).unwrap();
        assert_eq!((r.backspaces, r.text.as_str()), (4, "67 Elm"));
    }

    #[test]
    fn waits_for_an_earlier_key_that_is_still_down() {
        // Fast typing: 6 is let go only after 7 is pressed.
        let (mut e, mut r) = (engine(&[("/ab67", "6 Elm")]), Recorder::default());
        type_str(&mut e, &mut r, "/ab");
        let (six, seven) = (KeyCode::KEY_6.code(), KeyCode::KEY_7.code());
        e.on_key(six, 1, false, &mut r).unwrap();
        e.on_key(seven, 1, false, &mut r).unwrap();
        assert_eq!(r.text, "");
        e.on_key(seven, 0, false, &mut r).unwrap();
        assert_eq!(r.text, "");
        e.on_key(six, 0, false, &mut r).unwrap();
        assert_eq!((r.backspaces, r.text.as_str()), (5, "6 Elm"));
    }

    #[test]
    fn does_not_wait_for_a_key_the_text_does_not_need() {
        let (mut e, mut r) = (rdate(), Recorder::default());
        type_str(&mut e, &mut r, "/rdat");
        e.on_key(KeyCode::KEY_E.code(), 1, false, &mut r).unwrap();
        assert_eq!(r.text, "2026-12-24 0404 PM - ");
    }

    #[test]
    fn typing_on_while_waiting_gives_up_and_erases_nothing() {
        let (mut e, mut r) = (engine(&[("/ab7", "67 Elm")]), Recorder::default());
        type_str(&mut e, &mut r, "/ab");
        e.on_key(KeyCode::KEY_7.code(), 1, false, &mut r).unwrap();
        tap(&mut e, &mut r, KeyCode::KEY_SPACE);
        e.on_key(KeyCode::KEY_7.code(), 0, false, &mut r).unwrap();
        assert_eq!((r.backspaces, r.text.as_str()), (0, ""));
    }

    #[test]
    fn multi_line_and_symbols_are_typed() {
        let (mut e, mut r) = (
            engine(&[(";sig", "Luke {Comment)\nWizwam #1")]),
            Recorder::default(),
        );
        type_str(&mut e, &mut r, ";sig");
        assert_eq!(r.text, "Luke {Comment)\nWizwam #1");
    }

    #[test]
    fn key_repeat_counts_as_typing() {
        let (mut e, mut r) = (rdate(), Recorder::default());
        type_str(&mut e, &mut r, "/rdat");
        e.on_key(KeyCode::KEY_T.code(), 2, false, &mut r).unwrap();
        type_str(&mut e, &mut r, "e");
        assert_eq!(e.expansions, 0);
    }
}
