import handler from "./worker.mjs";
// In-memory bindings for this serial integration test only.
const db = new Map(),
  stores = new Map();
const env = {
  STORE_DB: {
    async get(k) {
      return db.get(k) ?? null;
    },
    async put(k, v) {
      db.set(k, v);
    },
  },
  EXAMPLE_MEMORY: {
    idFromName(k) {
      return k;
    },
    get(k) {
      if (!stores.has(k)) stores.set(k, new Map());
      const store = stores.get(k);
      return {
        async atomic(fn) {
          return fn({
            get: (key) => store.get(key),
            put: (key, v) => store.set(key, v),
          });
        },
      };
    },
  },
};
export async function render(path) {
  const req = new Request("https://example.com" + path, {
    headers: { cookie: "dd_storefront_session=abcd1234abcd1234" },
  });
  const res = await handler.fetch(req, env);
  return JSON.stringify([
    res.status,
    res.headers.get("content-type"),
    res.headers.get("x-memory-count"),
    await res.text(),
  ]);
}
