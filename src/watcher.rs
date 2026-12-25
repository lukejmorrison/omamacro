//! Fills in `watcher.lua`, the part of omamacro that runs inside Hyprland.

use crate::config::MacroDef;
use crate::keymap;

const SOURCE: &str = include_str!("watcher.lua");

/// A Lua string literal. Every byte is escaped, so nothing in a trigger or a
/// window class can be read as code.
fn quote(s: &str) -> String {
    let bytes: String = s.bytes().map(|b| format!("\\{b:03}")).collect();
    format!("\"{bytes}\"")
}

/// The watcher for these macros. `generation` marks its messages, so one left
/// over from an earlier watcher is not mistaken for this one's.
pub fn source(generation: u64, macros: &[MacroDef], private: &[String]) -> String {
    let triggers: String = macros
        .iter()
        .map(|m| format!("{{{},{}}},", quote(&m.trigger), m.word))
        .collect();
    let private: String = private
        .iter()
        .filter(|p| !p.is_empty())
        .map(|p| format!("{},", quote(&p.to_lowercase())))
        .collect();
    let keys: String = keymap::TABLE
        .iter()
        .map(|(code, plain, shifted)| {
            let q = |c: &char| quote(&c.to_string());
            format!("[{code}]={{{},{}}},", q(plain), q(shifted))
        })
        .collect();
    let longest = macros.iter().map(|m| m.trigger.len()).max().unwrap_or(0);
    SOURCE
        .replace("@GENERATION@", &generation.to_string())
        .replace("@TRIGGERS@", &format!("{{{triggers}}}"))
        .replace("@PRIVATE@", &format!("{{{private}}}"))
        .replace("@KEYS@", &format!("{{{keys}}}"))
        .replace("@KEEP@", &(longest + 1).to_string())
}
