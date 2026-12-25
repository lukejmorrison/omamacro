# omamacro

Type a short trigger, get the text you saved for it. The starter macro is
`/rdate`: type it anywhere and omamacro erases those six characters and types
the date and time as `2026-12-24 0448 PM - `, ready for a comment.

It is a small Rust program for Omarchy (Hyprland, Wayland), with an Omarchy
bar plugin for adding macros and switching it off.

## Try it

```bash
./install.sh
```

```bash
omamacro run
```

`install.sh` builds the program and copies it to `~/.local/bin/omamacro`, with
a service file beside it. It starts nothing. `omamacro run` stays in the
terminal until you press Ctrl+C. Type `/rdate` in any window to see it work.

To add the bar icon and panel:

```bash
./install.sh --plugin
```

To have it start with the desktop, once you are happy with it:

```bash
systemctl --user enable --now omamacro.service
```

## What it can see

Read this before leaving it on.

- **While it is on, omamacro receives every key you press**, in every window,
  passwords included. Wayland gives a program no way to see only "typed text",
  so it reads the keyboards directly, as espanso and similar tools do.
- It keeps only the last few characters: the length of your longest trigger
  plus one (seven with only `/rdate`). They live in memory, and are forgotten
  on Enter, Tab, Escape, an arrow key, any shortcut with Ctrl, Alt or Super,
  and whenever another window takes focus. It also knows which keys are held
  down at that moment.
- It never writes a key to disk or to a log, and it has no network code. The
  service file also limits it to local sockets.
- **Paused means closed.** `omamacro pause` closes the keyboards, so nothing
  is read at all until `omamacro resume`.
- It closes the keyboards by itself while a window of Bitwarden, KeePassXC,
  1Password or a pinentry prompt has focus (`pause_in` in the macros file).
  It cannot tell a password box inside a browser, a terminal `sudo` prompt,
  the lock screen or the Omarchy approval pop-up from any other typing, so
  it stays on for those.
- It never listens to a YubiKey (which types its codes like a keyboard) or to
  ydotool's virtual keyboard.
- A trigger fires wherever you type it, password boxes included. Do not pick
  a trigger that appears inside one of your passwords.
- The macros file is plain text. Do not store passwords in it.

omamacro needs your user to be able to read `/dev/input` and write
`/dev/uinput`, which usually means being in the `input` group. Know what that
means: any program running as you can then read the keyboards too, not only
omamacro. If you are already in the group, omamacro changes nothing and needs
no sudo.

## Commands

```
omamacro run [--paused] [--verbose]   Start watching the keyboard
omamacro pause | resume | toggle      Stop or start listening
omamacro status [--json]              Running, paused, and on which keyboards
omamacro list [--json]                Show the macros
omamacro add TRIGGER TEXT [--anywhere]
omamacro enable | disable TRIGGER     Turn one macro on or off, keeping it
omamacro remove TRIGGER
omamacro preview TRIGGER              Print what a macro would type right now
omamacro devices                      Which keyboards it listens to or skips
omamacro selftest                     Check it end to end on private test keyboards
omamacro path                         Where the macros file is
```

A pause key for `~/.config/hypr/bindings.conf`, if that combination is free:

```
bindd = SUPER CTRL, M, Pause or resume omamacro, exec, omamacro toggle
```

## Macros

They live in `~/.config/omamacro/macros.toml`. Edit the file, use the plugin,
or use `omamacro add`. A running omamacro picks up changes in a couple of
seconds.

```toml
[[macro]]
trigger = "/rdate"
replace = "{date:%Y-%m-%d %I%M %p} - "
word = true
enabled = true
```

- `{date}` is `YYYY-MM-DD`, `{time}` is `HHMMSS`, and `{date:FORMAT}` takes
  any strftime format. `%I%M %p` is the 12-hour time with AM or PM.
- `word = true` fires only at the start of a word, so `and/rdate` is left
  alone. `--anywhere` (or `word = false`) fires inside words too.
- `enabled = false` keeps a macro in the list but turns it off.
- A replacement can have line breaks and tabs.

## The plugin

`plugin/` is an Omarchy shell plugin, `wizwam.omamacro`. The gear on the bar
shows whether omamacro is listening: orange when it is, grey when not. Right
click switches it. The panel lists the macros, each with its own on/off
switch, and adds, changes and removes them.
The switch at the top is for omamacro as a whole; it starts
`omamacro.service` if that is not running. With the keyboard: arrows move,
Space turns a macro on or off, Enter changes it, Delete removes it, A adds one.

Taking the plugin off the bar, or turning it off in a plugin manager, hides
the icon only. omamacro itself keeps running until you switch it off, or for
good with `systemctl --user disable --now omamacro.service`. The plugin only
runs the `omamacro` command; it reads no keys itself.

## Limits

- US keyboard layout only, for both triggers and replacements. Other
  characters are refused with a message rather than typed wrong.
- A trigger that begins with `/` will briefly open the slash menu in apps
  that have one (chat apps, some editors) before it is erased.
- Replacements are typed as key presses, about 250 characters a second.
  `key_delay_ms` in the macros file changes the pace if an app drops letters.
- If the text needs a key you are still holding, such as the last `7` of a
  trigger ending in 7, omamacro waits until you let go of it. Typing on before
  then, or holding it down until it repeats, leaves the trigger as you typed it.
- With Caps Lock on, a lowercase trigger does not match.

## Testing

```bash
cargo test
```

```bash
omamacro selftest
```

```bash
node plugin/tests/model_check.js
```

`selftest` creates throwaway virtual keyboards that only it can hear, starts a
second omamacro that listens to nothing else, and checks typing, pause, resume
and reloading. Nothing it types reaches the desktop, so it is safe to run
while you work.

## Licence

MIT. See [LICENSE](LICENSE).
