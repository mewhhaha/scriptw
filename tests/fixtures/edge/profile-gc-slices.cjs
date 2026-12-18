// The profiler sends one timestamp marker per phase through the embedded
// fixture's unused stderr import. Keep the response checks outside GC.
const fs = require("node:fs");
const assert = require("node:assert/strict");
const routes = JSON.parse(process.argv[3]);
const pairs = Number(process.argv[4]);
let events;
function mark(x) {
  const now = process.hrtime.bigint();
  if (events) events.push([Number(x >> 32n), Number(x & 0xffffffffn), now]);
  return 0n;
}
// Timing-dependent loader strings change allocation sizes. Use the same
// guest clock for counter comparisons while phase markers use host time.
const keys = JSON.parse(process.argv[5] || "[]");
const clock = keys.length ? () => 1797552000000000000n : () => BigInt(Date.now()) * 1000000n;
const mod = new WebAssembly.Module(fs.readFileSync(process.argv[2]));
const e = new WebAssembly.Instance(mod, {
  scriptw: { clock, stdout: x => x >> 32n, stderr: mark }
}).exports;
e._initialize();
const counters = keys.map(key => e["probe_" + key]);
for (let i = 0; i < pairs; ++i) {
  for (const route of routes) {
    const input = Buffer.from("render" + route);
    events = [];
    for (const counter of counters) counter.value = 0;
    const count = e.scriptw_gc_count();
    const start = process.hrtime.bigint();
    const ptr = e.scriptw_reserve(input.length);
    new Uint8Array(e.memory.buffer, ptr, input.length).set(input);
    assert.equal(e.scriptw_call(6), 0);
    const out = e.scriptw_result();
    const response = Buffer.from(e.memory.buffer, Number(out & 0xffffffffn), Number(out >> 32n)).toString();
    const trace = counters.length
      ? counters.map(c => c.value >>> 0)
      : events.map(([phase, value, time]) => [phase, value, Number(time - start)]);
    const row = [response, Number(e.scriptw_gc_count() - count), e.memory.buffer.byteLength, trace];
    if (counters.length && events.length) row.push(events.map(([, address]) => address));
    console.log(JSON.stringify(row));
  }
}
