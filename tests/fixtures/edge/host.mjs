// Serial test host. Each scheduled callback runs in a later microtask.
// There is no wall clock delay or concurrent context propagation.
const enqueue = (job) => Promise.resolve().then(job);
class MessageChannel {
  constructor() {
    this.port1 = {
      postMessage: (data) => enqueue(() => this.port2.onmessage?.({ data })),
    };
    this.port2 = {
      postMessage: (data) => enqueue(() => this.port1.onmessage?.({ data })),
    };
  }
}
let timers = new Set(),
  ticket = 0;
function setTimeout(fn, delay, ...args) {
  const n = ++ticket;
  timers.add(n);
  enqueue(() => {
    if (timers.delete(n)) fn(...args);
  });
  return n;
}
Object.assign(globalThis, {
  MessageChannel,
  setTimeout,
  clearTimeout: (n) => timers.delete(n),
  queueMicrotask: enqueue,
});
globalThis.__dd_bridge = (op, ...args) => {
  if (op === 15) {
    print(...args);
    return;
  }
  throw new Error("Unsupported host op " + op);
};
globalThis.__dd_async_context = {
  runWithAsyncLocalStore(key, value, fn, ...args) {
    const prev = key.current;
    key.current = value;
    try {
      const result = fn(...args);
      if (result && typeof result.then === "function")
        return Promise.resolve(result).finally(() => {
          key.current = prev;
        });
      key.current = prev;
      return result;
    } catch (e) {
      key.current = prev;
      throw e;
    }
  },
  getAsyncLocalStore(key) {
    return key.current;
  },
  enterWithAsyncLocalStore(key, value) {
    key.current = value;
  },
  disableAsyncLocalStore(key) {
    delete key.current;
  },
};
