// Run separately from the workerd timings, on a split embedded lazy.mjs build.
const fs = require("node:fs");
const assert = require("node:assert/strict");
const [entry, rounds = "6"] = process.argv.slice(2);
const compile = file => new WebAssembly.Module(fs.readFileSync(file));
const loaded = [];
const output = x => x >> 32n;
const e = new WebAssembly.Instance(compile(entry), {
  scriptw: { stdout: output, stderr: output, clock: () => BigInt(Date.now()) * 1000000n },
  "scriptw:chunks": {
    load(id) {
      new WebAssembly.Instance(compile(entry + ".chunks/" + id + ".wasm"), { entry: e });
      loaded.push(id);
      return 1;
    }
  }
}).exports;

// The probe build exports one counter per stub. Use an ordinary build
// with --cpu-prof to collect CPU samples without the counter overhead.
const counters = Object.keys(e).filter(name => name.startsWith("hit_"));
const previous = new Map();
function sample(route) {
  if (!counters.length) return;
  const hits = {};
  for (const name of counters) {
    const value = e[name].value;
    const delta = value - (previous.get(name) || 0);
    if (delta) hits[name] = delta;
    previous.set(name, value);
  }
  console.log(JSON.stringify({ route, loads: loaded, hits }));
}

e._initialize();
sample("init");
for (let i = -1; i < 2 * Number(rounds); i++) {
  const route = i < 0 ? "/healthz" : i % 2 ? "/projects/runtime" : "/projects/runtime.rsc";
  const msg = Buffer.from("render" + route);
  const ptr = e.scriptw_reserve(msg.length);
  new Uint8Array(e.memory.buffer, ptr, msg.length).set(msg);
  const status = e.scriptw_call(6);
  const x = e.scriptw_result();
  const result = Buffer.from(e.memory.buffer, Number(x & 0xffffffffn), Number(x >> 32n)).toString();
  assert.equal(status, 0, result.slice(0, 200));
  if (i < 0) assert.equal(result, "ok");
  else assert.equal(Number(JSON.parse(result)[2]), i + 1);
  sample(route);
}
