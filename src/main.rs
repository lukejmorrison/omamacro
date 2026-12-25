mod config;
mod daemon;
mod engine;
mod expand;
mod keymap;
mod matcher;

use config::{Config, MacroDef};
use std::process::ExitCode;

const USAGE: &str = "\
omamacro: type a short trigger, get the text you saved for it.

  omamacro run [--paused] [--verbose]   Start watching the keyboard (stays in the foreground)
  omamacro pause | resume | toggle      Stop or start listening. While paused the keyboards are closed
  omamacro status [--json]              Is it running, paused, and on which keyboards

  omamacro list [--json]                Show the macros
  omamacro add TRIGGER TEXT [--anywhere]
                                        Add or change a macro. --anywhere also fires inside a word
  omamacro enable | disable TRIGGER     Turn one macro on or off without deleting it
  omamacro remove TRIGGER               Delete a macro
  omamacro preview TRIGGER              Print what a macro would type right now

  omamacro devices                      Which keyboards it would listen to, and which it skips
  omamacro selftest                     Check reading and typing on two private test keyboards
  omamacro path                         Where the macros file is

In TEXT, {date} is YYYY-MM-DD, {time} is HHMMSS and {date:FORMAT} takes a strftime format.
Example: omamacro add /rdate '{date:%Y-%m-%d %I%M %p} - '
";

fn control(command: &str, json: bool) -> Result<(), String> {
    let Some(reply) = daemon::ask(command) else {
        if json {
            println!("{{\"running\":false}}");
            return Ok(());
        }
        return Err("omamacro is not running. Start it with: omamacro run".into());
    };
    if json {
        println!("{reply}");
        return Ok(());
    }
    let v: serde_json::Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
    let flag = |k: &str| v.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
    let state = if flag("paused") {
        "paused, keyboards closed"
    } else if flag("paused_for_app") {
        "paused while a password app has focus, keyboards closed"
    } else {
        "listening"
    };
    println!("omamacro is {state}");
    println!(
        "macros: {}, expansions since start: {}",
        v["macros"], v["expansions"]
    );
    for name in v["keyboards"].as_array().into_iter().flatten() {
        println!("keyboard: {}", name.as_str().unwrap_or("?"));
    }
    for note in v["notes"].as_array().into_iter().flatten() {
        println!("note: {}", note.as_str().unwrap_or("?"));
    }
    Ok(())
}

fn list(json: bool) -> Result<(), String> {
    let cfg = Config::load()?;
    let now = chrono::Local::now();
    if json {
        let macros: Vec<serde_json::Value> = cfg
            .macros
            .iter()
            .map(|m| {
                serde_json::json!({
                    "trigger": m.trigger,
                    "replace": m.replace,
                    "word": m.word,
                    "enabled": m.enabled,
                    "preview": expand::render(&m.replace, &now).unwrap_or_default(),
                    "error": config::validate(m).err(),
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({ "path": config::path(), "macros": macros })
        );
        return Ok(());
    }
    if cfg.macros.is_empty() {
        println!("No macros yet. Add one with: omamacro add TRIGGER TEXT");
    }
    for m in &cfg.macros {
        let scope = if m.word { "" } else { "  (anywhere)" };
        let off = if m.enabled { "" } else { "  (off)" };
        println!("{:<12} {:?}{scope}{off}", m.trigger, m.replace);
        if let Err(e) = config::validate(m) {
            println!("{:<12} not used: {e}", "");
        }
    }
    Ok(())
}

fn real_main() -> Result<(), String> {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let mut flags: Vec<&str> = Vec::new();
    let mut args: Vec<&str> = Vec::new();
    let mut literal = false;
    for a in &all {
        if !literal && a == "--" {
            literal = true;
        } else if !literal && a.starts_with("--") {
            flags.push(a);
        } else {
            args.push(a);
        }
    }
    let has = |f: &str| flags.contains(&f);
    let known = [
        "--json",
        "--paused",
        "--verbose",
        "--anywhere",
        "--off",
        "--help",
    ];
    if let Some(bad) = flags.iter().find(|f| !known.contains(f)) {
        return Err(format!("unknown option {bad}"));
    }
    if has("--help") {
        print!("{USAGE}");
        return Ok(());
    }

    match args.as_slice() {
        ["run"] => daemon::run(has("--verbose"), has("--paused")),
        [cmd @ ("pause" | "resume" | "toggle" | "status")] => control(cmd, has("--json")),
        ["list"] => list(has("--json")),
        ["add", trigger, replace] => {
            let mut cfg = Config::load()?;
            let m = MacroDef {
                trigger: trigger.to_string(),
                replace: replace.to_string(),
                word: !has("--anywhere"),
                enabled: !has("--off"),
            };
            let added = cfg.upsert(m)?;
            cfg.save()?;
            daemon::ask("reload");
            println!("{} {trigger}", if added { "Added" } else { "Changed" });
            Ok(())
        }
        ["remove", trigger] => {
            let mut cfg = Config::load()?;
            if !cfg.remove(trigger) {
                return Err(format!("there is no macro called {trigger}"));
            }
            cfg.save()?;
            daemon::ask("reload");
            println!("Removed {trigger}");
            Ok(())
        }
        [cmd @ ("enable" | "disable"), trigger] => {
            let on = *cmd == "enable";
            let mut cfg = Config::load()?;
            if !cfg.set_enabled(trigger, on) {
                return Err(format!("there is no macro called {trigger}"));
            }
            cfg.save()?;
            daemon::ask("reload");
            println!("{trigger} is {}", if on { "on" } else { "off" });
            Ok(())
        }
        ["preview", trigger] => {
            let cfg = Config::load()?;
            let m = cfg
                .macros
                .iter()
                .find(|m| m.trigger == *trigger)
                .ok_or_else(|| format!("there is no macro called {trigger}"))?;
            config::validate(m)?;
            println!("{}", expand::render(&m.replace, &chrono::Local::now())?);
            Ok(())
        }
        ["devices"] => {
            let cfg = Config::load()?;
            for (path, name, skip) in daemon::survey(&cfg.settings.ignore_devices) {
                match skip {
                    None => println!("listen  {}  {name}", path.display()),
                    Some(why) => println!("skip    {}  {name}  ({why})", path.display()),
                }
            }
            Ok(())
        }
        ["selftest"] => {
            let text = daemon::selftest()?;
            println!(
                "ok: matching and typing: \"x /rdate\" erased 6 characters and typed {text:?}"
            );
            for line in daemon::selftest_daemon()? {
                println!("ok: running omamacro: {line}");
            }
            Ok(())
        }
        ["path"] => {
            println!("{}", config::path().display());
            Ok(())
        }
        [] | ["help"] => {
            print!("{USAGE}");
            Ok(())
        }
        _ => Err(format!("not a command omamacro knows.\n\n{USAGE}")),
    }
}

fn main() -> ExitCode {
    match real_main() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("omamacro: {e}");
            ExitCode::FAILURE
        }
    }
}
