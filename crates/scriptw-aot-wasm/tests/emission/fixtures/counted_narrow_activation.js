// Run with scriptw --host-surface test262 run counted_narrow_activation.js.
function check(condition, message) {
  'use strict';
  if (!condition) throw new Error(message);
}

const payload = { marker: 'extra' };
let owner, expected, saved;
function observe() {
  'use strict';
  const descriptor = Object.getOwnPropertyDescriptor(owner, 'arguments');
  const actual = descriptor.value;
  check(!descriptor.writable && !descriptor.enumerable && descriptor.configurable,
        'legacy argument descriptor attributes');
  check(actual === Reflect.get(owner, 'arguments') && actual.callee === owner,
        'reflection preserves identity and callee');
  check(actual.length === expected.length && !(expected.length in actual),
        'exact actual count without padding');
  for (let i = 0; i < expected.length; i++) {
    check(Object.hasOwn(actual, i) && Object.is(actual[i], expected[i]),
          'actual value and indexed presence');
  }
  actual[0] = 301;
  actual[1] = 302;
  saved = actual;
}

function pair(first, second) {
  observe();
  const result = [first, second];
  first = 101;
  second = 202;
  return result;
}
function directPair0() { 'use strict'; return pair(); }
function directPair1() { 'use strict'; return pair(undefined); }
function directPair2() { 'use strict'; return pair(undefined, -0); }
function directPair3() { 'use strict'; return pair(undefined, -0, payload); }
function directPair6() { 'use strict'; return pair(undefined, -0, payload, NaN, null, true); }
function directPair7() { 'use strict'; return pair(undefined, -0, payload, NaN, null, true, 7n); }
function dynamicPair(target, value) { 'use strict'; return target(value); }
function callDynamicPair1() { 'use strict'; return dynamicPair(pair, undefined); }

function verifyPair(callee, invoke, input, newTarget) {
  'use strict';
  owner = callee;
  expected = input;
  const result = invoke();
  const values = newTarget ? result.values : result;
  check(values[0] === (input.length ? 301 : undefined) &&
        values[1] === (input.length > 1 ? 302 : undefined),
        'supplied formals alias their own cells, omitted formals do not');
  check(saved[0] === (input.length ? 101 : 301) &&
        saved[1] === (input.length > 1 ? 202 : 302),
        'post-observation formal writes only update mapped indices');
  check(callee.arguments === null, 'reflection clears on ordinary exit');
  if (newTarget) {
    check(result.actualNewTarget === newTarget &&
          Object.getPrototypeOf(result) === newTarget.prototype, 'construct preserves newTarget');
  }
}

verifyPair(pair, directPair0, []);
verifyPair(pair, directPair1, [undefined]);
verifyPair(pair, directPair2, [undefined, -0]);
const earlierPair = saved;
verifyPair(pair, directPair3, [undefined, -0, payload]);
verifyPair(pair, directPair6, [undefined, -0, payload, NaN, null, true]);
verifyPair(pair, directPair7, [undefined, -0, payload, NaN, null, true, 7n]);
verifyPair(pair, callDynamicPair1, [undefined]);
check(earlierPair[0] === 101 && earlierPair[1] === 202 && earlierPair !== saved,
      'later calls preserve an earlier activation’s escaped mapping');

let argumentOrder = '';
function recordArgument(mark, value) { argumentOrder += mark; return value; }
const dynamicReceiver = {
  get call() {
    argumentOrder += 'get:';
    return pair;
  }
};
function callDynamicPair7() {
  'use strict';
  return dynamicReceiver.call(
    recordArgument('0', undefined), recordArgument('1', -0), recordArgument('2', payload),
    recordArgument('3', NaN), recordArgument('4', null), recordArgument('5', true),
    recordArgument('6', 7n)
  );
}
verifyPair(pair, callDynamicPair7, [undefined, -0, payload, NaN, null, true, 7n]);
check(argumentOrder === 'get:0123456', 'dynamic surplus fallback evaluates callee and actuals once in order');

function single(value) { observe(); return value; }
function directSingle0() { 'use strict'; return single(); }
function directSingle1() { 'use strict'; return single(undefined); }
function directSingle2() { 'use strict'; return single(undefined, payload); }
owner = single;
expected = [];
check(directSingle0() === undefined && saved[0] === 301, 'one-formal entry with no actuals');
expected = [undefined];
check(directSingle1() === 301, 'one-formal entry with one actual');
expected = [undefined, payload];
check(directSingle2() === 301, 'one-formal entry with surplus actual');

function duplicate(value, value) {
  const actual = duplicate.arguments;
  const initial = actual[0];
  actual[0] = 23;
  const firstWrite = value;
  if (actual.length === 2) actual[1] = 34;
  const secondWrite = value;
  value = 45;
  return [initial, firstWrite, secondWrite, actual[0], actual[1]];
}
const duplicateShort = duplicate(payload);
const duplicateFull = duplicate(payload, 12);
check(duplicateShort[0] === payload && duplicateShort[1] === undefined &&
      duplicateShort[2] === undefined && duplicateShort[3] === 23 &&
      duplicateShort[4] === undefined, 'an earlier duplicate formal preserves its unmapped raw lane');
check(duplicateFull[0] === payload && duplicateFull[1] === 12 &&
      duplicateFull[2] === 34 && duplicateFull[3] === 23 && duplicateFull[4] === 45,
      'only the last duplicate formal shares its cell with the arguments object');

function none() { observe(); return 17; }
function directNone2() { 'use strict'; return none(undefined, payload); }
owner = none;
expected = [undefined, payload];
check(directNone2() === 17, 'zero-formal entry keeps surplus actuals');

function preserveReceiver(value) { observe(); return [this, value, new.target]; }
const methodTarget = { call: preserveReceiver };
owner = preserveReceiver;
expected = [undefined];
const methodResult = methodTarget.call(undefined);
const boxedResult = preserveReceiver.call(23, undefined);
const globalResult = preserveReceiver(undefined);
check(methodResult[0] === methodTarget && methodResult[1] === 301 && methodResult[2] === undefined,
      'ordinary method call preserves the receiver independently of count');
check(typeof boxedResult[0] === 'object' && boxedResult[0].valueOf() === 23 &&
      boxedResult[1] === 301 && boxedResult[2] === undefined, 'ordinary call preserves sloppy boxing');
check(globalResult[0] === globalThis && globalResult[1] === 301 && globalResult[2] === undefined,
      'an ordinary direct call binds the sloppy global receiver');

function CountedCtor(first, second) {
  observe();
  this.values = [first, second];
  this.actualNewTarget = new.target;
  first = 101;
  second = 202;
}
function directConstruct1() { 'use strict'; return new CountedCtor(undefined); }
function directConstruct2() { 'use strict'; return new CountedCtor(undefined, -0); }
function directConstruct3() { 'use strict'; return new CountedCtor(undefined, -0, payload); }
function Alternate() {}
function dynamicConstruct(target, newTarget) {
  'use strict';
  return Reflect.construct(target, [undefined, -0, payload, NaN, null, true, 7n], newTarget);
}
function callDynamicConstruct() { 'use strict'; return dynamicConstruct(CountedCtor, Alternate); }
verifyPair(CountedCtor, directConstruct1, [undefined], CountedCtor);
verifyPair(CountedCtor, directConstruct2, [undefined, -0], CountedCtor);
verifyPair(CountedCtor, directConstruct3, [undefined, -0, payload], CountedCtor);
verifyPair(CountedCtor, callDynamicConstruct, [undefined, -0, payload, NaN, null, true, 7n], Alternate);

const stopped = {};
let escapedInner;
function recurse(value, next) {
  const snapshot = recurse.arguments;
  if (!next) {
    check(snapshot.length === 1 && Object.hasOwn(snapshot, 0) && snapshot[0] === undefined,
          'inner explicit undefined index remains mapped');
    check(recurse.caller === recurse, 'the recursive caller retains its identity');
    snapshot[0] = 81;
    snapshot[1] = 99;
    check(value === 81 && next === undefined, 'inner existing and newly added indices differ');
    value = 86;
    escapedInner = snapshot;
    throw stopped;
  }
  snapshot[0] = 41;
  let caught = false;
  try { recurse(undefined); } catch (error) { caught = error === stopped; }
  check(caught && recurse.arguments === snapshot && value === 41,
        'an inner throw leaves the caller’s reflected frame active');
  return value;
}
check(recurse(1, true) === 41 && recurse.arguments === null,
      'outer frame retires after normal completion');
gc();
check(escapedInner[0] === 86 && escapedInner[1] === 99,
      'throwing inner frame leaves independently escaped arguments');

function stringifyValue(value) { return JSON.stringify(value); }
function decodeValue(value) { return decodeURIComponent(value); }
check(stringifyValue('plain') === '"plain"' && decodeValue('a%20b') === 'a b',
      'builtin hits before replacement');
const jsonDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'JSON');
const uriDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'decodeURIComponent');
const events = [];
const replacementJson = {
  get stringify() {
    events.push('get stringify');
    stringifyValue.arguments[0] += ':member';
    return function (value) {
      'use strict';
      check(this === replacementJson, 'fallback keeps the property receiver');
      events.push('call stringify');
      return value;
    };
  }
};
function markOperand(value) { events.push('operand'); return value; }
function decodeOperand(value) { return decodeURIComponent(markOperand(value)); }
function stringifyOperand(value) { return JSON.stringify(markOperand(value)); }
try {
  Object.defineProperty(globalThis, 'JSON', {
    configurable: true,
    get() {
      events.push('get JSON');
      stringifyValue.arguments[0] = 'namespace';
      return replacementJson;
    }
  });
  check(stringifyValue('old') === 'namespace:member' &&
        events.join('|') === 'get JSON|get stringify|call stringify',
        'namespace and callee getters run before reading the formal');

  events.length = 0;
  let reflectedUri = decodeValue;
  Object.defineProperty(globalThis, 'decodeURIComponent', {
    configurable: true,
    get() {
      events.push('get decode');
      reflectedUri.arguments[0] = 'changed';
      return function (value) {
        'use strict';
        check(this === undefined, 'fallback keeps the global-reference receiver');
        events.push('call decode');
        return value;
      };
    }
  });
  check(decodeValue('old') === 'changed' && events.join('|') === 'get decode|call decode',
        'the URI getter can mutate the formal before a direct operand read');
  events.length = 0;
  reflectedUri = decodeOperand;
  check(decodeOperand('old') === 'changed' && events.join('|') === 'get decode|operand|call decode',
        'callable selection precedes operand evaluation on URI fallback');

  events.length = 0;
  Object.defineProperty(globalThis, 'JSON', {
    configurable: true,
    get() {
      events.push('get JSON');
      return {
        get stringify() {
          events.push('get stringify');
          check(stringifyOperand.arguments[0] === 'old', 'throwing getter sees the live frame');
          throw stopped;
        }
      };
    }
  });
  let caught = false;
  try { stringifyOperand('old'); } catch (error) { caught = error === stopped; }
  check(caught && events.join('|') === 'get JSON|get stringify' &&
        stringifyOperand.arguments === null, 'a throwing callee getter skips operands and unwinds');
} finally {
  Object.defineProperty(globalThis, 'JSON', jsonDescriptor);
  Object.defineProperty(globalThis, 'decodeURIComponent', uriDescriptor);
}
check(stringifyValue('restored') === '"restored"' && decodeValue('x%20y') === 'x y',
      'restored builtins hit again');

print('counted-narrow-activation-ok');
