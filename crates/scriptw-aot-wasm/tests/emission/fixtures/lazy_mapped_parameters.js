// Run with scriptw --host-surface test262 run lazy_mapped_parameters.js.
function check(condition, message) {
  if (!condition) throw new Error(message);
}

let escaped;
function writeAroundObservation(value, callback) {
  value = 10;
  if (callback) callback();
  const result = value;
  value = 30;
  return result;
}
check(writeAroundObservation(1, null) === 10, 'writes before any observation');
check(writeAroundObservation.arguments === null, 'inactive reflection is null');

const stopped = {};
let recursiveEscape;
function recurse(value, descend) {
  if (descend) {
    value = 41;
    try {
      recurse(2, false);
    } catch (error) {
      check(error === stopped, 'inner throw');
    }
    // The inner observation must leave the outer parameter in its own frame.
    return value;
  }
  const args = Reflect.get(recurse, 'arguments');
  check(args[0] === 2, 'reflection picks the innermost matching activation');
  args[0] = 81;
  check(value === 81, 'inner parameter reads its own materialized cell');
  value = 86;
  recursiveEscape = args;
  throw stopped;
}
check(recurse(1, true) === 41 && recurse.arguments === null,
      'an unobserved outer activation survives the nested throw');
check(recursiveEscape[0] === 86, 'the throwing activation leaves a valid escaped mapping');

function observeWrite() {
  const args = Object.getOwnPropertyDescriptor(writeAroundObservation, 'arguments').value;
  check(args === writeAroundObservation.arguments && args[0] === 10,
        'arguments identity and writes before observation');
  args[0] = 20;
  escaped = args;
}
check(writeAroundObservation(1, observeWrite) === 20,
      'a reflected index write updates the parameter');
const firstEscape = escaped;
check(firstEscape[0] === 30, 'a later parameter assignment updates the escaped index');
check(writeAroundObservation(2, null) === 10, 'later frames do not reuse old mapped cells');
check(writeAroundObservation(3, observeWrite) === 20 && escaped !== firstEscape,
      'each activation owns its arguments identity and cells');
gc();
check(firstEscape[0] === 30 && escaped[0] === 30 && recursiveEscape[0] === 86,
      'popping frames and collecting preserves escaped mapped values');

function callAfterObservation(target, callback) {
  callback();
  return target();
}
function originalTarget() { return 'original'; }
function replacementTarget() { return 'replacement'; }
function observeTarget() { callAfterObservation.arguments[0] = replacementTarget; }
check(callAfterObservation(originalTarget, observeTarget) === 'replacement',
      'call dispatch reads the current mapped binding');

function readAfterGetter(value, source) { return source.read(value); }
function identity(value) { return value; }
const reentrantCallee = {
  get read() {
    readAfterGetter.arguments[0] = 45;
    return identity;
  }
};
check(readAfterGetter(4, reentrantCallee) === 45,
      'a callee property getter can change a formal before argument evaluation');

function missingArgument(value, absent) {
  const args = Object.getOwnPropertyDescriptor(missingArgument, 'arguments').value;
  check(args.length === 1 && !(1 in args) && absent === undefined,
        'an omitted formal has no mapped index');
  args[1] = 80;
  check(absent === undefined, 'adding an omitted index does not create a mapping');
  absent = 55;
  check(args[1] === 80 && absent === 55, 'omitted formal writes stay local');
  args[0] = 71;
  return value;
}
check(missingArgument(4) === 71, 'a supplied index in the same frame is still mapped');

let detachedArguments;
function detach(a, b, c, d, callback) {
  callback();
  check(a === 31 && b === 41 && c === 51 && d === 61,
        'detaching snapshots current cell values; a value-only definition keeps mapping');
  a = 100;
  b = 200;
  c = 300;
  d = 400;
  return a + b + c + d;
}
function observeDetach() {
  const args = detach.arguments;
  args[0] = 31;
  check(delete args[0] && !(0 in args), 'delete removes a mapped own index');
  args[0] = 33;
  Object.defineProperty(args, '1', { value: 41, writable: false });
  args[2] = 51;
  Object.defineProperty(args, '2', { get() { return 88; } });
  Object.defineProperty(args, '3', { value: 61 });
  detachedArguments = args;
}
check(detach(1, 2, 3, 4, observeDetach) === 1000, 'detached parameters remain writable');
check(detachedArguments[0] === 33 && detachedArguments[1] === 41 &&
      detachedArguments[2] === 88 && detachedArguments[3] === 400,
      'only the surviving mapping follows writes after deactivation');

function capturedMapping(value, callback) {
  function read() { return value; }
  callback(read);
  value = 32;
  return read;
}
function observeCaptured(read) {
  const args = capturedMapping.arguments;
  check(read() === 5 && args[0] === 5, 'captured formal starts initialized');
  args[0] = 22;
  check(read() === 22, 'closure and arguments observe the same captured cell');
  escaped = args;
}
const captured = capturedMapping(5, observeCaptured);
check(captured() === 32 && escaped[0] === 32,
      'captured closure and escaped arguments share the later write');
escaped[0] = 42;
check(captured() === 42, 'the shared captured cell survives deactivation');

function makeOuterCapture(parentValue) {
  return function nestedMapping(value, callback) {
    if (callback) callback();
    return value + parentValue;
  };
}
const nestedFirst = makeOuterCapture(100);
const nestedSecond = makeOuterCapture(200);
function observeNested() { nestedFirst.arguments[0] = 50; }
check(nestedFirst(1, null) === 101 && nestedSecond(2, null) === 202,
      'reused parameter storage can follow distinct lexical parents');
check(nestedFirst(3, observeNested) === 150 && nestedSecond(4, null) === 204,
      'escaped mapping does not disturb an outer capture on the next entry');

function shadowedMapping(value, callback) {
  {
    let value = 70;
    callback();
    check(value === 70, 'an inner lexical binding is independent of the mapping');
  }
  return value;
}
function observeShadowed() { shadowedMapping.arguments[0] = 12; }
check(shadowedMapping(6, observeShadowed) === 12, 'reflection targets the formal binding');

function duplicateMapping(value, value) {
  const args = duplicateMapping.arguments;
  args[0] = 17;
  check(value === 8, 'only the last duplicate owns the mapping');
  args[1] = 18;
  return value;
}
check(duplicateMapping(7, 8) === 18, 'ineligible duplicate formals retain mapped behavior');

let frozenArguments;
function freezeBeforeRead(value) {
  Object.freeze(freezeBeforeRead);
  value = 9;
  return value;
}
check(freezeBeforeRead(8) === 9, 'attribute change observes the active arguments');
frozenArguments = freezeBeforeRead.arguments;
check(frozenArguments[0] === 9, 'freezing the function retains the live mapping');
check(freezeBeforeRead(5) === 9 && freezeBeforeRead.arguments === frozenArguments &&
      frozenArguments[0] === 9, 'a later call does not attach to a frozen snapshot');

function consumedBeforeObservation(value, callback) {
  return callback(value);
}
function observeConsumed(value) {
  const snapshot = consumedBeforeObservation.arguments;
  snapshot[0] = 55;
  check(snapshot[0] === 55, 'the argument object retains ordinary writes');
  return value;
}
check(consumedBeforeObservation(19, observeConsumed) === 19,
      'reflection cannot change an already evaluated operand');

let weakUnobserved;
function callWithoutObservation(value, callback) { callback(value); }
function rememberWeak(value) { weakUnobserved = new WeakRef(value); }
// Retire an unobserved frame at a different source depth than the later job.
function rememberFromNestedFrame() { callWithoutObservation({}, rememberWeak); }
rememberFromNestedFrame();
Promise.resolve().then(function () {
  gc();
  check(weakUnobserved.deref() === undefined,
        'unobserved inactive frame storage does not retain parameter references');
  print('lazy-mapped-parameters-ok');
});
