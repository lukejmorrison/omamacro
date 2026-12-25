//! Spots a trigger at the end of what was just typed.
//!
//! This is the only place typed characters are held. It keeps at most the
//! length of the longest trigger plus one character, in memory, and forgets
//! them on `reset`. Nothing here writes to disk, a log or the network.

use std::collections::VecDeque;

#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    pub text: Vec<char>,
    /// Only match when the trigger starts a word.
    pub word: bool,
}

pub struct Matcher {
    triggers: Vec<Trigger>,
    buf: VecDeque<char>,
    cap: usize,
    /// True while the start of `buf` is a known break in typing (a reset).
    anchored: bool,
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Matcher {
    pub fn new(triggers: Vec<Trigger>) -> Self {
        let longest = triggers.iter().map(|t| t.text.len()).max().unwrap_or(0);
        Matcher {
            triggers,
            buf: VecDeque::new(),
            cap: longest + 1,
            anchored: true,
        }
    }

    /// Forget everything typed so far.
    pub fn reset(&mut self) {
        for c in self.buf.iter_mut() {
            *c = '\0';
        }
        self.buf.clear();
        self.anchored = true;
    }

    pub fn backspace(&mut self) {
        if self.buf.pop_back().is_none() {
            // Deleting text from before the buffer began: its start is unknown now.
            self.anchored = false;
        }
    }

    /// Add a typed character. Returns the index of the trigger it completed.
    pub fn push(&mut self, c: char) -> Option<usize> {
        if self.triggers.is_empty() {
            return None;
        }
        self.buf.push_back(c);
        while self.buf.len() > self.cap {
            self.buf.pop_front();
            self.anchored = false;
        }
        let mut best: Option<usize> = None;
        for (i, t) in self.triggers.iter().enumerate() {
            let n = t.text.len();
            if n == 0 || n > self.buf.len() {
                continue;
            }
            let start = self.buf.len() - n;
            if !self.buf.iter().skip(start).eq(t.text.iter()) {
                continue;
            }
            if t.word {
                let at_boundary = if start == 0 {
                    self.anchored
                } else {
                    !is_word_char(self.buf[start - 1])
                };
                if !at_boundary {
                    continue;
                }
            }
            if best.is_none_or(|b| self.triggers[b].text.len() < n) {
                best = Some(i);
            }
        }
        best
    }

    #[cfg(test)]
    pub fn held(&self) -> usize {
        self.buf.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trig(s: &str, word: bool) -> Trigger {
        Trigger {
            text: s.chars().collect(),
            word,
        }
    }

    fn feed(m: &mut Matcher, s: &str) -> Option<usize> {
        let mut last = None;
        for c in s.chars() {
            last = m.push(c);
        }
        last
    }

    #[test]
    fn matches_on_the_last_letter() {
        let mut m = Matcher::new(vec![trig("rdate", true)]);
        assert_eq!(feed(&mut m, "rdat"), None);
        assert_eq!(m.push('e'), Some(0));
    }

    #[test]
    fn matches_after_a_space() {
        let mut m = Matcher::new(vec![trig("rdate", true)]);
        assert_eq!(feed(&mut m, "hello rdate"), Some(0));
    }

    #[test]
    fn word_trigger_ignores_the_middle_of_a_word() {
        let mut m = Matcher::new(vec![trig("rdate", true)]);
        assert_eq!(feed(&mut m, "harddate carddate boarddate"), None);
        assert_eq!(feed(&mut m, "xrdate"), None);
    }

    #[test]
    fn slash_trigger_needs_a_break_before_the_slash() {
        let mut m = Matcher::new(vec![trig("/rdate", true)]);
        assert_eq!(feed(&mut m, "/rdate"), Some(0));
        assert_eq!(feed(&mut m, " note /rdate"), Some(0));
        assert_eq!(feed(&mut m, " and/rdate rdate"), None);
    }

    #[test]
    fn anywhere_trigger_matches_inside_a_word() {
        let mut m = Matcher::new(vec![trig("rdate", false)]);
        assert_eq!(feed(&mut m, "xrdate"), Some(0));
    }

    #[test]
    fn backspace_fixes_a_typo() {
        let mut m = Matcher::new(vec![trig("rdate", true)]);
        feed(&mut m, "rdaa");
        m.backspace();
        assert_eq!(feed(&mut m, "te"), Some(0));
    }

    #[test]
    fn deleting_past_the_start_stops_a_false_word_match() {
        let mut m = Matcher::new(vec![trig("rdate", true)]);
        feed(&mut m, "abcdefgh");
        for _ in 0..6 {
            m.backspace();
        }
        // The text is now "ab", so "rdate" would be the end of "abrdate".
        assert_eq!(feed(&mut m, "rdate"), None);
    }

    #[test]
    fn reset_forgets() {
        let mut m = Matcher::new(vec![trig("rdate", true)]);
        feed(&mut m, "rda");
        m.reset();
        assert_eq!(m.held(), 0);
        assert_eq!(feed(&mut m, "te"), None);
    }

    #[test]
    fn never_holds_more_than_longest_trigger_plus_one() {
        let mut m = Matcher::new(vec![trig("rdate", true), trig(";sig", true)]);
        feed(&mut m, "the quick brown fox jumps over the lazy dog");
        assert_eq!(m.held(), 6);
    }

    #[test]
    fn longest_trigger_wins() {
        let mut m = Matcher::new(vec![trig("te", false), trig("date", false)]);
        assert_eq!(feed(&mut m, "date"), Some(1));
    }

    #[test]
    fn no_triggers_holds_nothing() {
        let mut m = Matcher::new(vec![]);
        feed(&mut m, "secret");
        assert_eq!(m.held(), 0);
    }
}
