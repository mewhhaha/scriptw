const fs = require("node:fs");
const assert = require("node:assert/strict");
const mod = new WebAssembly.Module(fs.readFileSync(process.argv[2]));
const e = new WebAssembly.Instance(mod, {
  scriptw: { clock: () => 0n, stdout: x => x >> 32n, stderr: x => x >> 32n }
}).exports;
function invoke(name, argument = "") {
  const bytes = Buffer.from(name + argument);
  const ptr = e.scriptw_reserve(bytes.length);
  new Uint8Array(e.memory.buffer, ptr, bytes.length).set(bytes);
  const status = e.scriptw_call(name.length);
  const out = e.scriptw_result();
  const result = Buffer.from(e.memory.buffer, Number(out & 0xffffffffn), Number(out >> 32n)).toString();
  assert.equal(status, 0, result);
  return result;
}
function save() {
  const size = Number(e.scriptw_save());
  assert.ok(size);
  return Buffer.from(new Uint8Array(e.memory.buffer, 0, size));
}
function restore(snapshot, active) {
  const selections = e.probe_selections?.value;
  new Uint8Array(e.memory.buffer).set(snapshot);
  e.scriptw_restore();
  assert.equal(Boolean(e.active.value), active);
  if (selections !== undefined) assert.equal(e.probe_selections.value, selections + 1);
}
const suffix = process.argv[4] || "";
function move() {
  const active = e.probe_active_entries?.value;
  const records = e.probe_active_records?.value;
  assert.equal(invoke("move" + suffix), suffix === "Array" ? "café" : "moved");
  if (suffix === "Array" && active !== undefined) assert.ok(e.probe_active_entries.value > active);
  if (suffix === "Record") assert.ok(e.probe_active_records.value > records);
}
e._initialize();
e.scriptw_collect();
const idle = save();
assert.equal(invoke("seed" + suffix, "123"), "3");
move();
assert.ok(e.active.value);
const snapshot = save();
const before = e.probe_shaded.value;
const result = invoke("read");
if (process.argv[3] === "disabled" || process.argv[3] === "short") {
  if (process.argv[3] === "disabled") assert.equal(before, 0);
  assert.equal(result, "undefined/undefined");
  console.log("The negative control lost the child");
} else {
  assert.ok(before > 0);
  assert.equal(result, "kept:123/124");
  // Switch in both directions. The idle heap must be usable immediately,
  // even when a suspended trace was active just before the restore.
  restore(snapshot, true);
  restore(idle, false);
  assert.equal(invoke("seed" + suffix, "456"), "3");
  move();
  assert.equal(invoke("read"), "kept:456/457");
  restore(snapshot, true);
  e.scriptw_collect();
  assert.equal(e.active.value, 0);
  assert.equal(invoke("read"), "kept:123/124");
  console.log("The child survived normal resumption and forced collection after restore");
}
