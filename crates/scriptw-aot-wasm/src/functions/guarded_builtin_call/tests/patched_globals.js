// Run this fixture through the Wasm CLI as well as the emission regression.
function callAll(value) {
    return [JSON.stringify(value), JSON.parse(value), String(value)];
}
function otherArities(value, args) {
    return [JSON.stringify(value, null), JSON.parse(value, null),
            String(), new String(value), String(...args)];
}
function tail(value) { "use strict"; return JSON.stringify(value); }
function respond(value) { return { body: JSON.stringify(value) }; }
function decode(value) { return decodeURIComponent(value.split("+").join(" ")); }
function escapeHtml(value) { return String(value).split("&").join("&amp;"); }
function parseBody(request) { return JSON.parse(request.body); }
function numberString(value) { return [String(value)][0]; }

if (escapeHtml(Symbol("x")) !== "Symbol(x)" || escapeHtml(Symbol()) !== "Symbol()")
    throw "Symbol descriptive string";
// Exercise cold and warm cache hits, both boundaries of the u32 digit
// loop, and the general formatter through the dynamic String call.
const numericInputs = [-0, 0, 1, 9, 10, 31, 32, 99, 100, 127, 128, 2147483647,
                       2147483648, 4294967295, 4294967296, -1, 1.5, NaN, Infinity, -Infinity];
const spellings = ["0", "0", "1", "9", "10", "31", "32", "99", "100", "127", "128",
                   "2147483647", "2147483648", "4294967295", "4294967296", "-1", "1.5",
                   "NaN", "Infinity", "-Infinity"];
for (let pass = 0; pass < 2; ++pass) {
    for (let i = 0; i < numericInputs.length; ++i) {
        if (numberString(numericInputs[i]) !== spellings[i] ||
            ("n" + numericInputs[i]) !== ("n" + spellings[i])) throw "number string " + i;
    }
}
if (respond({toJSON() { return 7; }}).body !== "7" || parseBody({body: "1"}) !== 1)
    throw "native JSON";

const replacements = {
    stringify(x) { return this === replacements && x === "1" ? "patched" : "wrong"; },
    parse(x) { return { patched: this === replacements && x === "1" }; }
};
globalThis.JSON = replacements;
globalThis.String = () => "patched&";
globalThis.decodeURIComponent = x => "patched:" + x;
const result = callAll("1");
if (result[0] !== "patched" || !result[1].patched || result[2] !== "patched&")
    throw "patched global";
if (respond("1").body !== "patched" || !parseBody({body: "1"}).patched ||
    escapeHtml(3) !== "patched&amp;" || decode("a+b") !== "patched:a b")
    throw "patched function";

let reads = 0;
const receiver = {
    get parse() {
        reads++;
        return function (v) { return this === receiver && v === 42; };
    }
};
function replace() {
    Object.defineProperty(receiver, "parse", { value() { throw "second lookup"; } });
    return 42;
}
if (![receiver.parse(replace())][0] || reads !== 1) throw "saved call reference";

function makeMap() { return new Map(); }
if (makeMap().size !== 0) throw "empty Map";
let mapReads = 0;
function Replacement() {
    if (new.target !== Replacement || arguments.length !== 0) throw "Map construction";
    return { replacement: true };
}
Object.defineProperty(globalThis, "Map", {
    configurable: true,
    get() { ++mapReads; return Replacement; }
});
if (!makeMap().replacement || mapReads !== 1) throw "live Map binding";

function middleware() {
    const buckets = new Map();
    function handle(now) { return [buckets, Math.floor(now / 60000)]; }
    return handle;
}
const handle = middleware();
globalThis.Math = { floor(n) { return n + 4; } };
const pair = handle(90000);
if (!pair[0].replacement || pair[1] !== 5.5 || mapReads !== 2)
    throw "nested middleware bindings";
