// Diagnostic host hooks. Save only exported counters from the current instance.
const counters = [];
function track(exports) {
  for (const [name, counter] of Object.entries(exports)) {
    if (name.startsWith("hit_")) counters.push({name: name.slice(4), counter, last: 0n});
  }
  return exports;
}
function snapshot() {
  const calls = {};
  for (const item of counters) {
    const current = item.counter.value;
    if (current !== item.last) calls[item.name] = Number(current - item.last);
    item.last = current;
  }
  console.log("scriptw-calls " + JSON.stringify(calls));
}
