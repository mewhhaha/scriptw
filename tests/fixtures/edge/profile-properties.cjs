// Count only the last Flight and HTML pair. Validate all renders in Python.
const fs = require("node:fs");
const assert = require("node:assert/strict");
const routes = JSON.parse(process.argv[3]);
let hits, site;
function record(x) {
  if (!hits) return 0n;
  if (site === undefined) {
    site = Number(x);
  } else {
    let key = "<non-string>";
    if (BigInt.asUintN(64, x) >> 48n === 65529n) {
      const ptr = Number(x & 0xffffffffn);
      const n = new DataView(e.memory.buffer).getUint32(ptr, true);
      key = n <= 64 ? Buffer.from(e.memory.buffer, ptr + 8, n).toString() : "<long>";
    }
    const keys = (hits[site] ??= Object.create(null));
    keys[key] = (keys[key] || 0) + 1;
    site = undefined;
  }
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
    if (i === 3) hits = {};
    assert.equal(e.scriptw_call(6), 0);
    assert.equal(site, undefined);
    const entries = Object.entries(hits ?? {}).flatMap(([id, keys]) =>
      Object.entries(keys).map(([key, count]) => [Number(id), key, count]));
    hits = undefined;
    const out = e.scriptw_result();
    const text = Buffer.from(e.memory.buffer, Number(out & 0xffffffffn), Number(out >> 32n)).toString();
    rows.push([text, entries]);
  }
}
console.log(JSON.stringify(rows));
