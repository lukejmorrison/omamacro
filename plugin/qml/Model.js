.pragma library

// Pure helpers for the Omamacro panel. Everything that comes from the
// omamacro command or its state file is treated as untrusted text: it is
// parsed here, bounded, and only ever shown as plain text.

var MAX_MACROS = 500
var MAX_TEXT = 2000

function clip(value, limit) {
  var text = typeof value === "string" ? value : ""
  return text.length > limit ? text.substring(0, limit) : text
}

function statePath(runtimeDir) {
  var dir = String(runtimeDir || "")
  return dir === "" ? "" : dir + "/omamacro/state.json"
}

// The state omamacro reports, or "off" for anything that does not parse.
function parseStatus(text) {
  var off = { running: false, paused: false, privateApp: false, locked: false, listening: false, macros: 0, notes: [] }
  var raw = null
  try { raw = JSON.parse(String(text || "")) } catch (e) { return off }
  if (!raw || typeof raw !== "object" || raw.running !== true) return off
  var notes = []
  if (Array.isArray(raw.notes)) {
    for (var i = 0; i < raw.notes.length && notes.length < 5; i++) {
      if (typeof raw.notes[i] === "string") notes.push(clip(raw.notes[i], 300))
    }
  }
  return {
    running: true,
    paused: raw.paused === true,
    privateApp: raw.paused_for_app === true,
    locked: raw.paused_for_lock === true,
    listening: raw.listening === true,
    macros: typeof raw.macros === "number" && isFinite(raw.macros) ? Math.max(0, Math.floor(raw.macros)) : 0,
    notes: notes
  }
}

// The macros from `omamacro list --json`, or an empty list.
function parseMacros(text) {
  var raw = null
  try { raw = JSON.parse(String(text || "")) } catch (e) { return [] }
  if (!raw || !Array.isArray(raw.macros)) return []
  var out = []
  for (var i = 0; i < raw.macros.length && out.length < MAX_MACROS; i++) {
    var m = raw.macros[i]
    if (!m || typeof m.trigger !== "string" || m.trigger === "") continue
    out.push({
      trigger: clip(m.trigger, 64),
      replace: clip(m.replace, MAX_TEXT),
      word: m.word !== false,
      enabled: m.enabled !== false,
      preview: oneLine(clip(m.preview, MAX_TEXT)),
      error: clip(m.error, 300)
    })
  }
  return out
}

// A replacement on one line for a list row, with line breaks shown as a mark.
function oneLine(text) {
  return String(text || "").replace(/\r?\n/g, " \u23CE ").replace(/\t/g, " ")
}

// "state" is one of listening, trouble, paused, private, locked, off.
function stateName(status) {
  if (!status || !status.running) return "off"
  if (status.paused) return "paused"
  if (status.privateApp) return "private"
  if (status.locked) return "locked"
  return status.listening ? "listening" : "trouble"
}

// The arguments for `omamacro add`. "--" keeps a trigger or text that
// starts with a dash from being read as an option. A new macro starts on
// unless `enabled` is false; one that exists stays as it was.
function addArgs(trigger, replace, word, enabled) {
  var args = ["add"]
  if (!word) args.push("--anywhere")
  if (enabled === false) args.push("--off")
  args.push("--", String(trigger), String(replace))
  return args
}

function enableArgs(trigger, on) {
  return [on ? "enable" : "disable", "--", String(trigger)]
}

function hasTrigger(macros, trigger) {
  for (var i = 0; i < macros.length; i++) if (macros[i].trigger === trigger) return true
  return false
}

function countEnabled(macros) {
  var n = 0
  for (var i = 0; i < macros.length; i++) if (macros[i].enabled) n++
  return n
}

function removeArgs(trigger) {
  return ["remove", "--", String(trigger)]
}

// omamacro prints errors as "omamacro: message".
function errorMessage(stderr) {
  var line = String(stderr || "").trim().split("\n")[0] || ""
  return clip(line.replace(/^omamacro:\s*/, ""), 300)
}

if (typeof module !== "undefined") {
  module.exports = {
    statePath: statePath, parseStatus: parseStatus, parseMacros: parseMacros, oneLine: oneLine,
    stateName: stateName, addArgs: addArgs, enableArgs: enableArgs, countEnabled: countEnabled, hasTrigger: hasTrigger, removeArgs: removeArgs, errorMessage: errorMessage
  }
}
