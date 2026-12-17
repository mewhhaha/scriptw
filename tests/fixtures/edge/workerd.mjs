import app from "./app.wasm";
import chunks from "./chunks.mjs";

const encoder = new TextEncoder(), decoder = new TextDecoder();
const loaded = [];
const e = new WebAssembly.Instance(app, {
  scriptw: {stdout: x => x >> 32n, stderr: x => x >> 32n, clock: () => BigInt(Date.now()) * 1000000n},
  "scriptw:chunks": {load(id) {
    new WebAssembly.Instance(chunks.get(id), {entry:e});
    loaded.push(id);
    return 1;
  }}
}).exports;
e._initialize();
export default {
  fetch(req) {
    const path = new URL(req.url).pathname;
    const bytes = encoder.encode("render" + path);
    const ptr = e.scriptw_reserve(bytes.length);
    new Uint8Array(e.memory.buffer, ptr, bytes.length).set(bytes);
    const status = e.scriptw_call(6);
    const x = e.scriptw_result();
    const text = decoder.decode(new Uint8Array(e.memory.buffer, Number(x & 0xffffffffn), Number(x >> 32n)));
    const headers = {"x-chunks": JSON.stringify(loaded)};
    if (status) return new Response(text,{status:500,headers});
    if (path === "/healthz") return new Response(text,{headers});
    const [code,mime,n,body] = JSON.parse(text);
    return new Response(body,{status:code,headers:{...headers,"content-type":mime,"x-memory-count":n}});
  }
};
