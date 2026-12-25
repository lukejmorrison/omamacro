//! Talking to Hyprland: handing it the watcher and hearing back from it.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use std::{env, fs};

/// What omamacro cares about on Hyprland's event socket. Everything else on
/// it, window titles included, is dropped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// The watcher of this generation saw the trigger of this macro.
    Typed {
        generation: u64,
        index: usize,
    },
    Focus,
    /// Hyprland read its config again, which throws the watcher away.
    Reloaded,
}

fn parse(line: &str) -> Option<Event> {
    let (name, data) = line.split_once(">>")?;
    match name {
        "custom" => {
            let (generation, index) = data.strip_prefix("omamacro,")?.split_once(',')?;
            Some(Event::Typed {
                generation: generation.parse().ok()?,
                index: index.parse().ok()?,
            })
        }
        "activewindow" => Some(Event::Focus),
        "configreloaded" => Some(Event::Reloaded),
        _ => None,
    }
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

fn ask_in(dir: &Path, request: &str) -> Option<String> {
    let mut socket = UnixStream::connect(dir.join(".socket.sock")).ok()?;
    let limit = Some(Duration::from_millis(500));
    socket.set_read_timeout(limit).ok()?;
    socket.set_write_timeout(limit).ok()?;
    socket.write_all(request.as_bytes()).ok()?;
    let mut reply = String::new();
    socket.take(1 << 16).read_to_string(&mut reply).ok()?;
    Some(reply.trim().to_string())
}

/// Run Lua in Hyprland and give back what it returns, or what went wrong.
pub fn lua(code: &str) -> Result<String, String> {
    let dir = hypr_dir().ok_or("Hyprland is not running")?;
    let reply = ask_in(&dir, &format!("repl {code}")).ok_or("Hyprland did not answer")?;
    match reply.strip_prefix("error:") {
        Some(e) => Err(e.trim().chars().take(200).collect()),
        None => Ok(reply),
    }
}

fn locked_in(dir: &Path) -> Option<bool> {
    let reply: serde_json::Value = serde_json::from_str(&ask_in(dir, "j/locked")?).ok()?;
    reply["locked"].as_bool()
}

/// Whether the screen is locked, or nothing if Hyprland gives no clear answer.
pub fn screen_locked() -> Option<bool> {
    locked_in(&hypr_dir()?)
}

/// Hyprland's event socket.
#[derive(Default)]
pub struct Events {
    pub stream: Option<UnixStream>,
    buf: Vec<u8>,
}

impl Events {
    pub fn connect(&mut self) -> bool {
        self.buf.clear();
        self.stream = hypr_dir()
            .and_then(|dir| UnixStream::connect(dir.join(".socket2.sock")).ok())
            .filter(|s| s.set_nonblocking(true).is_ok());
        self.stream.is_some()
    }

    /// The events that have come in, in order.
    pub fn drain(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        let Some(stream) = self.stream.as_mut() else {
            return events;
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
            events.extend(parse(String::from_utf8_lossy(&line).trim_end()));
        }
        if self.buf.len() > 1 << 16 {
            self.buf.clear();
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn keeps_only_the_events_it_needs() {
        let mut events = Events::default();
        let (mut a, b) = UnixStream::pair().unwrap();
        b.set_nonblocking(true).unwrap();
        events.stream = Some(b);
        a.write_all(b"windowtitle>>55\nactivewindow>>Bitwarden,My vault\ncustom>>omamacro,7,2\ncustom>>omamacro,x,2\ncustom>>other,7,2\nconfigreloaded>>\ncustom>>omamacro,7")
            .unwrap();
        assert_eq!(
            events.drain(),
            vec![
                Event::Focus,
                Event::Typed {
                    generation: 7,
                    index: 2
                },
                Event::Reloaded
            ]
        );
        drop(a);
        assert!(events.drain().is_empty());
        assert!(events.stream.is_none());
    }

    #[test]
    fn asks_whether_the_screen_is_locked() {
        let dir = env::temp_dir().join(format!("omamacro-hypr-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let server = UnixListener::bind(dir.join(".socket.sock")).unwrap();
        let hyprland = std::thread::spawn(move || {
            for reply in [
                "{\"locked\": true}\n",
                "{\"locked\": false}\n",
                "unknown request",
            ] {
                let (mut s, _) = server.accept().unwrap();
                let mut asked = [0u8; 8];
                s.read_exact(&mut asked).unwrap();
                assert_eq!(&asked, b"j/locked");
                s.write_all(reply.as_bytes()).unwrap();
            }
        });
        assert_eq!(locked_in(&dir), Some(true));
        assert_eq!(locked_in(&dir), Some(false));
        assert_eq!(locked_in(&dir), None);
        hyprland.join().unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }
}
