//! The macros file: `~/.config/omamacro/macros.toml`.

use crate::{expand, keymap};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::{env, fs, io};

pub const MAX_TRIGGER: usize = 32;
pub const MAX_REPLACE: usize = 2000;
pub const MAX_MACROS: usize = 500;
const MAX_FILE: u64 = 4 << 20;

const HEADER: &str = "\
# omamacro macros. Edit here, in the Omarchy plugin, or with `omamacro add`.
# A running omamacro picks up changes within a couple of seconds.
#
# In `replace`, {date} is YYYY-MM-DD, {time} is HHMMSS, and {date:FORMAT}
# takes any strftime format. `word = true` means the trigger only fires at
# the start of a word. `enabled = false` keeps a macro but turns it off.
#
# Do not put passwords in here: this is a plain text file.

";

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MacroDef {
    pub trigger: String,
    pub replace: String,
    #[serde(default = "yes")]
    pub word: bool,
    /// Turned off macros stay in the file but never fire.
    #[serde(default = "yes")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Pause between key events when typing a replacement.
    pub key_delay_ms: u64,
    /// Stop listening while a window whose class contains one of these is focused.
    pub pause_in: Vec<String>,
    /// Never listen to keyboards whose name contains one of these.
    pub ignore_devices: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            key_delay_ms: 2,
            pause_in: [
                "bitwarden",
                "keepassxc",
                "1password",
                "pinentry",
                "gcr-prompter",
                "askpass",
            ]
            .map(String::from)
            .to_vec(),
            ignore_devices: ["yubi", "ydotool"].map(String::from).to_vec(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Config {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default, rename = "macro")]
    pub macros: Vec<MacroDef>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            settings: Settings::default(),
            macros: vec![MacroDef {
                trigger: "/rdate".into(),
                replace: "{date:%Y-%m-%d %I%M %p} - ".into(),
                word: true,
                enabled: true,
            }],
        }
    }
}

pub fn path() -> PathBuf {
    if let Some(p) = env::var_os("OMAMACRO_CONFIG") {
        return PathBuf::from(p);
    }
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("omamacro").join("macros.toml")
}

pub fn validate(m: &MacroDef) -> Result<(), String> {
    let n = m.trigger.chars().count();
    if n < 2 {
        return Err("a trigger needs at least 2 characters".into());
    }
    if n > MAX_TRIGGER {
        return Err(format!("a trigger can be at most {MAX_TRIGGER} characters"));
    }
    for c in m.trigger.chars() {
        if c.is_whitespace() {
            return Err("a trigger cannot contain spaces".into());
        }
        if keymap::from_char(c).is_none() {
            return Err(format!(
                "the trigger has {c:?}, which is not on a US keyboard"
            ));
        }
    }
    if m.replace.is_empty() {
        return Err("the replacement is empty".into());
    }
    if m.replace.chars().count() > MAX_REPLACE {
        return Err(format!(
            "a replacement can be at most {MAX_REPLACE} characters"
        ));
    }
    let sample = expand::render(&m.replace, &chrono::Local::now())?;
    if let Some(c) = sample.chars().find(|c| keymap::from_char(*c).is_none()) {
        return Err(format!(
            "the replacement has {c:?}, which omamacro cannot type yet (US keyboard characters only)"
        ));
    }
    Ok(())
}

impl Config {
    /// Read the file. A missing file gives the defaults, with the rdate macro.
    pub fn load() -> Result<Config, String> {
        Self::load_from(&path())
    }

    fn load_from(p: &Path) -> Result<Config, String> {
        let cannot = |e: io::Error| format!("cannot read {}: {e}", p.display());
        let file = match fs::File::open(p) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(e) => return Err(cannot(e)),
        };
        // Whoever can write this file decides what gets typed, so it has to be
        // this user's own, and nobody else's to change.
        let meta = file.metadata().map_err(cannot)?;
        if !meta.is_file() || meta.uid() != unsafe { libc::getuid() } || meta.mode() & 0o022 != 0 {
            return Err(format!(
                "{} must be your own file, and not writable by anyone else (chmod 600 it)",
                p.display()
            ));
        }
        let mut text = String::new();
        file.take(MAX_FILE + 1)
            .read_to_string(&mut text)
            .map_err(cannot)?;
        if text.len() as u64 > MAX_FILE {
            return Err(format!("{} is too big", p.display()));
        }
        let cfg: Config =
            toml::from_str(&text).map_err(|e| format!("{} has a mistake: {e}", p.display()))?;
        if cfg.macros.len() > MAX_MACROS {
            return Err(format!("{} has more than {MAX_MACROS} macros", p.display()));
        }
        Ok(cfg)
    }

    /// The macros that pass validation, and a note for each that does not.
    /// Macros that are turned off are left out.
    pub fn usable(&self) -> (Vec<MacroDef>, Vec<String>) {
        let mut good: Vec<MacroDef> = Vec::new();
        let mut notes = Vec::new();
        for m in self.macros.iter().filter(|m| m.enabled) {
            if good.iter().any(|g| g.trigger == m.trigger) {
                notes.push(format!(
                    "\"{}\" is defined twice; using the first",
                    m.trigger
                ));
                continue;
            }
            match validate(m) {
                Ok(()) => good.push(m.clone()),
                Err(e) => notes.push(format!("skipping \"{}\": {e}", m.trigger)),
            }
        }
        (good, notes)
    }

    pub fn save(&self) -> Result<(), String> {
        let p = path();
        let dir = p.parent().ok_or("the macros file has no folder")?;
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let body = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = p.with_extension("toml.tmp");
        let write = || -> io::Result<()> {
            let _ = fs::remove_file(&tmp);
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(HEADER.as_bytes())?;
            f.write_all(body.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp, &p)
        };
        write().map_err(|e| format!("cannot write {}: {e}", p.display()))
    }

    /// Add a macro, or replace the one with the same trigger, which stays
    /// turned on or off as it was.
    pub fn upsert(&mut self, m: MacroDef) -> Result<bool, String> {
        validate(&m)?;
        if let Some(slot) = self.macros.iter_mut().find(|x| x.trigger == m.trigger) {
            *slot = MacroDef {
                enabled: slot.enabled,
                ..m
            };
            return Ok(false);
        }
        if self.macros.len() >= MAX_MACROS {
            return Err(format!("there are already {MAX_MACROS} macros"));
        }
        self.macros.push(m);
        Ok(true)
    }

    /// Turn a macro on or off. False if there is no such macro.
    pub fn set_enabled(&mut self, trigger: &str, on: bool) -> bool {
        let mut found = false;
        for m in self.macros.iter_mut().filter(|m| m.trigger == trigger) {
            m.enabled = on;
            found = true;
        }
        found
    }

    pub fn remove(&mut self, trigger: &str) -> bool {
        let before = self.macros.len();
        self.macros.retain(|m| m.trigger != trigger);
        self.macros.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(trigger: &str, replace: &str) -> MacroDef {
        MacroDef {
            trigger: trigger.into(),
            replace: replace.into(),
            word: true,
            enabled: true,
        }
    }

    #[test]
    fn default_has_rdate() {
        let cfg = Config::default();
        assert_eq!(cfg.macros[0].trigger, "/rdate");
        assert!(validate(&cfg.macros[0]).is_ok());
    }

    #[test]
    fn refuses_a_file_others_can_change() {
        use std::os::unix::fs::PermissionsExt;
        let dir = env::temp_dir().join(format!("omamacro-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("macros.toml");
        assert_eq!(Config::load_from(&p), Ok(Config::default()));
        fs::write(&p, toml::to_string_pretty(&Config::default()).unwrap()).unwrap();
        for (mode, ok) in [(0o600, true), (0o644, true), (0o620, false), (0o602, false)] {
            fs::set_permissions(&p, fs::Permissions::from_mode(mode)).unwrap();
            assert_eq!(Config::load_from(&p).is_ok(), ok, "mode {mode:o}");
        }
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&p, "#".repeat(MAX_FILE as usize + 1)).unwrap();
        assert!(Config::load_from(&p).unwrap_err().contains("too big"));
        assert!(Config::load_from(&dir).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn round_trips_through_toml() {
        let cfg = Config::default();
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), cfg);
    }

    #[test]
    fn a_bare_macro_gets_default_settings() {
        let cfg: Config =
            toml::from_str("[[macro]]\ntrigger = \";sig\"\nreplace = \"Luke\"\n").unwrap();
        assert!(cfg.macros[0].word);
        assert!(cfg.macros[0].enabled);
        assert_eq!(cfg.settings, Settings::default());
    }

    #[test]
    fn rejects_bad_macros() {
        assert!(validate(&m("r", "x")).is_err());
        assert!(validate(&m("r d", "x")).is_err());
        assert!(validate(&m("café", "x")).is_err());
        assert!(validate(&m("rdate", "")).is_err());
        assert!(validate(&m("rdate", "naïve")).is_err());
        assert!(validate(&m("rdate", "{date:%Q}")).is_err());
        assert!(validate(&m(";sig", "Luke\nWizwam")).is_ok());
    }

    #[test]
    fn upsert_replaces_and_remove_removes() {
        let mut cfg = Config::default();
        assert_eq!(cfg.upsert(m("/rdate", "{date}")), Ok(false));
        assert_eq!(cfg.macros.len(), 1);
        assert_eq!(cfg.upsert(m(";sig", "Luke")), Ok(true));
        assert!(cfg.remove("/rdate"));
        assert!(!cfg.remove("/rdate"));
        assert_eq!(cfg.macros.len(), 1);
    }

    #[test]
    fn a_macro_turned_off_is_kept_but_not_used() {
        let mut cfg = Config::default();
        cfg.upsert(m(";sig", "Luke")).unwrap();
        assert!(cfg.set_enabled("/rdate", false));
        assert!(!cfg.set_enabled("/nope", false));
        assert_eq!(cfg.macros.len(), 2);
        let (good, notes) = cfg.usable();
        assert_eq!((good.len(), good[0].trigger.as_str()), (1, ";sig"));
        assert!(notes.is_empty());

        // Changing its text does not turn it back on, and the file keeps it.
        cfg.upsert(m("/rdate", "{date}")).unwrap();
        let text = toml::to_string_pretty(&cfg).unwrap();
        let mut cfg: Config = toml::from_str(&text).unwrap();
        assert!(!cfg.macros[0].enabled);
        cfg.set_enabled("/rdate", true);
        assert_eq!(cfg.usable().0.len(), 2);
    }

    #[test]
    fn usable_drops_duplicates_and_bad_ones() {
        let cfg = Config {
            settings: Settings::default(),
            macros: vec![m("rdate", "{date}"), m("rdate", "x"), m("q", "x")],
        };
        let (good, notes) = cfg.usable();
        assert_eq!(good.len(), 1);
        assert_eq!(notes.len(), 2);
    }
}
