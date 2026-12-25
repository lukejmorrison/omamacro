# omamacro

Type a short trigger, get the text you saved for it. The starter macro is
`/rdate`: type it anywhere and omamacro erases those six characters and types
the date and time as `2026-12-24 0448 PM - `, ready for a comment.

It is a small Rust program for Omarchy (Hyprland, Wayland), with an Omarchy
bar plugin for adding macros and switching it off.

![The Omamacro panel, listing macros with a switch for each](preview.png)

## How this differs from Compose

Omarchy already types saved text through Compose: Shift + CapsLock, then a
short code from `~/.XCompose`. If fixed text behind a special key is all you
need, use that; it does not have to watch for triggers. omamacro is for text
that changes, such as today's date, for triggers you type as ordinary words,
and for managing macros from the bar.

## Install

You need Omarchy with its shell plugins and Hyprland's Lua config (tested on
Hyprland 0.57), `wtype`, which Omarchy installs, and Rust 1.88 or later
(`cargo`) to build it. It needs no special permission or group.

```bash
git clone https://github.com/lukejmorrison/omamacro.git
```

```bash
cd omamacro && ./install.sh --plugin
```

That builds the program, copies it to `~/.local/bin/omamacro`, adds a service
file in `~/.config/systemd/user`, links the plugin and puts its gear on the bar. It does not
start listening. Leave out `--plugin` for the command alone.

If you added the plugin with `omarchy plugin add`, run `./install.sh` once in
`~/.config/omarchy/plugins/wizwam.omamacro` to build the program it needs, and
again after each `omarchy plugin update`.

Start it from the switch in the panel, or try it in a terminal, where it runs
until Ctrl+C:

```bash
omamacro run
```

To have it start with the desktop, once you are happy with it:

```bash
systemctl --user enable --now omamacro.service
```

## Remove

```bash
systemctl --user disable --now omamacro.service
```

```bash
omarchy plugin remove wizwam.omamacro
```

```bash
rm ~/.local/bin/omamacro ~/.config/systemd/user/omamacro.service
```

Your macros stay in `~/.config/omamacro`, and the build files in
`~/.cache/omamacro`. Delete those folders too if you want nothing left.

## What it can see

Read this before leaving it on.

- **While it is on, omamacro sees every key you press**, in every window,
  passwords included. It has to, to spot a trigger.
- The part that sees them is a small script,
  [`src/watcher.lua`](src/watcher.lua), that runs inside Hyprland, which
  handles every key anyway. **No key leaves it.** When you finish typing a
  trigger it sends out one number: which macro to type.
- It remembers only the last few characters: the length of your longest
  trigger plus one (seven with only `/rdate`). They live in memory, and are
  forgotten on Enter, Tab, Escape, an arrow key, any shortcut with Ctrl, Alt
  or Super, and whenever another window takes focus. It also knows which keys
  are held down at that moment, and the last eight presses and releases with
  their times, because Omarchy's input method (fcitx5) makes Hyprland report
  each key twice.
- No key is written to disk, to a log or to the network. The service file also
  limits omamacro to local sockets.
- **Paused means gone.** `omamacro pause` takes the script out of Hyprland
  until `omamacro resume`, also after a restart. If omamacro itself stops
  unexpectedly, the script removes itself at the first key pressed after 10
  seconds.
- It looks away by itself while a window of Bitwarden, KeePassXC, 1Password
  or a pinentry prompt has focus (`pause_in` in the macros file), and while
  the screen is locked. It asks Hyprland about the lock whenever focus changes
  and every two seconds, so it can be up to two seconds late.
- **It cannot spot every password box.** One inside a browser, a password
  prompt in a terminal or an Omarchy approval pop-up looks like any other
  typing, so it stays on for those.
- It cannot tell keyboards apart. A YubiKey that types its codes like a
  keyboard is seen like one. So is a program that types for you, unless it uses
  `wtype`, whose keys are ignored.
- A trigger fires wherever you type it, password boxes included. Do not pick
  a trigger that appears inside one of your passwords.
- The macros file is plain text. Do not store passwords in it.

### Could someone abuse it?

- omamacro has no way to hand out what you type. Its control socket takes
  only pause, resume, toggle, reload and status, and only from your own user.
- It does not open up your keyboard to anything else. Be aware, though, that
  Hyprland gives its key events to any program running as you that asks, with
  or without omamacro.
- Whoever can change your macros file decides what gets typed. A replacement
  with a line break presses Enter, so in a terminal it could run a command.
  omamacro refuses a macros file that belongs to, or can be changed by,
  another user, but a program already running as you could still edit it.
- Read the source, and build it yourself, as `install.sh` does.

## Hardening

What omamacro does to keep the above true, and where to check it.

**Keys stay where they are**

- It opens no input device and needs no group, root access or helper program.
  Keys come from Hyprland's own `input.keyboard.key` event.
- The matching happens inside Hyprland, in
  [`src/watcher.lua`](src/watcher.lua). The omamacro program never receives a
  key, only the number of the macro to type.
- The script holds the longest trigger plus one character and the last eight
  presses and releases, and nothing while a password app has focus. A test looks inside it to check the limit.
- It has a 10 second lease that omamacro renews. If omamacro dies, the next
  key press after that removes the script.
- Triggers and window names are written into the script with every byte
  escaped, so none of them can run as code.

**It stops when in doubt**

- If Hyprland does not say whether the screen is locked, omamacro stops
  listening. It asks again right before typing.
- Typing stops part way on a pause, a locked screen, or another window taking
  focus, and after two minutes at the most.
- A pause is remembered across restarts, and a file lock allows only one
  omamacro at a time, so a pause always reaches the one that is running.

**Files and sockets**

- The control socket, the state file and their folder are open to your user
  only. omamacro refuses to start if the folder is not.
- It refuses a macros file that another user owns or can change, one over
  4 MB, and one with settings it does not know. An error gives the line
  number, never the text on it.
- Limits: 500 macros, 32 characters in a trigger, 2000 in the text, counted
  again after dates are filled in.
- The text goes to `wtype` through a pipe, so it does not show in the list of
  running programs.
- Your other programs cannot read omamacro's memory, and it is left out of
  crash dumps.

**The service and the panel**

- [`contrib/omamacro.service`](contrib/omamacro.service) allows local sockets
  only, no new privileges and no writable executable memory, and gives up
  after five failed starts in a minute.
- The panel runs inside the Omarchy shell, so it treats everything it reads as
  untrusted: shown as plain text and cut to size. Reading the macro list and
  the status stops after 5 seconds or 8 MB. What you type is passed on as
  separate arguments, never as shell code.
- `install.sh` builds from this repository with the exact versions in
  `Cargo.lock`. It does not change your groups or Hyprland's config, and does
  not start omamacro or turn it on at login.

**What this does not cover:** a program already running as you. It could edit
your macros, or ask Hyprland for key events itself.

## Commands

```
omamacro run [--paused] [--verbose]   Start watching the keyboard
omamacro pause | resume | toggle      Stop or start listening
omamacro status [--json]              Is it running or paused
omamacro list [--json]                Show the macros
omamacro add TRIGGER TEXT [--anywhere]
omamacro enable | disable TRIGGER     Turn one macro on or off, keeping it
omamacro remove TRIGGER
omamacro preview TRIGGER              Print what a macro would type right now
omamacro path                         Where the macros file is
```

A pause key for `~/.config/hypr/bindings.lua`, if that combination is free:

```lua
o.bind("SUPER + CTRL + M", "Pause or resume omamacro", "omamacro toggle")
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
- `word = true` fires only at the start of a word, so `and/rdate` and the path
  `./rdate` are left alone. `--anywhere` (or `word = false`) fires inside words too.
- `enabled = false` keeps a macro in the list but turns it off.
- A replacement can have line breaks, tabs, accents and emoji, up to 2000
  characters.
- omamacro keeps this file tidy itself, so comments you add to it are lost the
  next time you change a macro from the panel or the command.

## The plugin

The Omarchy shell plugin is `wizwam.omamacro`. The gear on the bar
shows whether omamacro is listening: orange when it is, grey when not. Right
click switches it. The panel lists the macros, each with its own on/off
switch, and adds, changes and removes them.
The switch at the top is for omamacro as a whole; it starts
`omamacro.service` if that is not running. With the keyboard: arrows move,
Space turns a macro on or off, Enter changes it, Delete removes it, A adds one.

Taking the plugin off the bar, or turning it off in a plugin manager, hides
the icon only. omamacro itself keeps running until you switch it off, or for
good with `systemctl --user disable --now omamacro.service`. The plugin only
runs the `omamacro` command, and `systemctl` to start its service; it sees no
keys itself.

## Limits

- Triggers are read as typed on a US keyboard layout. On another layout they
  will not match what you type.
- A trigger that begins with `/` will briefly open the slash menu in apps
  that have one (chat apps, some editors) before it is erased.
- A mouse click does not make it forget. If you type half a trigger, click
  elsewhere in the same window and type the rest, it fires there.
- omamacro waits until you let go of every key before it types. Typing on
  before then, or holding the last key until it repeats, leaves the trigger as
  you typed it.
- Replacements are typed as key presses, about 150 characters a second.
  `key_delay_ms` in the macros file changes the pace if an app drops letters.
  If another window takes focus part way, omamacro stops typing.
- With Caps Lock on, a trigger that has letters does not fire.

## Testing

```bash
cargo test
```

```bash
node plugin/tests/model_check.js
```

`cargo test` runs the real `watcher.lua` against a stand-in for Hyprland, so
nothing is typed on your desktop.

## Licence

MIT. See [LICENSE](LICENSE).
