// Fresh process, then fresh instance sharing compiled WebAssembly modules.
const fs = require("node:fs");
const assert = require("node:assert/strict");
const file = process.argv[2];
const onDemand = process.argv.includes("--on-demand");
const chunks = new Map();
const bytes = fs.readFileSync(file);
if (!onDemand && fs.existsSync(file + ".chunks")) {
  for (const f of fs.readdirSync(file + ".chunks").sort()) {
    if (f.endsWith(".wasm")) chunks.set(parseInt(f), fs.readFileSync(file + ".chunks/" + f));
  }
}
const times = {};
function measure(name, fn) {
  if (process.env.TRACE_PHASE) fs.writeSync(1, "@ " + name + "\n");
  const cpu = process.cpuUsage();
  const start = process.hrtime.bigint();
  const result = fn();
  const wall = Number(process.hrtime.bigint() - start);
  const { user, system } = process.cpuUsage(cpu);
  times[name] = [wall, (user + system) * 1000];
  if (process.env.TRACE_PHASE) fs.writeSync(1, "@ end\n");
  return result;
}
const app = measure("module", () => new WebAssembly.Module(bytes));
for (const [id, data] of chunks) {
  chunks.set(id, measure("module." + id, () => new WebAssembly.Module(data)));
}
const output = x => x >> 32n;
for (const prefix of ["cold.", "reuse."]) {
  const imports = {
    scriptw: { stdout: output, stderr: output, clock: () => BigInt(Date.now()) * 1000000n },
    "scriptw:chunks": {
      load(id) {
        // A filesystem host can defer reading and compiling the module too.
        // Reuse compiled code across instances, never the instance's imports.
        if (onDemand && !chunks.has(id)) {
          const data = measure(prefix + "read." + id, () => fs.readFileSync(file + ".chunks/" + id + ".wasm"));
          chunks.set(id, measure(prefix + "compile." + id, () => new WebAssembly.Module(data)));
        }
        measure(prefix + "install." + id, () => new WebAssembly.Instance(chunks.get(id), {entry: e}));
        return 1;
      }
    }
  };
  const e = measure(prefix + "instance", () => new WebAssembly.Instance(app, imports).exports);
  measure(prefix + "initialize", () => e._initialize());
  for (const [i, route] of ["/healthz", "/projects/runtime.rsc", "/projects/runtime"].entries()) {
    const body = measure(prefix + ["health", "Flight", "HTML"][i], () => {
      const msg = Buffer.from("render" + route);
      const ptr = e.scriptw_reserve(msg.length);
      new Uint8Array(e.memory.buffer, ptr, msg.length).set(msg);
      const status = e.scriptw_call(6);
      const x = e.scriptw_result();
      const text = Buffer.from(e.memory.buffer, Number(x & 0xffffffffn), Number(x >> 32n)).toString();
      assert.equal(status, 0, text.slice(0, 200));
      return text;
    });
    if (!i) assert.equal(body, "ok");
    else {
      const [code, mime, count, text] = JSON.parse(body);
      assert.equal(code, 200);
      assert.ok(mime.startsWith(i === 1 ? "text/x-component" : "text/html"));
      assert.equal(Number(count), i);
      assert.ok(text.includes("Runtime valley print"));
    }
  }
}
console.log(JSON.stringify(times));
