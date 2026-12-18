// Stack capture is deliberately separate from every timing run.
const fs = require("node:fs");
const assert = require("node:assert/strict");
const names = JSON.parse(fs.readFileSync(process.argv[3]));
const routes = JSON.parse(process.argv[4]);
Error.stackTraceLimit = 20;
let hits, producer, dispatch, frame;
function record(size) {
  if (!hits) return 0n;
  if (size === -4294967296n) {
    frame = true;
    return 0n;
  }
  if (size < 0n) {
    const key = size === -1n ? "jobs" : "js." + (-2n - size);
    dispatch[key] = (dispatch[key] ?? 0) + 1;
    return 0n;
  }
  if (size >> 32n) {
    assert.equal(producer, undefined);
    producer = Number(size >> 32n);
    return 0n;
  }
  // Skip the allocator and retain the nearest compiled JS caller.
  const frames = Array.from(new Error().stack.matchAll(/wasm-function\[(\d+)\]/g),
    m => names[m[1]] ?? m[1]).slice(1);
  if (producer !== undefined) {
    assert.equal(frames[0], "new_record");
    frames[1] += "." + producer;
    producer = undefined;
  }
  const caller = frames.findIndex(name => /^(js|js_fast)\./.test(name));
  const key = (frame ? "frame " : "") + frames.slice(0, caller < 0 ? 5 : caller + 1).join(" ");
  frame = false;
  const counts = (hits[key] ??= [0, 0]);
  counts[0]++;
  counts[1] += Number(size);
  return 0n;
}
const moduleBytes = fs.readFileSync(process.argv[2]);
const e = new WebAssembly.Instance(new WebAssembly.Module(moduleBytes), {
  scriptw: { clock: () => BigInt(Date.now()) * 1000000n, stdout: x => x >> 32n, stderr: record }
}).exports;
e._initialize();
const rows = [];
for (let i = 0; i < 4; ++i) {
  for (const route of routes) {
    const input = Buffer.from("render" + route);
    const ptr = e.scriptw_reserve(input.length);
    new Uint8Array(e.memory.buffer, ptr, input.length).set(input);
    if (i === 3) hits = Object.create(null);
    dispatch = Object.create(null);
    assert.equal(e.scriptw_call(6), 0);
    assert.equal(producer, undefined);
    const counts = hits;
    hits = undefined;
    const out = e.scriptw_result();
    const text = Buffer.from(e.memory.buffer, Number(out & 0xffffffffn), Number(out >> 32n)).toString();
    rows.push([text, counts, dispatch]);
  }
}
console.log(JSON.stringify(rows));
