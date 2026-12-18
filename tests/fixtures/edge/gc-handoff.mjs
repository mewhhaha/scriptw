let from, to, retained;
export function seed(s) {
  from = {child: {text: "kept:" + s, code: +s + 1}};
  return pressure();
}
export function seedArray(s) {
  from = [{text: "kept:" + s, code: +s + 1}];
  return pressure();
}
export function seedRecord(s) {
  from = {first: 1, second: 2, child: {text: "kept:" + s, code: +s + 1}};
  return pressure();
}
function pressure() {
  // Cross the automatic threshold and keep the queue nonempty for
  // several slices while the child moves to a newly allocated array.
  const bytes = 3 * 1024 * 1024;
  retained = [new Uint8Array(bytes), new Uint8Array(bytes), new Uint8Array(bytes)];
  return retained.length;
}
export function move() {
  to = [from.child];
  from.child = null;
  return "moved";
}
export function moveArray() {
  to = [from[0]];
  // A push can reuse an existing backing slot after a length change.
  from.length = 0;
  from.push(null);
  // Exercise the ASCII store and multibyte encoder during a suspended trace.
  return Reflect.apply(String.fromCharCode, null, [99, 97, 102, 233]);
}
export function moveRecord() {
  to = [from.child];
  // Deletion expands the record and clears all three old value slots.
  delete from.first;
  from.child = null;
  return "moved";
}
export function read() {
  return to[0].text + "/" + to[0].code;
}
