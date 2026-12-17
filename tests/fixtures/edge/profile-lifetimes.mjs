// Runs in the diagnostic host only. Record reservations at allocator exit,
// before the caller can split a reservation into multiple GC blocks.
const pending = new Map(), bumps = [];
let site = 0, requested, random = 42, flags, receiver;
const patterns = [];
let distance;

// Simulate bounded caches keyed by exact source bytes and flags. Flush at
// each GC so this model would not need to retain any extra roots.
function pattern(p) {
  const view = new DataView(e.memory.buffer);
  const bytes = new Uint8Array(view.buffer, p+8, view.getUint32(p, true));
  let key = flags + ":";
  for (const byte of bytes) key += String.fromCharCode(byte);
  distance = patterns.indexOf(key);
  if (distance >= 0) patterns.splice(distance, 1);
  patterns.unshift(key);
  if (patterns.length > 64) patterns.pop();
  const rx = stats.regex ??= {calls:0, hits16:0, hits64:0, bytes16:0, bytes64:0};
  rx.calls++;
  if (distance >= 0) {
    rx.hits64++;
    if (distance < 16) rx.hits16++;
  }
}

function totals(rows, key) {
  return rows[key] ??= {calls:0, requested:0, reserved:0, reused:0};
}
function allocation(type, n) {
  if (type <= 3 || (type >= 8 && type < 32)) {
    if (type === 13 && distance >= 0) {
      stats.regex.bytes64 += n;
      if (distance < 16) stats.regex.bytes16 += n;
    }
    if (type === 1) {
      const byKind = stats.properties ??= {};
      const t = byKind[receiver] ??= {calls:0, requested:0};
      t.calls++;
      t.requested += n;
    }
    site = type;
    return;
  }
  if (type === 36) { flags = n; return; }
  if (type === 37) { pattern(n); return; }
  if (type === 38) { receiver = n; return; }
  if (type === 35) {
    while (bumps.length && bumps.at(-1) >= n) {
      const start = bumps.pop();
      stats.rewound = (stats.rewound || 0) + pending.get(start).size;
      pending.delete(start);
    }
    return;
  }
  if (type === 32) {
    requested = n;
    return;
  }
  if (type !== 33 && type !== 34) throw new Error("Unexpected allocation tag");
  const size = new DataView(e.memory.buffer).getUint32(n, true) & ~7;
  if (size < requested + 8 || pending.has(n)) throw new Error("Invalid reservation");
  pending.set(n, {size, site, smallArray:site === 3 && requested === 80});
  if (type === 34) bumps.push(n);
  const t = totals(stats.allocations, site);
  t.calls++;
  t.requested += requested;
  t.reserved += size;
  if (type === 33) t.reused += size;

  // Sample small requests at 1/64, and capture every large allocation.
  // Never use instrumented runs for timing.
  random ^= random << 13;
  random ^= random >>> 17;
  random ^= random << 5;
  if (requested >= 4096 || !(random & 63)) {
    const frames = Array.from(new Error().stack.matchAll(/\/(\w+)\.wasm:wasm-function\[(\d+)\]/g),
                              m => m[1]+"#"+m[2]);
    stats.samples.push([site, requested, frames]);
  }
  site = 0;
}

function firstTrace(c, words) {
  c.regions = {4096:regions(c, words, 4096), 65536:regions(c, words, 65536)};
  patterns.length = 0;
  c.first = {};
  c.arrays = {};
  for (const [start, {size, site, smallArray}] of pending) {
    if (start < c.base) continue; // Outside this minor collection.
    const stop = start + size;
    if (stop > c.end) throw new Error("Reservation outside heap");
    if (smallArray) {
      // new_arr coallocates the 48-byte header and four eight-byte slots.
      // Only a snapshot at GC, not the high-water mark of the array.
      const a = (start + 8) / 4;
      if (words[a] !== 1) throw new Error("Unexpected array layout");
      const key = words[a+8] === start+8+48 ? words[a+6] : "moved";
      c.arrays[key] = (c.arrays[key] || 0) + 1;
    }
    const t = c.first[site] ??= {blocks:0, bytes:0, marked:0, liveBytes:0};
    for (let p = start; p < stop;) {
      const length = words[p/4] & ~7;
      if (!length || p + length > stop) throw new Error("Invalid split reservation");
      t.blocks++;
      t.bytes += length;
      if (words[p/4+1]) {
        t.marked++;
        t.liveBytes += length;
      }
      p += length;
    }
    pending.delete(start);
  }
  bumps.length = 0;
}

// Count complete aligned regions inside the sweep range only. A single
// marked block pins every region it overlaps, even if its header is outside.
// A dead block may straddle a boundary, so this is an occupancy measurement.
function regions(c, words, width) {
  const first = Math.ceil(c.base / width);
  const end = Math.floor(c.liveEnd / width);
  const total = Math.max(0, end - first);
  const pinned = new Uint8Array(total);
  const headers = new Uint32Array(total);
  const large = new Uint8Array(total);
  for (let p = c.base; p < c.liveEnd;) {
    const start = Math.floor(p / width);
    const stop = p + (words[p/4] & ~7);
    if (stop <= p || stop > c.liveEnd) throw new Error("Invalid sweep boundary");
    if (start >= first && start < end) {
      headers[start-first]++;
      // gc_small_block also accepts large free runs with the coalescing marker.
      const run = (words[p/4] & 7) === 4 && words[p/4+2] === 1;
      if (stop - p > 512 && !run) large[start-first] = 1;
    }
    if (words[p/4+1]) {
      for (let i = Math.max(first, start); i < end && i*width < stop; i++) {
        pinned[i-first] = 1;
      }
    }
    p = stop;
  }
  let empty = 0, emptyHeaders = 0, smallHeaders = 0;
  for (let i = 0; i < total; i++) {
    if (!pinned[i]) {
      empty++;
      emptyHeaders += headers[i];
      if (!large[i]) smallHeaders += headers[i];
    }
  }
  return {total, empty, emptyHeaders, smallHeaders};
}
