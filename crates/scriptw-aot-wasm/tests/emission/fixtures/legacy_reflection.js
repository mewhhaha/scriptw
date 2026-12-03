// Run with scriptw --host-surface test262 run legacy_reflection.js.
function check(condition, message) {
  if (!condition) throw new Error(message);
}

function descriptor(target, key) {
  const result = Object.getOwnPropertyDescriptor(target, key);
  check(result !== undefined, 'legacy own descriptor');
  check(!result.writable && !result.enumerable && result.configurable,
        'legacy attributes');
  return result.value;
}

let saved;
let expectedActuals;
function mapped(probe, value) {
  // The lexical arguments binding is unused. Reflection must see the
  // changed parameter and be able to change it back through its cell.
  value = 99;
  probe.inspect;
  return value;
}
const inherited = Object.create(mapped);
const observer = {
  get inspect() {
    gc();
    const actual = descriptor(mapped, 'arguments');
    check(actual === mapped.arguments && actual === Reflect.get(mapped, 'arguments'),
          'repeated reads use the same materialized object');
    check(Reflect.get(inherited, 'arguments', {}) === actual,
          'inherited reads resolve against the descriptor owner');
    check(actual.length === expectedActuals && actual[0] === observer && actual[1] === 99,
          'original actuals and updated mapped parameter');
    if (expectedActuals >= 3) check(Object.is(actual[2], -0), 'third scalar lane');
    if (expectedActuals >= 4) check(Number.isNaN(actual[3]), 'fourth scalar lane');
    if (expectedActuals >= 5) check(actual[4].marker === 5, 'fifth reference lane');
    if (expectedActuals >= 6) check(actual[5] === 7n, 'sixth reference lane');
    if (expectedActuals >= 7) check(actual[6] === 'extra', 'vector overflow lane');
    actual[1] = 7;
    saved = actual;
  }
};
function invokeTwo() { 'use strict'; return mapped(observer, 2); }
function invokeSix() { 'use strict'; return mapped(observer, 2, -0, NaN, { marker: 5 }, 7n); }
function invokeSeven() {
  'use strict';
  return mapped(observer, 2, -0, NaN, { marker: 5 }, 7n, 'extra');
}
expectedActuals = 2;
check(invokeTwo() === 7, 'two local arguments and write-back');
const first = saved;
expectedActuals = 6;
check(invokeSix() === 7, 'six local arguments and write-back');
expectedActuals = 7;
check(invokeSeven() === 7, 'vector arguments and write-back');
gc();
check(first !== saved && first[1] === 7 && saved[4].marker === 5 && saved.callee === mapped,
      'escaped arguments survive collection and later calls');
check(descriptor(mapped, 'arguments') === null && descriptor(mapped, 'caller') === null,
      'inactive descriptors');

const stopped = {};
const recursiveArguments = [];
function recursive(depth) {
  const caller = depth === 96 ? driveRecursion : recursive;
  if (depth % 24 === 0) gc();
  const actual = Reflect.get(recursive, 'arguments');
  recursiveArguments[depth] = actual;
  check(actual[0] === depth && descriptor(recursive, 'caller') === caller, 'nested activation');
  if (depth === 0) throw stopped;
  try {
    recursive(depth - 1);
    check(depth !== 1, 'inner activation completed abruptly');
  } catch (error) {
    check(depth === 1 && error === stopped, 'inner throw reached immediate caller');
  }
  check(recursive.arguments === actual && recursive.caller === caller,
        'normal and abrupt exits restore outer activation');
}
function driveRecursion() { recursive(96); }
driveRecursion();
gc();
check(recursiveArguments[0][0] === 0 && recursiveArguments[96][0] === 96,
      'deeply nested escaped arguments survive unwinding');
check(recursive.arguments === null && recursive.caller === null, 'recursive activation released');

function inspectCaller() { return Reflect.get(inspectCaller, 'caller'); }
function strictCaller() {
  'use strict';
  const actual = inspectCaller();
  return actual;
}
function sloppyCaller() {
  const arrow = () => inspectCaller();
  check(strictCaller() === null && arrow() === null, 'strict and arrow callers are opaque');
  check(inspectCaller.bind(null)() === sloppyCaller, 'bound forwarding keeps actual caller');
}
sloppyCaller();
const other = __scriptwCreateRealm().global;
const foreignCaller = other.Function('inspectCaller', 'return inspectCaller();');
check(foreignCaller(inspectCaller) === foreignCaller, 'foreign ordinary caller identity');

function detached(replace) {
  if (replace) {
    check(Object.keys(detached).length === 0, 'legacy data is not enumerable');
    for (const key of ['caller', 'arguments']) {
      check(key in detached && Object.prototype.hasOwnProperty.call(detached, key) &&
            Object.getOwnPropertyNames(detached).includes(key) && Reflect.ownKeys(detached).includes(key),
            'legacy key visibility');
    }
    detached.caller = 123;
    check(detached.caller === null, 'ordinary assignment cannot write legacy caller');
    check(delete detached.arguments, 'delete a live legacy descriptor');
    check(Object.getOwnPropertyDescriptor(detached, 'arguments') === undefined,
          'deleted descriptor is absent');
    Object.defineProperty(detached, 'arguments', { value: 42 });
    Object.defineProperty(detached, 'caller', { value: 24 });
    detached(false);
  }
  check(Reflect.get(detached, 'arguments') === 42 && Reflect.get(detached, 'caller') === 24,
        'definitions take ownership through subsequent activations');
}
detached(true);
detached(false);
check(detached.arguments === 42 && detached.caller === 24, 'exit cannot overwrite user descriptors');

function compatible(value) {
  Object.defineProperty(compatible, 'arguments', { enumerable: true });
  check(compatible.arguments[0] === value, 'compatible attributes retain the live value');
  Object.defineProperty(compatible, 'arguments', { enumerable: false });
}
compatible('first');
compatible('second');
check(compatible.arguments === null, 'compatible attributes leave inactive reflection intact');

function freeze(value) {
  Object.freeze(freeze);
  return freeze.arguments;
}
function freezeDriver() { return freeze('first'); }
const frozen = freezeDriver();
check(frozen[0] === 'first' && freeze('second') === frozen && freeze.arguments === frozen &&
      freeze.caller === freezeDriver, 'freeze without an earlier read snapshots the activation');

let normalWeak, thrownWeak;
function pass(probe) { probe.check; }
const collect = {
  get check() {
    normalWeak = new WeakRef(pass.arguments[1]);
  }
};
const collectAndThrow = {
  get check() {
    thrownWeak = new WeakRef(pass.arguments[1]);
    throw stopped;
  }
};
function oneMoreFrame(probe, token) { pass(probe, token); }
oneMoreFrame(collect, {});
try { pass(collectAndThrow, {}); } catch (error) { check(error === stopped, 'GC throw'); }
Promise.resolve().then(function () {
  gc();
  check(normalWeak.deref() === undefined && thrownWeak.deref() === undefined,
        'popped frames do not root materialized values after the job ends');
  print('legacy-reflection-ok');
});
