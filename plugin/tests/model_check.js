// Run with: node plugin/tests/model_check.js
const fs = require("fs")
const path = require("path")
const assert = require("assert")

// Model.js is a QML library: load it without its ".pragma" line.
const source = fs.readFileSync(path.join(__dirname, "..", "qml", "Model.js"), "utf8").replace(/^\.pragma library$/m, "")
const m = { exports: {} }
new Function("module", source)(m)
const Model = m.exports

assert.strictEqual(Model.statePath("/run/user/1000"), "/run/user/1000/omamacro/state.json")
assert.strictEqual(Model.statePath(""), "")

// Status: anything odd reads as off.
for (const bad of ["", "not json", "[]", "null", '{"running":"yes"}', '{"running":false}']) {
  assert.strictEqual(Model.stateName(Model.parseStatus(bad)), "off", bad)
}
const on = '{"running":true,"paused":false,"paused_for_app":false,"listening":true,"macros":3,"notes":["x"]}'
assert.deepStrictEqual(Model.parseStatus(on), { running: true, paused: false, privateApp: false, locked: false, listening: true, macros: 3, notes: ["x"] })
assert.strictEqual(Model.stateName(Model.parseStatus(on)), "listening")
assert.strictEqual(Model.stateName(Model.parseStatus('{"running":true,"paused":true}')), "paused")
assert.strictEqual(Model.stateName(Model.parseStatus('{"running":true,"paused_for_app":true}')), "private")
assert.strictEqual(Model.stateName(Model.parseStatus('{"running":true}')), "trouble")
assert.strictEqual(Model.stateName(Model.parseStatus('{"running":true,"paused_for_lock":true}')), "locked")
assert.strictEqual(Model.hasTrigger([{ trigger: "/a" }], "/a"), true)
assert.strictEqual(Model.hasTrigger([{ trigger: "/a" }], "/b"), false)
assert.strictEqual(Model.parseStatus('{"running":true,"macros":"<b>9</b>","notes":[1,{},"ok"]}').macros, 0)
assert.deepStrictEqual(Model.parseStatus('{"running":true,"notes":[1,{},"ok"]}').notes, ["ok"])

// Macros: bad entries are dropped, long text is cut, markup stays plain text.
assert.deepStrictEqual(Model.parseMacros("nope"), [])
assert.deepStrictEqual(Model.parseMacros('{"macros":"x"}'), [])
const list = Model.parseMacros(JSON.stringify({
  macros: [
    { trigger: "rdate", replace: "{date} - ", word: true, preview: "2026-12-24 - ", error: null },
    { trigger: "", replace: "dropped" },
    { replace: "dropped too" },
    { trigger: ";img", replace: '<img src="https://example.invalid/x">', word: false, enabled: false, preview: "a\nb" },
    { trigger: "long", replace: "y".repeat(5000) }
  ]
}))
assert.strictEqual(list.length, 3)
assert.deepStrictEqual(list[0], { trigger: "rdate", replace: "{date} - ", word: true, enabled: true, preview: "2026-12-24 - ", error: "" })
assert.strictEqual(list[1].replace, '<img src="https://example.invalid/x">')
assert.strictEqual(list[1].word, false)
assert.strictEqual(list[1].enabled, false)
assert.strictEqual(Model.countEnabled(list), 2)
assert.strictEqual(list[1].preview, "a \u23CE b")
assert.strictEqual(list[2].replace.length, 2000)
assert.strictEqual(Model.parseMacros(JSON.stringify({ macros: Array(900).fill({ trigger: "ab", replace: "x" }) })).length, 500)

// Arguments: a leading dash can never become an option.
assert.deepStrictEqual(Model.addArgs("rdate", "{date} - ", true), ["add", "--", "rdate", "{date} - "])
assert.deepStrictEqual(Model.addArgs("--json", "--paused", false), ["add", "--anywhere", "--", "--json", "--paused"])
assert.deepStrictEqual(Model.addArgs("ab", "x", true, false), ["add", "--off", "--", "ab", "x"])
assert.deepStrictEqual(Model.enableArgs("/rdate", false), ["disable", "--", "/rdate"])
assert.deepStrictEqual(Model.enableArgs("--json", true), ["enable", "--", "--json"])
assert.deepStrictEqual(Model.removeArgs("--help"), ["remove", "--", "--help"])

assert.strictEqual(Model.errorMessage("omamacro: a trigger needs at least 2 characters\n"), "a trigger needs at least 2 characters")
assert.strictEqual(Model.errorMessage(""), "")

console.log("model_check: ok")
