// Run through the Wasm CLI with the same continuing calls before and after mutations.
function get(map, key) { const result = map.get(key); return result; }
function set(map, key, value) { const result = map.set(key, value); return result; }
function own(obj, key) { const result = Object.hasOwn(obj, key); return result; }
function integer(x) { const result = Number.isInteger(x); return result; }
function finite(x) { const result = Number.isFinite(x); return result; }
function check(value, reason) { if (!value) throw reason; }

const m = new Map();
check(set(m, -0, 3) === m && get(m, +0) === 3 && 1 / m.keys().next().value === Infinity, "zero");
set(m, NaN, 4);
set(m, 0 / 0, 5);
check(m.size === 2 && get(m, NaN) === 5, "NaN");
for (const text of ["tea", "zoë", "茶", "𐀀", "\uD800"]) {
    set(m, text, 6);
    check(get(m, (text + "!").slice(0, -1)) === 6, "equal string contents");
}
const identity = {};
set(m, identity, undefined);
check(m.has(identity) && !m.has({}) && get(m, {}) === undefined, "object identity");
set(m, "signed", -0);
set(m, "signed", +0);
check(1 / get(m, "signed") === Infinity, "signed value update");
class Derived extends Map {
    get(k) { return super.get(k) + 1; }
    set(k, v) { return super.set(k, v + 1); }
}
const derived = new Derived();
check(set(derived, "x", 5) === derived && get(derived, "x") === 7, "derived");
const p = new Proxy(m, {get(o, k) { return o[k]; }});
let threw = false;
try { get(p, "x"); } catch (e) { threw = e instanceof TypeError; }
check(threw, "proxy brand check");

let reads = 0;
const originalGet = Map.prototype.get;
const originalSet = Map.prototype.set;
const saved = new Map();
const shadowed = new Map();
set(shadowed, "k", 1);
check(get(shadowed, "k") === 1, "warm intrinsic");
Object.defineProperty(shadowed, "get", {configurable: true, get() {
    reads++;
    return function(k) { return this === shadowed && k === "k"; };
}});
shadowed.set = function(k, v) { return this === shadowed && k === "k" && v; };
check(get(shadowed, "k") === true && reads === 1 && set(shadowed, "k", 7) === 7, "own methods");

function updateDuringGet() {
    set(saved, "k", 21);
    return "k";
}
check(saved.get(updateDuringGet()) === 21, "reentrant update");
for (let i = 0; i < 80; i++) set(saved, "key:" + i, i);
for (let i = 0; i < 80; i++) check(get(saved, "key:" + i) === i, "rehash");
function replaceMethods() {
    Map.prototype.get = function(k) { return this === saved && k === "k" ? "patched" : false; };
    Map.prototype.set = function(k, v) { return this === saved && k === "k" && v === 9; };
    return 8;
}
function reenter() { return [saved.set("k", replaceMethods())][0]; }
check(reenter() === saved && originalGet.call(saved, "k") === 8, "method read before argument");
check(get(saved, "k") === "patched" && set(saved, "k", 9) === true, "mutated prototype");
Map.prototype.get = originalGet;
Map.prototype.set = originalSet;

const object = Object.create({ inherited: 1 });
Object.defineProperty(object, "x", {get() { throw "value getter"; }});
check(own({tea: 1}, "tea") && own(object, "x") && !own(object, "inherited"), "own keys");
check(own("tea", 1) && own(object, {toString() { return "x"; }}), "coercion");
check(integer(-0) && integer(1e20) && !integer(1.5) && !integer(Infinity) && !integer(NaN), "integer");
check(finite(1.5) && !finite("1") && !finite(null) && !finite(-Infinity) && !finite(NaN), "finite");
Object.hasOwn = function(o, k) { return this === Object && o === object && k === 3 ? 17 : 0; };
Number.isInteger = function(x) { return this === Number && x === 4 ? 18 : 0; };
Number.isFinite = function(x) { return this === Number && x === 5 ? 19 : 0; };
check(own(object, 3) === 17 && integer(4) === 18 && finite(5) === 19, "patched predicates");
