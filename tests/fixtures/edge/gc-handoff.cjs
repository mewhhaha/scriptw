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
const suffix = process.argv[4] || "";
e._initialize();
e.scriptw_collect();
assert.equal(invoke("seed" + suffix, "123"), "3");
assert.equal(invoke("move" + suffix), "moved");
const size = Number(e.scriptw_save());
assert.ok(e.active.value);
const snapshot = Buffer.from(new Uint8Array(e.memory.buffer, 0, size));
const before = e.probe_shaded.value;
const result = invoke("read");
if (process.argv[3] === "disabled") {
  assert.equal(before, 0);
  assert.equal(result, "undefined/undefined");
  console.log("The negative control lost the child");
} else {
  assert.ok(before > 0);
  assert.equal(result, "kept:123/124");
  new Uint8Array(e.memory.buffer).set(snapshot);
  e.scriptw_restore();
  assert.ok(e.active.value);
  e.scriptw_collect();
  assert.equal(e.active.value, 0);
  assert.equal(invoke("read"), "kept:123/124");
  console.log("The child survived normal resumption and forced collection after restore");
}
