-- omamacro's watcher. omamacro hands this to Hyprland, where it runs.
--
-- It sees every key while it is attached, remembers at most the length of
-- the longest trigger plus one character, and tells omamacro one thing: the
-- number of the macro whose trigger was just typed. No key ever leaves here.
--
-- @NAME@ is filled in by watcher.rs.
if OMAMACRO then OMAMACRO.stop() end

local generation = @GENERATION@
local triggers = @TRIGGERS@ -- { text, word } for each macro
local private = @PRIVATE@ -- window classes to look away from, lower case
local keys = @KEYS@ -- keycode = { plain, shifted }
local keep = @KEEP@ -- the most characters ever remembered
local repeat_delay = math.max(100, (tonumber((hl.get_config("input.repeat_delay"))) or 600) - 20)
local LEASE = 10 -- seconds this stays attached without hearing from omamacro

local SHIFT = { [50] = true, [62] = true }
local COMMAND = { [37] = true, [105] = true, [64] = true, [108] = true, [133] = true, [134] = true }
local CAPS, BACKSPACE = 66, 22

local typed = {} -- the last few characters
local anchored = true -- whether `typed` starts at a known break in typing
local held = {} -- the keys that are down
local recent, slot = {}, 0 -- the last few key events, to know an echo by
local pending -- the macro waiting for every key to be let go
local matches = 0 -- counts matches, so a late timer knows its own
local typing = false -- while omamacro types a replacement
local looking = true -- false while a password app has focus
local lease = os.time() + LEASE
local subscriptions = {}

local function forget()
  typed, anchored, pending = {}, true, nil
end

local function any(set)
  for code in pairs(held) do
    if not set or set[code] then return true end
  end
  return false
end

local function caps_lock()
  for _, device in ipairs(hl.get_devices()) do
    if device.type == "keyboard" and device.caps_lock then return true end
  end
  return false
end

-- The longest trigger that what was typed now ends with.
local function match()
  local best, longest = nil, 0
  for i, trigger in ipairs(triggers) do
    local text, n = trigger[1], #trigger[1]
    if n > longest and n <= #typed and table.concat(typed, "", #typed - n + 1) == text then
      local before = typed[#typed - n]
      local boundary = anchored
      -- Not after a letter, nor inside a path such as ./rdate.
      if before then boundary = before:match("[%s%(%[{\"'`=,;:>]") ~= nil end
      if boundary or not trigger[2] then best, longest = i, n end
    end
  end
  -- Caps Lock swaps the case of letters, so this is not what was typed.
  if best and triggers[best][1]:match("%a") and caps_lock() then return nil end
  return best
end

local function stop()
  for _, subscription in ipairs(subscriptions) do subscription:remove() end
  subscriptions = {}
  forget()
  held = {}
  if OMAMACRO and OMAMACRO.generation == generation then OMAMACRO = nil end
end

-- An input method such as fcitx5, which Omarchy runs, takes each key and
-- presses it again on a keyboard of its own, so it is reported twice, with
-- the same time.
local function echo(code, time, state)
  for _, event in ipairs(recent) do
    if event[1] == code and event[2] == time and event[3] == state then return true end
  end
  slot = slot % 8 + 1
  recent[slot] = { code, time, state }
  return false
end

local function on_key(code, time, state)
  if os.time() > lease then return stop() end
  -- wtype gives no times. Its key codes are not those of a keyboard, and an
  -- input method can report them late, after the typing is done.
  if time == 0 then return end
  if looking and echo(code, time, state) then return end
  if state == 0 then
    held[code] = nil
    -- Wait for every key to be let go, so none of them mixes with the text.
    if pending and not any() then
      local index = pending
      forget()
      typing = true
      hl.dispatch(hl.dsp.event("omamacro," .. generation .. "," .. index))
    end
    return
  end
  if typing or not looking then return end
  held[code] = true
  if SHIFT[code] or code == CAPS then return end
  if COMMAND[code] or any(COMMAND) then return forget() end
  -- Typing went on, or the key repeated, before the keys were let go.
  if pending then forget() end
  if code == BACKSPACE then
    -- Deleting text from before `typed` began: its start is unknown now.
    if not table.remove(typed) then anchored = false end
    return
  end
  local key = keys[code]
  -- Enter, Tab, arrows, Escape and every other key break the word.
  if not key then return forget() end
  typed[#typed + 1] = any(SHIFT) and key[2] or key[1]
  if #typed > keep then
    table.remove(typed, 1)
    anchored = false
  end
  pending = match()
  if pending then
    matches = matches + 1
    local this = matches
    -- Held this long, the key starts to repeat in the app, which adds
    -- characters that are not seen here. Leave the text alone.
    hl.timer(function()
      if pending and matches == this then forget() end
    end, { timeout = repeat_delay, type = "oneshot" })
  end
end

local function on_focus(window)
  forget()
  recent, slot = {}, 0
  looking = true
  local class = window and window.class and window.class:lower() or ""
  for _, name in ipairs(private) do
    if class:find(name, 1, true) then looking = false end
  end
end

OMAMACRO = {
  generation = generation,
  stop = stop,
  -- omamacro is still there. Answers whether a password app has focus.
  renew = function()
    lease = os.time() + LEASE
    return looking and "looking" or "private"
  end,
  -- omamacro has finished typing. `ends_open` says whether what it typed
  -- leaves room for a new word.
  typed = function(ends_open)
    typing = false
    forget()
    anchored = ends_open
  end,
}

on_focus(hl.get_active_window())
subscriptions = {
  hl.on("input.keyboard.key", on_key),
  hl.on("window.active", on_focus),
}
