// Run with scriptw --host-surface test262 run lazy_activation_depth.js.
function check(condition, message) {
  'use strict';
  if (!condition) throw new Error(message);
}

// Keep a continuation on every recursive call so each strict source depth
// stays active while the worker runs.
function strictAtDepth(depth, worker, value, inspect) {
  'use strict';
  if (depth !== 0) return 1 + strictAtDepth(depth - 1, worker, value, inspect);
  return 0 + worker(value, inspect);
}

function ordinaryAtDepth(value) { return arguments[0]; }

function mappedAtDepth(value, inspect) {
  value = 11;
  if (inspect) inspect();
  const result = value;
  value = 19;
  return result;
}

function neverEntered() { return neverEntered.arguments; }

const thrown = {};
let escapedNormal;
let escapedThrow;
function reflectAcrossHoles(depth, fail) {
  'use strict';
  if (depth !== 0) return 1 + reflectAcrossHoles(depth - 1, fail);
  // These strict depths above the worker have never hosted a sloppy frame.
  // The inactive lookup must visit all of them, including those below it.
  check(neverEntered.arguments === null && neverEntered.caller === null,
        'inactive lookup skips absent slots across the whole depth range');
  const found = Object.getOwnPropertyDescriptor(mappedAtDepth, 'arguments').value;
  check(found === Reflect.get(mappedAtDepth, 'arguments') && found[0] === 11,
        'a live lookup skips absent slots and finds the active worker');
  check(mappedAtDepth.caller === null, 'the strict worker caller remains hidden');
  if (fail) {
    found[0] = 71;
    escapedThrow = found;
    throw thrown;
  }
  found[0] = 31;
  escapedNormal = found;
  return 0;
}

function inspectNormal() {
  'use strict';
  return reflectAcrossHoles(7, false) + 0;
}
function inspectThrow() {
  'use strict';
  return reflectAcrossHoles(11, true) + 0;
}

// Start with the non-pooled entry to create a frame while leaving its pool
// empty. Its first mapped borrower uses exactly the same source depth.
check(strictAtDepth(17, ordinaryAtDepth, 50, null) === 67,
      'a first non-pooled activation runs at a cold depth');
check(strictAtDepth(17, mappedAtDepth, 0, inspectNormal) === 48,
      'first pool borrow has live two-way reflection');
check(escapedNormal[0] === 19 && mappedAtDepth.arguments === null,
      'normal exit preserves escaped cells and retires the active frame');
check(strictAtDepth(17, mappedAtDepth, 0, null) === 28 && escapedNormal[0] === 19,
      'a subsequent borrow does not reset escaped cells');

let caught = false;
try {
  strictAtDepth(24, mappedAtDepth, 0, inspectThrow);
} catch (error) {
  caught = error === thrown;
}
check(caught && escapedThrow[0] === 71 && mappedAtDepth.arguments === null,
      'a first borrow at a different depth retires correctly on throw');
check(strictAtDepth(24, mappedAtDepth, 0, null) === 35 &&
      escapedThrow[0] === 71 && escapedNormal[0] === 19,
      'borrowing after a throw keeps both escaped activations independent');

print('lazy-activation-depth-ok');
