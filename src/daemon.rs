//! The running watcher: keyboards in, a virtual keyboard out, plus the
//! pause switch and the focused-app check.

use crate::config::{self, Config};
use crate::engine::{Engine, Sink};
use crate::keymap;
use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, Device, EventType, InputEvent, KeyCode, LedCode};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};
use std::{env, fs};

pub const OWN_KEYBOARD: &str = "omamacro virtual keyboard";
const TEST_INPUT: &str = "omamacro selftest input";
const TEST_OUTPUT: &str = "omamacro selftest daemon output";
/// Set by `omamacro selftest` on the copy of itself it starts: that copy
/// listens only to the test keyboard and keeps its keys from the desktop.
const TEST_ENV: &str = "OMAMACRO_SELFTEST";
const YUBICO_VENDOR: u16 = 0x1050;
const TICK: Duration = Duration::from_secs(2);

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

// ---------------------------------------------------------------- output

pub struct UinputSink {
    dev: VirtualDevice,
}

impl UinputSink {
    pub fn new(name: &str) -> Result<Self, String> {
        let mut keys = AttributeSet::<KeyCode>::new();
        for k in keymap::output_keys() {
            keys.insert(k);
        }
        let dev = VirtualDevice::builder()
            .and_then(|b| b.name(name).with_keys(&keys))
            .and_then(|b| b.build())
            .map_err(|e| format!("cannot create a virtual keyboard through /dev/uinput: {e}"))?;
        Ok(UinputSink { dev })
    }

    /// The /dev/input/eventN node of this virtual keyboard.
    pub fn node(&mut self) -> io::Result<PathBuf> {
        self.dev
            .enumerate_dev_nodes_blocking()?
            .next()
            .unwrap_or_else(|| Err(io::Error::other("the virtual keyboard has no device node")))
    }
}

impl Sink for UinputSink {
    fn key(&mut self, key: KeyCode, down: bool) -> io::Result<()> {
        self.dev
            .emit(&[InputEvent::new(EventType::KEY.0, key.code(), down as i32)])
    }
}

// ------------------------------------------------------------- keyboards

type Stamp = (u64, i64, i64);

fn stamp(path: &Path) -> Option<Stamp> {
    let m = fs::metadata(path).ok()?;
    Some((m.ino(), m.ctime(), m.ctime_nsec()))
}

/// Why a device is not listened to, or `None` if it is a keyboard to listen to.
pub fn skip_reason(dev: &Device, ignore: &[String]) -> Option<&'static str> {
    let name = dev.name().unwrap_or("").to_lowercase();
    if name.contains("omamacro") {
        return Some("omamacro's own keyboard");
    }
    let typing = dev.supported_keys().is_some_and(|k| {
        [
            KeyCode::KEY_A,
            KeyCode::KEY_Z,
            KeyCode::KEY_SPACE,
            KeyCode::KEY_ENTER,
        ]
        .iter()
        .all(|key| k.contains(*key))
    });
    if !typing {
        return Some("not a typing keyboard");
    }
    if dev.input_id().vendor() == YUBICO_VENDOR {
        return Some("security key");
    }
    if ignore
        .iter()
        .any(|i| !i.is_empty() && name.contains(&i.to_lowercase()))
    {
        return Some("on the ignore list");
    }
    None
}

fn event_nodes() -> Vec<PathBuf> {
    let mut nodes: Vec<PathBuf> = fs::read_dir("/dev/input")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("event"))
        })
        .collect();
    nodes.sort();
    nodes
}

/// Every input device, with its name and whether omamacro would listen to it.
pub fn survey(ignore: &[String]) -> Vec<(PathBuf, String, Option<String>)> {
    event_nodes()
        .into_iter()
        .map(|p| match Device::open(&p) {
            Ok(d) => {
                let name = d.name().unwrap_or("unnamed").to_string();
                (p, name, skip_reason(&d, ignore).map(String::from))
            }
            Err(e) => (p, "?".into(), Some(format!("cannot open: {e}"))),
        })
        .collect()
}

#[derive(Default)]
struct Keyboards {
    open: HashMap<PathBuf, (Stamp, Device)>,
    skipped: HashMap<PathBuf, Stamp>,
    selftest: bool,
}

impl Keyboards {
    fn close_all(&mut self) {
        self.open.clear();
        self.skipped.clear();
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .open
            .values()
            .map(|(_, d)| d.name().unwrap_or("unnamed").to_string())
            .collect();
        names.sort();
        names
    }

    /// Open keyboards that appeared and drop ones that went away.
    /// Returns true if one went away, along with any key it was holding down.
    fn scan(&mut self, ignore: &[String]) -> bool {
        let nodes = event_nodes();
        let before = self.open.len();
        self.open.retain(|p, (s, _)| stamp(p) == Some(*s));
        self.skipped.retain(|p, s| stamp(p) == Some(*s));
        let lost = self.open.len() < before;
        for p in nodes {
            if self.open.contains_key(&p) || self.skipped.contains_key(&p) {
                continue;
            }
            let Some(s) = stamp(&p) else { continue };
            let mut dev = match Device::open(&p) {
                Ok(dev) => dev,
                // A node that is brand new may still belong to root: look again next time.
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied && self.selftest => continue,
                Err(_) => {
                    self.skipped.insert(p, s);
                    continue;
                }
            };
            let wanted = if self.selftest {
                dev.name() == Some(TEST_INPUT) && dev.grab().is_ok()
            } else {
                skip_reason(&dev, ignore).is_none()
            };
            if wanted && dev.set_nonblocking(true).is_ok() {
                self.open.insert(p, (s, dev));
            } else {
                self.skipped.insert(p, s);
            }
        }
        lost
    }
}

// --------------------------------------------------------------- Hyprland

/// Tells omamacro which app has focus. Only the window class is used; titles
/// are read off the socket and dropped.
#[derive(Default)]
struct Hypr {
    stream: Option<UnixStream>,
    buf: Vec<u8>,
}

fn hypr_dir() -> Option<PathBuf> {
    let base = PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?).join("hypr");
    if let Some(sig) = env::var_os("HYPRLAND_INSTANCE_SIGNATURE") {
        let dir = base.join(sig);
        if dir.join(".socket2.sock").exists() {
            return Some(dir);
        }
    }
    fs::read_dir(&base)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join(".socket2.sock").exists())
        .max_by_key(|p| {
            fs::metadata(p)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH)
        })
}

/// One question to Hyprland's request socket, answered in JSON.
fn ask_hypr(dir: &Path, request: &str) -> Option<serde_json::Value> {
    let mut ask = UnixStream::connect(dir.join(".socket.sock")).ok()?;
    ask.set_read_timeout(Some(Duration::from_millis(500)))
        .ok()?;
    ask.write_all(request.as_bytes()).ok()?;
    let mut reply = String::new();
    ask.take(1 << 20).read_to_string(&mut reply).ok()?;
    serde_json::from_str(&reply).ok()
}

/// Whether the screen is locked. No answer counts as not locked.
fn screen_locked() -> bool {
    hypr_dir()
        .and_then(|dir| ask_hypr(&dir, "j/locked"))
        .is_some_and(|v| v["locked"] == true)
}

impl Hypr {
    /// Connect to the event socket. Returns the class focused right now.
    fn connect(&mut self) -> Option<String> {
        let dir = hypr_dir()?;
        let stream = UnixStream::connect(dir.join(".socket2.sock")).ok()?;
        stream.set_nonblocking(true).ok()?;
        self.stream = Some(stream);
        self.buf.clear();
        Some(
            ask_hypr(&dir, "j/activewindow")?
                .get("class")
                .and_then(|c| c.as_str())
                .unwrap_or("")
                .to_string(),
        )
    }

    /// Read pending events. Returns the class of each focus change, in order.
    fn drain(&mut self) -> Vec<String> {
        let mut classes = Vec::new();
        let Some(stream) = self.stream.as_mut() else {
            return classes;
        };
        let mut chunk = [0u8; 4096];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => {
                    self.stream = None;
                    break;
                }
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    self.stream = None;
                    break;
                }
            }
        }
        while let Some(end) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=end).collect();
            if let Some(rest) = line.strip_prefix(b"activewindow>>") {
                let class = rest
                    .split(|b| *b == b',' || *b == b'\n')
                    .next()
                    .unwrap_or(b"");
                classes.push(String::from_utf8_lossy(class).into_owned());
            }
        }
        if self.buf.len() > 1 << 16 {
            self.buf.clear();
        }
        classes
    }
}

fn class_is_private(class: &str, pause_in: &[String]) -> bool {
    let class = class.to_lowercase();
    pause_in
        .iter()
        .any(|p| !p.is_empty() && class.contains(&p.to_lowercase()))
}

// ---------------------------------------------------------------- control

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

struct Daemon {
    cfg: Config,
    notes: Vec<String>,
    engine: Engine,
    sink: UinputSink,
    keyboards: Keyboards,
    hypr: Hypr,
    paused: bool,
    private_app: bool,
    locked: bool,
    selftest: bool,
    expansions: u64,
    cfg_stamp: Option<(SystemTime, u64)>,
    last_state: String,
    verbose: bool,
}

impl Daemon {
    fn listening(&self) -> bool {
        !self.paused && !self.private_app && !self.locked
    }

    /// Close the keyboards while the screen is locked, so the password typed
    /// there is not read.
    fn check_lock(&mut self) {
        let locked = !self.selftest && screen_locked();
        if locked != self.locked {
            self.locked = locked;
            self.apply_listening();
        }
    }

    fn load_config(&mut self) {
        self.cfg_stamp = config_stamp();
        match Config::load() {
            Ok(cfg) => {
                let (macros, notes) = cfg.usable();
                self.expansions += self.engine.expansions;
                self.engine = Engine::new(macros, cfg.settings.key_delay_ms);
                self.cfg = cfg;
                self.notes = notes;
            }
            // Keep the macros that were working; say what is wrong.
            Err(e) => self.notes = vec![e],
        }
        for n in &self.notes {
            eprintln!("omamacro: {n}");
        }
    }

    /// Open or close the keyboards to match the pause state.
    fn apply_listening(&mut self) {
        if self.listening() {
            if self.keyboards.scan(&self.cfg.settings.ignore_devices) {
                self.engine.forget_all();
            }
        } else {
            self.keyboards.close_all();
            self.engine.forget_all();
        }
    }

    fn focus_changed(&mut self, class: &str) {
        self.engine.forget();
        let private = class_is_private(class, &self.cfg.settings.pause_in);
        if private != self.private_app {
            self.private_app = private;
            self.apply_listening();
        }
        // Locking the screen takes focus from the window that had it.
        self.check_lock();
    }

    fn status(&self) -> String {
        serde_json::json!({
            "running": true,
            "paused": self.paused,
            "paused_for_app": self.private_app,
            "paused_for_lock": self.locked,
            "listening": self.listening(),
            "keyboards": self.keyboards.names(),
            "macros": self.engine.macro_count(),
            "expansions": self.expansions + self.engine.expansions,
            "config": config::path(),
            "notes": self.notes,
        })
        .to_string()
    }

    fn write_state(&mut self) {
        let state = self.status();
        if state == self.last_state {
            return;
        }
        let tmp = state_path().with_extension("json.tmp");
        if fs::write(&tmp, &state)
            .and_then(|_| fs::rename(&tmp, state_path()))
            .is_ok()
        {
            self.last_state = state;
        }
    }

    fn command(&mut self, stream: UnixStream) {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
        let mut line = String::new();
        if BufReader::new((&stream).take(64))
            .read_line(&mut line)
            .is_err()
        {
            return;
        }
        match line.trim() {
            "pause" => self.paused = true,
            "resume" => self.paused = false,
            "toggle" => self.paused = !self.paused,
            "reload" => self.load_config(),
            "status" => {}
            _ => {
                let _ = (&stream).write_all(b"{\"error\":\"unknown command\"}\n");
                return;
            }
        }
        self.apply_listening();
        let _ = (&stream).write_all(format!("{}\n", self.status()).as_bytes());
    }

    fn read_keyboards(&mut self, ready: &[PathBuf]) {
        for path in ready {
            let Some((_, dev)) = self.keyboards.open.get_mut(path) else {
                continue;
            };
            let mut keys: Vec<(u16, i32)> = Vec::new();
            let alive = match dev.fetch_events() {
                Ok(events) => {
                    keys.extend(
                        events
                            .filter(|e| e.event_type() == EventType::KEY)
                            .map(|e| (e.code(), e.value())),
                    );
                    true
                }
                Err(e) => e.kind() == io::ErrorKind::WouldBlock,
            };
            let caps = keys.iter().any(|(_, v)| *v != 0)
                && dev
                    .get_led_state()
                    .is_ok_and(|l| l.contains(LedCode::LED_CAPSL));
            if !alive {
                self.keyboards.open.remove(path);
                self.engine.forget_all();
                continue;
            }
            let before = self.engine.expansions;
            for (code, value) in keys.drain(..) {
                if let Err(e) = self.engine.on_key(code, value, caps, &mut self.sink) {
                    eprintln!("omamacro: could not type a replacement: {e}");
                }
            }
            if self.verbose && self.engine.expansions != before {
                eprintln!("omamacro: expanded a macro");
            }
        }
    }
}

pub fn run(verbose: bool, start_paused: bool) -> Result<(), String> {
    // Keep the few characters in memory out of core dumps, and stop other
    // programs of the same user from reading them out of this process.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return Err("cannot protect its memory from other programs".into());
    }
    let dir = runtime_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    if ask("status").is_some() {
        return Err("omamacro is already running".into());
    }
    let _ = fs::remove_file(socket_path());
    let listener = UnixListener::bind(socket_path())
        .map_err(|e| format!("cannot open {}: {e}", socket_path().display()))?;
    let _ = fs::set_permissions(socket_path(), fs::Permissions::from_mode(0o600));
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

    let selftest = env::var_os(TEST_ENV).is_some();
    let mut d = Daemon {
        cfg: Config::default(),
        notes: Vec::new(),
        engine: Engine::new(Vec::new(), 2),
        sink: UinputSink::new(if selftest { TEST_OUTPUT } else { OWN_KEYBOARD })?,
        keyboards: Keyboards {
            selftest,
            ..Keyboards::default()
        },
        hypr: Hypr::default(),
        paused: start_paused,
        private_app: false,
        locked: !selftest && screen_locked(),
        selftest,
        expansions: 0,
        cfg_stamp: None,
        last_state: String::new(),
        verbose,
    };
    d.load_config();
    match d.hypr.connect() {
        Some(class) => d.private_app = class_is_private(&class, &d.cfg.settings.pause_in),
        None => {
            eprintln!("omamacro: Hyprland not found, so it cannot pause itself in password apps")
        }
    }
    d.apply_listening();
    eprintln!(
        "omamacro: {} macro(s), {} keyboard(s){}",
        d.engine.macro_count(),
        d.keyboards.open.len(),
        if d.paused { ", paused" } else { "" }
    );
    for name in d.keyboards.names() {
        eprintln!("omamacro: listening to {name}");
    }

    let mut last_tick = Instant::now();
    while !STOP.load(Ordering::SeqCst) {
        d.write_state();
        let mut fds = vec![libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        }];
        let hypr_at = d.hypr.stream.as_ref().map(|s| {
            fds.push(libc::pollfd {
                fd: s.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
            fds.len() - 1
        });
        let first_kbd = fds.len();
        let paths: Vec<PathBuf> = d.keyboards.open.keys().cloned().collect();
        for p in &paths {
            fds.push(libc::pollfd {
                fd: d.keyboards.open[p].1.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
        let wait = TICK.saturating_sub(last_tick.elapsed()).as_millis() as libc::c_int;
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, wait.max(1)) };
        if n < 0 {
            continue;
        }

        if fds[0].revents != 0 {
            while let Ok((stream, _)) = listener.accept() {
                d.command(stream);
            }
        }
        if hypr_at.is_some_and(|i| fds[i].revents != 0) {
            for class in d.hypr.drain() {
                d.focus_changed(&class);
            }
        }
        let ready: Vec<PathBuf> = paths
            .iter()
            .enumerate()
            .filter(|(i, _)| fds[first_kbd + i].revents != 0)
            .map(|(_, p)| p.clone())
            .collect();
        d.read_keyboards(&ready);

        if last_tick.elapsed() >= TICK {
            last_tick = Instant::now();
            if config_stamp() != d.cfg_stamp {
                d.load_config();
            }
            if d.hypr.stream.is_none()
                && let Some(class) = d.hypr.connect()
            {
                d.focus_changed(&class);
            }
            d.check_lock();
            d.apply_listening();
        }
    }

    drop(d);
    let _ = fs::remove_file(socket_path());
    // Left behind on purpose, so anything watching the file sees the stop.
    let _ = fs::write(state_path(), "{\"running\":false}");
    eprintln!("omamacro: stopped");
    Ok(())
}

// --------------------------------------------------------------- selftest

fn grabbed(node: &Path) -> io::Result<Device> {
    // A new device node belongs to root for a moment, until udev hands it to
    // the input group, so the first tries can be refused.
    let mut tries = 0;
    let mut dev = loop {
        match Device::open(node) {
            Ok(dev) => break dev,
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && tries < 40 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(e),
        }
    };
    // Grabbing means only this process gets the keys: the desktop sees none.
    dev.grab()?;
    dev.set_nonblocking(true)?;
    Ok(dev)
}

fn key_events(dev: &mut Device) -> Vec<(u16, i32)> {
    match dev.fetch_events() {
        Ok(events) => events
            .filter(|e| e.event_type() == EventType::KEY)
            .map(|e| (e.code(), e.value()))
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Types on a private keyboard and reads each key back as it goes, the way a
/// desktop would, so the kernel's small per-reader queue never overflows.
struct Loopback {
    // The reader goes first so it is closed before its keyboard is removed.
    reader: Device,
    sink: UinputSink,
    seen: Vec<(u16, i32)>,
}

impl Loopback {
    fn new(name: &str) -> Result<Self, String> {
        let mut sink = UinputSink::new(name)?;
        let node = sink.node().map_err(|e| e.to_string())?;
        let reader = grabbed(&node).map_err(|e| format!("cannot read {}: {e}", node.display()))?;
        Ok(Loopback {
            reader,
            sink,
            seen: Vec::new(),
        })
    }
}

impl Sink for Loopback {
    fn key(&mut self, key: KeyCode, down: bool) -> io::Result<()> {
        self.sink.key(key, down)
    }
    fn wait(&mut self, d: Duration) {
        std::thread::sleep(d.max(Duration::from_millis(1)));
        self.seen.extend(key_events(&mut self.reader));
    }
}

/// Run the real path, kernel included, on two throwaway keyboards that only
/// this process can hear. Nothing reaches the desktop or the focused window.
pub fn selftest() -> Result<String, String> {
    let io_err = |e: io::Error| e.to_string();
    let mut fake = Loopback::new("omamacro selftest loopback in")?;
    let mut out = Loopback::new("omamacro selftest loopback out")?;
    std::thread::sleep(Duration::from_millis(100));

    let (macros, _) = Config::default().usable();
    let mut engine = Engine::new(macros, 1);
    let before = chrono::Local::now();
    crate::engine::type_out(&mut fake, 0, "x /rdate", Duration::from_millis(1)).map_err(io_err)?;
    fake.wait(Duration::from_millis(50));
    if fake.seen.len() != 16 {
        return Err(format!(
            "read {} key events from the test keyboard, expected 16",
            fake.seen.len()
        ));
    }
    for (code, value) in std::mem::take(&mut fake.seen) {
        engine
            .on_key(code, value, false, &mut out)
            .map_err(io_err)?;
    }
    out.wait(Duration::from_millis(50));
    let after = chrono::Local::now();

    let (backspaces, text) = decode(&out.seen)?;
    if backspaces != 6 {
        return Err(format!("erased {backspaces} characters, expected 6"));
    }
    check_stamp(&text, before, after)?;
    Ok(text)
}

/// Key events as the erase count and the text an app would end up with.
fn decode(events: &[(u16, i32)]) -> Result<(usize, String), String> {
    let (mut backspaces, mut text, mut shift) = (0, String::new(), false);
    for (code, value) in events {
        let key = KeyCode::new(*code);
        if key == KeyCode::KEY_LEFTSHIFT {
            shift = *value != 0;
        } else if *value == 1 && key == KeyCode::KEY_BACKSPACE {
            if !text.is_empty() {
                return Err("erased after it started typing".into());
            }
            backspaces += 1;
        } else if *value == 1 {
            text.push(keymap::to_char(key, shift, false).unwrap_or('?'));
        }
    }
    Ok((backspaces, text))
}

fn check_stamp(
    text: &str,
    before: chrono::DateTime<chrono::Local>,
    after: chrono::DateTime<chrono::Local>,
) -> Result<(), String> {
    let parsed = text
        .strip_suffix(" - ")
        .and_then(|s| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %I%M %p").ok())
        .ok_or_else(|| format!("typed {text:?}, which is not \"YYYY-MM-DD HHMM AM/PM - \""))?;
    // The stamp has no seconds, so it can read up to a minute early.
    let slack = chrono::Duration::seconds(1);
    if parsed < before.naive_local() - chrono::Duration::seconds(61)
        || parsed > after.naive_local() + slack
    {
        return Err(format!("typed {text:?}, which is not the current time"));
    }
    Ok(())
}

struct KillOnDrop(std::process::Child, PathBuf);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = fs::remove_dir_all(&self.1);
    }
}

fn wait_for<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> Result<T, String> {
    let start = Instant::now();
    loop {
        if let Some(v) = check() {
            return Ok(v);
        }
        if start.elapsed() > Duration::from_secs(6) {
            return Err(format!("gave up waiting for {what}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Start a second omamacro that hears only a test keyboard, and check the
/// whole thing: finding the keyboard, expanding, pause, resume, picking up a
/// changed macros file, and cleaning up. The test keyboard's keys are kept
/// from the desktop for as long as that copy holds it, and this function
/// types only while it does.
pub fn selftest_daemon() -> Result<Vec<String>, String> {
    let io_err = |e: io::Error| e.to_string();
    let mut done = Vec::new();
    let dir = runtime_dir().join(format!("selftest-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(io_err)?;
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    let cfg_path = dir.join("macros.toml");
    let write_cfg = |extra: &str| {
        let text = format!(
            "[settings]\nkey_delay_ms = 1\npause_in = []\n\n[[macro]]\ntrigger = \"/rdate\"\nreplace = \"{{date:%Y-%m-%d %I%M %p}} - \"\n{extra}"
        );
        fs::write(&cfg_path, text).map_err(io_err)
    };
    write_cfg("")?;

    let mut input = UinputSink::new(TEST_INPUT)?;
    let exe = env::current_exe().map_err(io_err)?;
    let child = std::process::Command::new(exe)
        .arg("run")
        .env(TEST_ENV, "1")
        .env("OMAMACRO_RUNTIME_DIR", &dir)
        .env("OMAMACRO_CONFIG", &cfg_path)
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(io_err)?;
    let mut child = KillOnDrop(child, dir.clone());
    let socket = dir.join("control.sock");

    let status =
        || -> Option<serde_json::Value> { serde_json::from_str(&ask_at(&socket, "status")?).ok() };
    let holding = |v: &serde_json::Value| {
        v["keyboards"]
            .as_array()
            .is_some_and(|k| k.len() == 1 && k[0] == TEST_INPUT)
    };
    let wait_holding = || {
        wait_for("omamacro to open the test keyboard", || {
            status().filter(holding)
        })
    };
    wait_holding()?;
    done.push("found and opened the test keyboard, and only that one".to_string());

    let out_node = wait_for("omamacro's virtual keyboard", || {
        event_nodes()
            .into_iter()
            .find(|p| Device::open(p).is_ok_and(|d| d.name() == Some(TEST_OUTPUT)))
    })?;
    let mut out = grabbed(&out_node).map_err(io_err)?;
    std::thread::sleep(Duration::from_millis(150));

    // Types on the test keyboard, then collects what omamacro typed back.
    let mut round_trip = |typed: &str, keys_back: usize| -> Result<(usize, String), String> {
        if !status().as_ref().is_some_and(holding) {
            return Err("omamacro let go of the test keyboard".into());
        }
        crate::engine::type_out(&mut input, 0, typed, Duration::from_millis(2)).map_err(io_err)?;
        let mut seen: Vec<(u16, i32)> = Vec::new();
        let start = Instant::now();
        while seen.iter().filter(|(_, v)| *v == 1).count() < keys_back
            && start.elapsed() < Duration::from_secs(2)
        {
            std::thread::sleep(Duration::from_millis(2));
            seen.extend(key_events(&mut out));
        }
        std::thread::sleep(Duration::from_millis(50));
        seen.extend(key_events(&mut out));
        decode(&seen)
    };

    let before = chrono::Local::now();
    let (erased, text) = round_trip("x /rdate", 29)?;
    if erased != 6 {
        return Err(format!(
            "the running omamacro erased {erased} characters, expected 6"
        ));
    }
    check_stamp(&text, before, chrono::Local::now())?;
    done.push(format!(
        "typing \"x /rdate\" erased 6 characters and typed {text:?}"
    ));

    let (erased, text) = round_trip("update rdate and/rdate /rdat ", 0)?;
    if erased != 0 || !text.is_empty() {
        return Err(format!("typed {text:?} when no trigger was typed"));
    }
    done.push("ordinary words and near misses typed nothing".to_string());

    let paused: serde_json::Value = ask_at(&socket, "pause")
        .and_then(|r| serde_json::from_str(&r).ok())
        .ok_or("no answer to pause")?;
    if paused["listening"] != false || paused["keyboards"].as_array().is_none_or(|k| !k.is_empty())
    {
        return Err("pause did not close the keyboards".into());
    }
    let on_disk: serde_json::Value = wait_for("the state file to say paused", || {
        let v: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("state.json")).ok()?).ok()?;
        (v["paused"] == true).then_some(v)
    })?;
    if on_disk["listening"] != false {
        return Err("the state file disagrees about pause".into());
    }
    done.push("pause closed the keyboards".to_string());

    ask_at(&socket, "resume").ok_or("no answer to resume")?;
    wait_holding()?;
    let (erased, text) = round_trip("/rdate", 29)?;
    if erased != 6 || !text.ends_with(" - ") {
        return Err("no expansion after resume".into());
    }
    done.push("resume opened them again and /rdate worked".to_string());

    // A changed macros file is picked up by itself within a few seconds.
    std::thread::sleep(Duration::from_millis(20));
    write_cfg("\n[[macro]]\ntrigger = \";t\"\nreplace = \"It works {Comment)\"\n")?;
    wait_for("the new macro to load", || {
        status().filter(|v| v["macros"] == 2)
    })?;
    let (erased, text) = round_trip("a ;t", 19)?;
    if (erased, text.as_str()) != (2, "It works {Comment)") {
        return Err(format!("the new macro erased {erased} and typed {text:?}"));
    }
    done.push(
        "a macro added to the file was picked up and typed, capitals and symbols included"
            .to_string(),
    );

    write_cfg(
        "enabled = false\n\n[[macro]]\ntrigger = \";t\"\nreplace = \"It works {Comment)\"\n",
    )?;
    wait_for("the macro to turn off", || {
        status().filter(|v| v["macros"] == 1)
    })?;
    let (erased, text) = round_trip("a /rdate", 0)?;
    if erased != 0 || !text.is_empty() {
        return Err(format!("a macro that is off still typed {text:?}"));
    }
    let (erased, _) = round_trip(" ;t", 19)?;
    if erased != 2 {
        return Err("turning one macro off stopped another".into());
    }
    done.push("a macro turned off typed nothing while the other kept working".to_string());

    // Let go of omamacro's keyboard before it goes away.
    drop(out);
    unsafe { libc::kill(child.0.id() as libc::pid_t, libc::SIGTERM) };
    wait_for("omamacro to stop", || child.0.try_wait().ok().flatten())?;
    let state = fs::read_to_string(dir.join("state.json")).unwrap_or_default();
    if socket.exists() || state != "{\"running\":false}" {
        return Err("stopping left its socket behind or did not mark itself stopped".into());
    }
    done.push("stopping removed its socket and marked itself stopped".to_string());
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_classes_match_loosely() {
        let list = Config::default().settings.pause_in;
        assert!(class_is_private("Bitwarden", &list));
        assert!(class_is_private("org.keepassxc.KeePassXC", &list));
        assert!(class_is_private("pinentry-qt", &list));
        assert!(!class_is_private("com.mitchellh.ghostty", &list));
        assert!(!class_is_private("", &list));
        assert!(!class_is_private("anything", &[String::new()]));
    }

    #[test]
    fn focus_events_give_the_class_only() {
        let mut h = Hypr::default();
        let (mut a, b) = UnixStream::pair().unwrap();
        b.set_nonblocking(true).unwrap();
        h.stream = Some(b);
        a.write_all(b"workspace>>2\nactivewindow>>Bitwarden,My vault, personal\nactivewindowv2>>55ab\nactivewindow>>,\nwindowtitle>>half")
            .unwrap();
        assert_eq!(h.drain(), vec!["Bitwarden".to_string(), String::new()]);
        assert_eq!(h.buf, b"windowtitle>>half");
        drop(a);
        assert!(h.drain().is_empty());
        assert!(h.stream.is_none());
    }

    #[test]
    fn asks_hyprland_whether_the_screen_is_locked() {
        let dir = env::temp_dir().join(format!("omamacro-hypr-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let server = UnixListener::bind(dir.join(".socket.sock")).unwrap();
        let hyprland = std::thread::spawn(move || {
            let (mut s, _) = server.accept().unwrap();
            let mut asked = [0u8; 8];
            s.read_exact(&mut asked).unwrap();
            s.write_all(b"\n{\n    \"locked\": true\n}\n").unwrap();
            asked
        });
        let reply = ask_hypr(&dir, "j/locked").unwrap();
        assert_eq!(&hyprland.join().unwrap(), b"j/locked");
        assert_eq!(reply["locked"], true);
        fs::remove_dir_all(&dir).unwrap();
        assert!(ask_hypr(&dir, "j/locked").is_none());
    }
}
