//! The running program: it hands the watcher to Hyprland, waits to hear that
//! a trigger was typed, and types the replacement.

use crate::config::{self, Config, MacroDef};
use crate::hypr::{self, Event, Events};
use crate::{expand, watcher};
use std::collections::{HashSet, VecDeque};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};
use std::{env, fs};

/// Shorter than the watcher's lease in watcher.lua, with room to spare.
const TICK: Duration = Duration::from_secs(2);
/// The longest one replacement may take to type.
const TYPING_LIMIT: Duration = Duration::from_secs(120);

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = env::var_os("OMAMACRO_RUNTIME_DIR") {
        return PathBuf::from(dir);
    }
    let base = env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })));
    base.join("omamacro")
}

fn socket_path() -> PathBuf {
    runtime_dir().join("control.sock")
}

pub fn state_path() -> PathBuf {
    runtime_dir().join("state.json")
}

/// Send one command to the running omamacro and return its answer.
pub fn ask(command: &str) -> Option<String> {
    ask_at(&socket_path(), command)
}

fn ask_at(socket: &Path, command: &str) -> Option<String> {
    let mut stream = UnixStream::connect(socket).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream.write_all(format!("{command}\n").as_bytes()).ok()?;
    let mut reply = String::new();
    stream.take(1 << 16).read_to_string(&mut reply).ok()?;
    Some(reply.trim().to_string())
}

fn config_stamp() -> Option<(SystemTime, u64)> {
    let m = fs::metadata(config::path()).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// A replacement being typed. Dropping it stops it where it is.
struct Typing {
    wtype: Child,
    /// What to type once this `wtype` is done.
    rest: VecDeque<String>,
    since: Instant,
    /// Whether the text leaves room for a new word after it.
    ends_open: bool,
}

impl Drop for Typing {
    fn drop(&mut self) {
        let _ = self.wtype.kill();
        let _ = self.wtype.wait();
    }
}

/// How many characters `wtype` takes in at a time.
const BLOCK: usize = 100;

/// Split `text` so that each part uses every character it has within its first
/// block. `wtype` makes a new key map when a later block brings a character it
/// has not typed yet, and an input method such as fcitx5 misses that change, so
/// the character would be lost. Nearly every text is a single part.
fn parts(text: &str) -> VecDeque<String> {
    let mut parts = VecDeque::new();
    let mut part = String::new();
    let mut known = HashSet::new();
    let mut len = 0;
    for c in text.chars() {
        if len >= BLOCK && !known.contains(&c) {
            parts.push_back(std::mem::take(&mut part));
            known.clear();
            len = 0;
        }
        known.insert(c);
        part.push(c);
        len += 1;
    }
    parts.push_back(part);
    parts
}

/// Type `text` with `wtype`. The text goes in through a pipe, so it never shows
/// up in the list of running programs.
fn wtype(text: &str, delay_ms: u64) -> Result<Child, String> {
    let mut child = Command::new("wtype")
        .args(["-d", &delay_ms.clamp(1, 20).to_string(), "-"])
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run wtype: {e}"))?;
    // At most 2032 characters, so this always fits in the pipe.
    let sent = match child.stdin.take() {
        Some(mut pipe) => pipe.write_all(text.as_bytes()),
        None => Err(std::io::ErrorKind::BrokenPipe.into()),
    };
    if let Err(e) = sent {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("cannot reach wtype: {e}"));
    }
    Ok(child)
}

/// Erase `erase` characters, then type `text`. The backspaces go in with the
/// text: given as `-k` options, they make `wtype` change its key map as well.
fn type_out(erase: usize, text: &str, delay_ms: u64) -> Result<Typing, String> {
    let mut rest = parts(&("\u{8}".repeat(erase) + text));
    let first = rest.pop_front().unwrap_or_default();
    Ok(Typing {
        wtype: wtype(&first, delay_ms)?,
        rest,
        since: Instant::now(),
        ends_open: text.ends_with(char::is_whitespace),
    })
}

/// Take the lock that only one omamacro can hold. It lasts as long as the file.
fn only_one(dir: &Path) -> Result<fs::File, String> {
    let lock = fs::File::create(dir.join("lock")).map_err(|e| format!("cannot lock: {e}"))?;
    match unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } {
        0 => Ok(lock),
        _ => Err("omamacro is already running".into()),
    }
}

/// Where a pause is remembered, so a restart does not undo it.
fn paused_mark() -> PathBuf {
    config::path().with_file_name("paused")
}

struct Daemon {
    cfg: Config,
    macros: Vec<MacroDef>,
    notes: Vec<String>,
    events: Events,
    /// Which watcher is attached, counted up for each one.
    generation: u64,
    attached: bool,
    /// Why the watcher could not be attached.
    trouble: Option<String>,
    paused: bool,
    private_app: bool,
    locked: bool,
    typing: Option<Typing>,
    expansions: u64,
    cfg_stamp: Option<(SystemTime, u64)>,
    last_state: String,
    verbose: bool,
}

impl Daemon {
    fn load_config(&mut self) {
        self.cfg_stamp = config_stamp();
        match Config::load() {
            Ok(cfg) => {
                (self.macros, self.notes) = cfg.usable();
                self.cfg = cfg;
            }
            // Keep the macros that were working; say what is wrong.
            Err(e) => self.notes = vec![e],
        }
        for n in &self.notes {
            eprintln!("omamacro: {n}");
        }
        self.detach();
    }

    fn detach(&mut self) {
        self.typing = None;
        if self.attached {
            let _ = hypr::lua(&format!(
                "if OMAMACRO and OMAMACRO.generation == {} then OMAMACRO.stop() end",
                self.generation
            ));
        }
        self.attached = false;
        self.private_app = false;
    }

    /// Attach, keep or take away the watcher, to match the pause and the lock.
    fn settle(&mut self) {
        let Some(locked) = hypr::screen_locked() else {
            self.attached = false;
            self.say_trouble(Some("cannot reach Hyprland".into()));
            return;
        };
        self.locked = locked;
        if self.paused || self.locked || self.macros.is_empty() {
            self.detach();
            self.trouble = None;
            return;
        }
        if self.events.stream.is_none() && !self.events.connect() {
            self.attached = false;
            self.say_trouble(Some("cannot reach Hyprland".into()));
            return;
        }
        if self.attached {
            match self.renew() {
                Some(private) => {
                    self.private_app = private;
                    return;
                }
                None => self.attached = false,
            }
        }
        self.generation += 1;
        let source = watcher::source(self.generation, &self.macros, &self.cfg.settings.pause_in);
        let failed = hypr::lua(&source).err();
        self.attached = failed.is_none();
        match self.renew() {
            Some(private) => self.private_app = private,
            None => self.attached = false,
        }
        let trouble = (!self.attached).then(|| {
            format!(
                "Hyprland did not take the watcher. It needs Hyprland 0.56 or later with a Lua config. {}",
                failed.unwrap_or_default()
            )
        });
        self.say_trouble(trouble);
    }

    /// Note why it is not listening, and log it once.
    fn say_trouble(&mut self, trouble: Option<String>) {
        if let Some(t) = &trouble
            && self.trouble != trouble
        {
            eprintln!("omamacro: {t}");
        }
        self.trouble = trouble;
    }

    /// Tell the watcher omamacro is still here. Answers whether a password
    /// app has focus, or nothing if the watcher is gone.
    fn renew(&self) -> Option<bool> {
        let reply = hypr::lua(&format!(
            "return OMAMACRO and OMAMACRO.generation == {} and OMAMACRO.renew() or 'gone'",
            self.generation
        ));
        match reply.as_deref() {
            Ok("looking") => Some(false),
            Ok("private") => Some(true),
            _ => None,
        }
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Typed { generation, index } => {
                if generation == self.generation && self.attached {
                    self.expand(index);
                }
            }
            // Locking the screen takes focus from the window that had it.
            Event::Focus => {
                self.stop_typing();
                self.settle();
            }
            Event::Reloaded => {
                self.stop_typing();
                self.attached = false;
                self.settle();
            }
        }
    }

    fn expand(&mut self, index: usize) {
        // Lua counts from one.
        let Some(m) = index.checked_sub(1).and_then(|i| self.macros.get(i)) else {
            return;
        };
        let started = expand::render(&m.replace, &chrono::Local::now()).and_then(|text| {
            if hypr::screen_locked() != Some(false) {
                return Err("the screen is locked, so nothing was typed".into());
            }
            // A date can grow between the check and now, but not by much.
            let text: String = text.chars().take(config::MAX_REPLACE).collect();
            let erase = m.trigger.chars().count();
            type_out(erase, &text, self.cfg.settings.key_delay_ms)
        });
        match started {
            Ok(typing) => self.typing = Some(typing),
            Err(e) => {
                eprintln!("omamacro: {e}");
                self.tell_typed(false);
            }
        }
    }

    fn tell_typed(&self, ends_open: bool) {
        let _ = hypr::lua(&format!("if OMAMACRO then OMAMACRO.typed({ends_open}) end"));
    }

    /// See whether the replacement being typed is finished.
    fn check_typing(&mut self) {
        let Some(typing) = self.typing.as_mut() else {
            return;
        };
        let ends_open = typing.ends_open;
        match typing.wtype.try_wait() {
            Ok(None) if typing.since.elapsed() < TYPING_LIMIT => return,
            Ok(Some(status)) if status.success() => {
                if let Some(next) = typing.rest.pop_front() {
                    match wtype(&next, self.cfg.settings.key_delay_ms) {
                        Ok(child) => {
                            typing.wtype = child;
                            return;
                        }
                        Err(e) => {
                            eprintln!("omamacro: {e}");
                            self.typing = None;
                            self.tell_typed(false);
                            return;
                        }
                    }
                }
                self.expansions += 1;
                if self.verbose {
                    eprintln!("omamacro: expanded a macro");
                }
            }
            Ok(Some(_)) => eprintln!("omamacro: wtype could not type the replacement"),
            _ => eprintln!("omamacro: wtype took too long and was stopped"),
        }
        self.typing = None;
        self.tell_typed(ends_open);
    }

    /// Stop a replacement part way, because its text would go somewhere else.
    fn stop_typing(&mut self) {
        if self.typing.take().is_some() {
            eprintln!("omamacro: stopped typing, because the focus moved");
            self.tell_typed(false);
        }
    }

    fn status(&self) -> String {
        let mut notes: Vec<&String> = self.trouble.iter().chain(&self.notes).collect();
        notes.truncate(20);
        serde_json::json!({
            "running": true,
            "paused": self.paused,
            "paused_for_app": self.private_app,
            "paused_for_lock": self.locked,
            "listening": self.attached && !self.private_app,
            "macros": self.macros.len(),
            "expansions": self.expansions,
            "config": config::path(),
            "notes": notes,
        })
        .to_string()
    }

    fn write_state(&mut self) {
        let state = self.status();
        if state == self.last_state {
            return;
        }
        let tmp = state_path().with_extension("json.tmp");
        let written = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .and_then(|mut f| f.write_all(state.as_bytes()))
            .and_then(|_| fs::rename(&tmp, state_path()));
        if written.is_ok() {
            self.last_state = state;
        }
    }

    fn pause(&mut self, paused: bool) {
        self.paused = paused;
        let mark = paused_mark();
        let kept = if paused {
            fs::write(&mark, "").is_ok()
        } else {
            let _ = fs::remove_file(&mark);
            !mark.exists()
        };
        if !kept {
            eprintln!("omamacro: could not remember this for the next start");
        }
    }

    fn command(&mut self, stream: UnixStream) {
        let _ = stream.set_nonblocking(false);
        let limit = Some(Duration::from_millis(300));
        let _ = stream.set_read_timeout(limit);
        let _ = stream.set_write_timeout(limit);
        // Every command is one short line, sent in one go.
        let mut buf = [0u8; 64];
        let Ok(n) = (&stream).read(&mut buf) else {
            return;
        };
        let line = String::from_utf8_lossy(&buf[..n]);
        match line.trim() {
            "pause" => self.pause(true),
            "resume" => self.pause(false),
            "toggle" => self.pause(!self.paused),
            "reload" => self.load_config(),
            "status" => {}
            _ => {
                let _ = (&stream).write_all(b"{\"error\":\"unknown command\"}\n");
                return;
            }
        }
        self.settle();
        let _ = (&stream).write_all(format!("{}\n", self.status()).as_bytes());
    }
}

pub fn run(verbose: bool, start_paused: bool) -> Result<(), String> {
    // Keep the few characters in memory out of core dumps, and stop other
    // programs of the same user from reading them out of this process.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return Err("cannot protect its memory from other programs".into());
    }
    let dir = runtime_dir();
    let made = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .and_then(|_| fs::symlink_metadata(&dir))
        .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    if !made.is_dir() || made.uid() != unsafe { libc::getuid() } || made.mode() & 0o077 != 0 {
        return Err(format!(
            "{} must be your own folder, closed to everyone else (chmod 700 it)",
            dir.display()
        ));
    }
    let _lock = only_one(&dir)?;
    let _ = fs::remove_file(socket_path());
    let listener = UnixListener::bind(socket_path())
        .map_err(|e| format!("cannot open {}: {e}", socket_path().display()))?;
    fs::set_permissions(socket_path(), fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("cannot protect {}: {e}", socket_path().display()))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;

    unsafe {
        libc::signal(
            libc::SIGINT,
            on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGTERM,
            on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t,
        );
    }

    if !config::path().exists() {
        Config::default().save()?;
        eprintln!(
            "omamacro: wrote a starter macros file at {}",
            config::path().display()
        );
    }

    let mut d = Daemon {
        cfg: Config::default(),
        macros: Vec::new(),
        notes: Vec::new(),
        events: Events::default(),
        generation: u64::from(std::process::id()) << 20,
        attached: false,
        trouble: None,
        paused: start_paused || paused_mark().exists(),
        private_app: false,
        locked: false,
        typing: None,
        expansions: 0,
        cfg_stamp: None,
        last_state: String::new(),
        verbose,
    };
    d.load_config();
    d.settle();
    eprintln!(
        "omamacro: {} macro(s), {}",
        d.macros.len(),
        match (d.attached, d.paused) {
            (true, _) => "listening",
            (_, true) => "paused",
            _ => "not listening yet",
        }
    );

    let mut last_tick = Instant::now();
    while !STOP.load(Ordering::SeqCst) {
        d.write_state();
        let mut fds = vec![libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        }];
        if let Some(s) = &d.events.stream {
            fds.push(libc::pollfd {
                fd: s.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
        let mut wait = TICK.saturating_sub(last_tick.elapsed()).as_millis() as libc::c_int;
        if d.typing.is_some() {
            wait = wait.min(3);
        }
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, wait.max(1)) };
        if n < 0 {
            continue;
        }
        if fds[0].revents != 0 {
            while let Ok((stream, _)) = listener.accept() {
                d.command(stream);
            }
        }
        if fds.get(1).is_some_and(|f| f.revents != 0) {
            for event in d.events.drain() {
                d.handle(event);
            }
        }
        d.check_typing();
        if last_tick.elapsed() >= TICK {
            last_tick = Instant::now();
            if config_stamp() != d.cfg_stamp {
                d.load_config();
            }
            d.settle();
        }
    }

    d.detach();
    drop(d);
    let _ = fs::remove_file(socket_path());
    // Left behind on purpose, so anything watching the file sees the stop.
    let _ = fs::write(state_path(), "{\"running\":false}");
    eprintln!("omamacro: stopped");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_split_where_wtype_would_need_a_new_key_map() {
        assert_eq!(parts("2026-12-25 - "), ["2026-12-25 - "]);
        assert_eq!(parts(&"ab".repeat(900)).len(), 1);
        let text = "a".repeat(100) + "b" + &"ab".repeat(60) + "c";
        let split = parts(&text);
        assert_eq!(
            split,
            [
                "a".repeat(100),
                "b".to_owned() + &"ab".repeat(60),
                "c".into()
            ]
        );
        let many: String = (0xe0..0x17f).filter_map(char::from_u32).collect();
        assert_eq!(parts(&many).len(), 2);
        assert_eq!(parts(&many).into_iter().collect::<String>(), many);
    }
}
