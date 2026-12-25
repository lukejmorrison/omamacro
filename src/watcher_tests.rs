//! Runs watcher.lua against a stand-in for Hyprland.

use crate::config::{Config, MacroDef};
use crate::watcher;
use mlua::Lua;

const DESKTOP: &str = r#"
timers, fired, handlers, caps, window, now, removed = {}, {}, {}, false, { class = "app" }, 1000, 0
os.time = function() return now end
hl = {
  dsp = { event = function(s) return s end },
  dispatch = function(s) fired[#fired + 1] = s end,
  on = function(name, f) handlers[name] = f; return { remove = function() handlers[name] = nil; removed = removed + 1 end } end,
  get_devices = function() return { { type = "keyboard", caps_lock = caps } } end,
  get_config = function(key) return key == "input.repeat_delay" and 400 or nil end,
  timer = function(f, o) timers[#timers + 1] = { f, o.timeout } end,
  get_active_window = function() return window end,
}
local shift = { ["?"] = 61, [":"] = 47, ["("] = 18 }
local plain = { ["/"] = 61, [" "] = 65, ["."] = 60, ["7"] = 16, ["1"] = 10, [";"] = 47, r = 27, d = 40, a = 38, t = 28, e = 26, n = 57, x = 53, b = 56 }
clock, step, echoes = 0, 5, 1
function send(code, state)
  clock = clock + step
  for _ = 1, echoes do
    local f = handlers["input.keyboard.key"]
    if f then f(code, clock, state) end
  end
end
function down(code) send(code, 1) end
function up(code) send(code, 0) end
function again(code) send(code, 2) end
function tap(code) down(code) up(code) end
function key(c) return plain[c] end
function type_(s)
  for c in s:gmatch(".") do
    local low = c:lower()
    if shift[c] or low ~= c then down(50) tap(shift[c] or plain[low]) up(50) else tap(plain[c]) end
  end
end
function focus(class) handlers["window.active"](class and { class = class }) end
function result() local s = table.concat(fired, " "); local any = #fired > 0; fired = {}; if any and OMAMACRO then OMAMACRO.typed(true) end; return s end
"#;

fn macros(list: &[(&str, bool)]) -> Vec<MacroDef> {
    list.iter()
        .map(|(trigger, word)| MacroDef {
            trigger: trigger.to_string(),
            replace: "x".into(),
            word: *word,
            enabled: true,
        })
        .collect()
}

/// A desktop with the watcher attached, as generation 7.
fn desktop(list: &[(&str, bool)]) -> Lua {
    // With the debug library, which one test uses to look inside.
    let lua = unsafe { Lua::unsafe_new() };
    lua.load(DESKTOP).exec().unwrap();
    let pause_in = Config::default().settings.pause_in;
    lua.load(watcher::source(7, &macros(list), &pause_in))
        .exec()
        .unwrap();
    lua
}

/// Run some typing and give back the messages it sent.
fn after(lua: &Lua, typing: &str) -> String {
    lua.load(typing).exec().unwrap();
    lua.load("return result()").eval().unwrap()
}

#[test]
fn fires_once_at_the_end_of_a_trigger() {
    let lua = desktop(&[("/rdate", true), ("/ab7", true)]);
    assert_eq!(after(&lua, "type_('x /rdat')"), "");
    assert_eq!(after(&lua, "type_('x /rdate')"), "omamacro,7,1");
    assert_eq!(after(&lua, "type_('/ab7')"), "omamacro,7,2");
    assert_eq!(after(&lua, "type_('rdate /rdatx e')"), "");
}

#[test]
fn an_input_method_that_repeats_every_key() {
    let lua = desktop(&[("/rdate", true), ("bb77", true), ("Abe?", true)]);
    lua.load("echoes = 2").exec().unwrap();
    assert_eq!(after(&lua, "type_('x /rdate')"), "omamacro,7,1");
    assert_eq!(after(&lua, "type_(' bb77')"), "omamacro,7,2");
    assert_eq!(after(&lua, "type_(' b77')"), "");
    assert_eq!(after(&lua, "type_(' Abe?')"), "omamacro,7,3");
    assert_eq!(
        after(&lua, "type_(' /rdax') tap(22) type_('te')"),
        "omamacro,7,1"
    );
    // The second report can come after the key was let go.
    lua.load(
        r#"
        echoes = 1
        function type_(s)
          for c in s:gmatch(".") do
            local t = clock
            down(key(c)) up(key(c))
            clock = t
            down(key(c)) up(key(c))
          end
        end"#,
    )
    .exec()
    .unwrap();
    assert_eq!(after(&lua, "type_(' bb77')"), "omamacro,7,2");
}

#[test]
fn keys_from_wtype_are_ignored() {
    let lua = desktop(&[("bb77", true)]);
    assert_eq!(after(&lua, "step = 0 type_('bb77')"), "");
    assert_eq!(
        after(
            &lua,
            "step = 5 type_(' bb') step, clock = 0, 0 type_('x') step, clock = 5, 9000 type_('77')"
        ),
        "omamacro,7,1"
    );
}

#[test]
fn a_word_trigger_needs_the_start_of_a_word() {
    let lua = desktop(&[("/rdate", true), (";e", false)]);
    for text in ["and/rdate", "./rdate", "a7/rdate", "x//rdate"] {
        lua.load("focus('app')").exec().unwrap();
        assert_eq!(after(&lua, &format!("type_('{text}')")), "", "{text}");
    }
    assert_eq!(after(&lua, "type_('(/rdate')"), "omamacro,7,1");
    assert_eq!(after(&lua, "type_('and;e')"), "omamacro,7,2");
}

#[test]
fn text_without_a_space_at_its_end_does_not_start_a_word() {
    let lua = desktop(&[("/rdate", true)]);
    lua.load("type_('/rdate') fired = {} OMAMACRO.typed(false)")
        .exec()
        .unwrap();
    assert_eq!(after(&lua, "type_('/rdate')"), "");
}

#[test]
fn the_longest_trigger_wins() {
    let lua = desktop(&[(";e", false), ("t;e", false)]);
    assert_eq!(after(&lua, "type_('at;e')"), "omamacro,7,2");
}

#[test]
fn waits_until_every_key_is_let_go() {
    let lua = desktop(&[("/ab7", true)]);
    assert_eq!(after(&lua, "type_('/ab') down(16)"), "");
    assert_eq!(after(&lua, "up(16)"), "omamacro,7,1");
    // Two keys rolled together: still waiting for the first one.
    let early: i64 = lua
        .load("type_('/a') down(56) down(16) up(16) return #fired")
        .eval()
        .unwrap();
    assert_eq!(early, 0);
    assert_eq!(after(&lua, "up(56)"), "omamacro,7,1");
}

#[test]
fn typing_on_or_holding_the_key_gives_up() {
    let lua = desktop(&[("/ab7", true)]);
    assert_eq!(
        after(&lua, "type_('/ab') down(16) down(65) up(16) up(65)"),
        ""
    );
    assert_eq!(after(&lua, "type_('/ab') down(16) again(16) up(16)"), "");
}

#[test]
fn a_key_held_until_it_repeats_gives_up() {
    let lua = desktop(&[("/ab7", true)]);
    assert_eq!(
        after(
            &lua,
            "type_('/ab') down(16) assert(timers[1][2] == 380) timers[1][1]() up(16)"
        ),
        ""
    );
    // The timer of an earlier match leaves a later one alone.
    assert_eq!(
        after(
            &lua,
            "type_(' /ab7') type_(' ') OMAMACRO.typed(true) fired = {} type_('/ab') down(16) timers[2][1]() up(16)"
        ),
        "omamacro,7,1"
    );
}

#[test]
fn shift_caps_lock_and_shortcuts() {
    let lua = desktop(&[("Abe?", true), (";1", true)]);
    assert_eq!(after(&lua, "type_('Abe?')"), "omamacro,7,1");
    assert_eq!(after(&lua, "type_('abe?')"), "");
    assert_eq!(after(&lua, "caps = true type_(' Abe?')"), "");
    assert_eq!(after(&lua, "type_(' ;1')"), "omamacro,7,2");
    assert_eq!(
        after(&lua, "caps = false tap(65) tap(47) down(37) tap(10) up(37)"),
        ""
    );
}

#[test]
fn backspace_and_other_keys() {
    let lua = desktop(&[("/rdate", true)]);
    assert_eq!(
        after(&lua, "type_('/rdax') tap(22) type_('te')"),
        "omamacro,7,1"
    );
    // An arrow, Enter and Escape all break the word.
    for code in [113, 36, 9] {
        assert_eq!(
            after(&lua, &format!("type_('/rda') tap({code}) type_('te')")),
            ""
        );
    }
    // Deleting more than it remembers: the start of the word is unknown.
    assert_eq!(after(&lua, "focus('app') tap(22) type_('/rdate')"), "");
}

#[test]
fn looks_away_from_password_apps_and_moved_focus() {
    let lua = desktop(&[("/rdate", true)]);
    assert_eq!(after(&lua, "type_('/rda') focus('other') type_('te')"), "");
    assert_eq!(
        after(&lua, "focus('org.keepassxc.KeePassXC') type_('/rdate')"),
        ""
    );
    let state: String = lua.load("return OMAMACRO.renew()").eval().unwrap();
    assert_eq!(state, "private");
    assert_eq!(after(&lua, "focus(nil) type_('/rdate')"), "omamacro,7,1");
}

#[test]
fn ignores_keys_while_omamacro_types() {
    let lua = desktop(&[("/rdate", true)]);
    lua.load("type_('/rdate') type_(' /rdate') n = #fired")
        .exec()
        .unwrap();
    assert_eq!(lua.globals().get::<i64>("n").unwrap(), 1);
}

#[test]
fn takes_itself_away_when_omamacro_is_gone() {
    let lua = desktop(&[("/rdate", true)]);
    assert_eq!(
        after(
            &lua,
            "now = now + 9 OMAMACRO.renew() now = now + 9 type_('/rdate')"
        ),
        "omamacro,7,1"
    );
    assert_eq!(after(&lua, "now = now + 11 type_('/rdate')"), "");
    let gone: bool = lua
        .load("return OMAMACRO == nil and removed == 2 and next(handlers) == nil")
        .eval()
        .unwrap();
    assert!(gone);
}

#[test]
fn a_new_watcher_replaces_the_old_one() {
    let lua = desktop(&[("/rdate", true)]);
    lua.load(watcher::source(8, &macros(&[("/ab7", true)]), &[]))
        .exec()
        .unwrap();
    assert_eq!(after(&lua, "type_('/rdate /ab7')"), "omamacro,8,1");
}

#[test]
fn a_trigger_cannot_become_code() {
    let nasty = "\"]]..os.exit()--\\";
    let lua = desktop(&[(nasty, false)]);
    let ok: bool = lua.load("return OMAMACRO ~= nil").eval().unwrap();
    assert!(ok);
}

#[test]
fn remembers_no_more_than_it_needs() {
    let lua = desktop(&[("/ab7", true)]);
    let most: i64 = lua
        .load(
            r#"
            type_(("rdate "):rep(50))
            for i = 1, 20 do
              local name, value = debug.getupvalue(handlers["input.keyboard.key"], i)
              if name == "typed" then return #value end
            end"#,
        )
        .eval()
        .unwrap();
    assert_eq!(most, 5);
}
