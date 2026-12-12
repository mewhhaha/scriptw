use scriptw_engine::{
    CompileOptions, Engine, ExecutionBackend, HostOutputEvent, HostSurfacePolicy,
    ObservedCompletion, RealmBuilder, RunOptions,
};

fn run(source: &str, expected: &str) {
    scriptw_engine::configure_compilation_jobs(1).unwrap();
    let outcome = Engine::new(RealmBuilder::new().build())
        .observe_module(
            source,
            CompileOptions {
                host_surface_policy: HostSurfacePolicy::Test262,
                ..CompileOptions::default()
            },
            RunOptions {
                backend: ExecutionBackend::WasmAot,
                timeout_ms: Some(30_000),
                ..RunOptions::default()
            },
        )
        .unwrap();
    assert!(
        matches!(outcome.completion, ObservedCompletion::Normal(_)),
        "{:?}",
        outcome.completion
    );
    assert_eq!(
        outcome.output_events,
        [HostOutputEvent::PrintLine(expected.into())]
    );
}

#[test]
fn record_constructors_preserve_values_defaults_and_ordered_setter_fallback() {
    run(
        r#"
const empty = Object.freeze(Object.create(null));
function Packet(id, token, amount, sign, key, seq, tail) {
    this.id = id;
    this.token = token;
    this.amount = amount;
    this.sign = sign;
    this.key = key;
    this.seq = seq;
    this.tail = tail;
    this.owner = this;
}
function State(packet, ready = false, code = 200, label = 'ok', next = null) {
    this.packet = packet;
    this.ready = ready;
    this.code = code;
    this.label = label;
    this.next = next;
    this.owner = this;
}
Packet.prototype = State.prototype = empty;
const token = {}, key = Symbol('key');
const packet = new Packet('id', token, 1.25, -0, key, 19n);
const first = new State(packet);
const second = new State(packet, true, undefined, '', token);
gc();
if (packet.owner !== packet || packet.token !== token || packet.amount !== 1.25 ||
    !Object.is(packet.sign, -0) || packet.key !== key || packet.seq !== 19n ||
    !Object.hasOwn(packet, 'tail') || packet.tail !== undefined) throw 'payload';
if (first.packet !== packet || first.ready !== false || first.code !== 200 ||
    first.label !== 'ok' || first.next !== null || first.owner !== first ||
    second.ready !== true || second.code !== 200 || second.label !== '' ||
    second.next !== token) throw 'defaults';
let seen;
Packet.prototype = {set token(value) { seen = [this.id, value, Object.keys(this).join()]; gc(); }};
const changed = new Packet('next', token, NaN, -0, key, 23n, first);
if (seen[0] !== 'next' || seen[1] !== token || seen[2] !== 'id' ||
    Object.hasOwn(changed, 'token') || !Number.isNaN(changed.amount) ||
    changed.key !== key || changed.tail !== first) throw 'setter order';
let partial;
State.prototype = {set code(value) { partial = this; throw value; }};
try { new State(packet); throw 'missing setter'; }
catch (error) { if (error !== 200) throw error; }
if (partial.packet !== packet || partial.ready !== false ||
    Object.hasOwn(partial, 'label')) throw 'abrupt default';
function StrictPacket(v) {
    'use strict';
    this.a = v;
    this.b = v;
    this.c = v;
    this.d = v;
    this.e = v;
    this.f = v;
}
const writes = [];
const receiver = new Proxy({}, {
    set(target, name, value, self) {
        if (self !== receiver || value !== token) throw 'receiver';
        writes.push(name);
        return name !== 'd';
    }
});
try { StrictPacket.call(receiver, token); throw 'failed set'; }
catch (error) { if (!(error instanceof TypeError)) throw error; }
if (writes.join() !== 'a,b,c,d') throw 'strict assignment order';
print('records ok');
"#,
        "records ok",
    );
}

#[test]
fn inferred_record_reads_follow_live_shapes_receivers_and_parameter_reassignment() {
    run(
        r#"
function Frame(code, tail) {
    this.a = 1; this.frameCode = code; this.b = 2; this.c = 3;
    this.d = 4; this.e = 5; this.frameTail = tail;
}
Frame.prototype = Object.freeze(Object.create(null));
function read(frame, next) {
    if (frame.a !== 1 || frame.d !== 4) throw 'other fields';
    const first = frame.frameCode;
    if (next) frame = next;
    return first + ':' + frame.frameCode + ':' + frame.frameTail;
}
const item = new Frame('a', 'z'), alias = item;
if (read(item) !== 'a:a:z') throw 'initial shape';
item.frameCode = 'b';
alias.frameTail = 'y';
gc();
if (read(item) !== 'b:b:y') throw 'own writes';
const other = {frameTail:'w', a:1, b:2, c:3, d:4, e:5, frameCode:'c'};
if (read(item, other) !== 'b:c:w' || read(other) !== 'c:c:w') throw 'slot order';
let hits = 0;
Object.defineProperty(alias, 'frameCode', {configurable:true, get() {
    if (this !== item) throw 'getter receiver';
    gc();
    return ++hits;
}});
if (read(item) !== '1:2:y') throw 'accessor';
delete alias.frameCode;
Object.setPrototypeOf(item, {get frameCode() { return this.frameTail; }});
if (read(item) !== 'y:y:y') throw 'inherited field';
const proxy = new Proxy(other, {get(target, key, receiver) {
    if (receiver !== proxy) throw 'proxy receiver';
    return key === 'frameCode' ? ++hits : target[key];
}});
if (read(proxy) !== '3:4:w') throw 'proxy read';
print('record reads ok');
"#,
        "record reads ok",
    );
}

#[test]
fn local_literal_reads_keep_initializer_order_branches_and_escape_effects() {
    run(
        r#"
let order = '';
function mark(key, value) { order += key; return value; }
function choose(value, left) {
    const pair = {a:mark('a', value), b:mark('b', -0), unused:mark('c', 0)};
    mark('d', 0);
    gc();
    if (left) return pair.a;
    return pair.b;
}
const token = {};
if (choose(token, true) !== token || !Object.is(choose(token, false), -0) ||
    order !== 'abcdabcd') throw 'initializer order';
function escape(replace) {
    const pair = {a:1, b:2};
    const before = pair.a;
    replace(pair);
    return before + pair.a + pair.b;
}
if (escape(pair => { pair.a = 4; delete pair.b; Object.setPrototypeOf(pair, {b:8}); }) !== 13)
    throw 'escaped fields';
function capture() {
    const pair = {a:1, b:2};
    const read = () => pair.a;
    pair.a = pair.b;
    return read;
}
if (capture()() !== 2) throw 'captured field';
print('local literals ok');
"#,
        "local literals ok",
    );
}

#[test]
fn packed_calls_keep_saved_arguments_and_pending_returns_or_throws_through_gc() {
    run(
        r#"
let order, stopped = Symbol('stopped');
function choose(value, selected = value) { return selected; }
function deliver(packet, mode, original, missing) {
    order += 'd';
    const local = packet.value;
    if (!Object.is(local, original) || missing !== undefined) throw 'wrong arguments';
    if (mode === 'throw') throw packet;
    const result = choose(local, missing);
    return result;
}
function forward(target, input, mode) {
    let captured = {value: input};
    function first() { order += 'a'; return captured; }
    function next() {
        order += 'b';
        // Only the pending call still holds the packet when collection runs.
        captured = target = null;
        gc();
        if (mode === 'stop') throw stopped;
        return mode;
    }
    try {
        const result = target(first(), next(), (order += 'c', input));
        return result;
    } finally { order += 'f'; gc(); }
}
for (const value of [undefined, null, false, -0, NaN, 1.25, 1073741824, -Infinity, 19n, 'λ', stopped, {}]) {
    order = '';
    if (!Object.is(forward(deliver, value), value) || order !== 'abcdf') throw 'return order';
}
order = '';
try { forward(deliver, -0, 'throw'); throw 'missing throw'; }
catch (error) { if (!Object.is(error.value, -0) || order !== 'abcdf') throw error; }
order = '';
try { forward(deliver, 1, 'stop'); throw 'missing argument throw'; }
catch (error) { if (error !== stopped || order !== 'abf') throw error; }
let reads = 0, defaults = 0;
const fallback = {};
function read(packet) { reads++; return packet.value; }
function missing() { defaults++; gc(); return fallback; }
function take(value, collect = true) { if (collect) gc(); return value; }
function choosePacket(packet, flag) {
    return take(flag ? read(packet) ?? missing() : read(packet) || missing());
}
function pass(packet) { return read(packet) && take(packet, false); }
for (const value of [undefined, null, false, 0n, -0, NaN, "", 1.25, 1n, stopped, {}]) {
    const packet = {value};
    defaults = reads = 0;
    if (!Object.is(choosePacket(packet, true), value ?? fallback) ||
        !Object.is(choosePacket(packet, false), value || fallback) ||
        !Object.is(pass(packet), value && packet) ||
        reads !== 3 || defaults !== (value == null ? 2 : value ? 0 : 1)) throw 'packed choice';
}
print('packed calls ok');
"#,
        "packed calls ok",
    );
}

#[test]
fn repeated_property_checks_distinguish_numeric_zero_and_preserve_getters() {
    run(
        r#"
let reads = 0;
const getter = { get flag() { reads++; return -0; } };
function count(rows) {
    let zeros = 0;
    for (const row of rows) if (row.flag === 0) zeros++;
    return zeros;
}
const rows = [0, -0, NaN, 0n, false, null, '', 0.25, 1, 1073741824].map(flag => ({flag}));
rows.push(getter, 'primitive', getter);
if (count(rows) !== 4 || reads !== 2) throw 'wrong zero count';
try { count([rows[0], null]); throw 'missing throw'; }
catch (e) { if (!(e instanceof TypeError)) throw e; }
print('zero checks ok');
"#,
        "zero checks ok",
    );
}

#[test]
fn packed_method_calls_preserve_the_receiver_and_getter_result_across_argument_effects() {
    run(
        r#"
let current, order, mode;
const stopped = {};
function base() { order += 'r'; return current; }
function replace() {
    order += 'a';
    Object.defineProperty(current, 'run', {value() { throw 'replacement'; }});
    current = null;
    gc();
    if (mode === 'argument') throw stopped;
    return -0;
}
function second() { order += 'b'; return stopped; }
function take(result) { order += 't'; return result; }
function invoke() { return take(base().run(replace(), second())); }
for (const kind of ['ordinary', 'proxy', 'getter', 'argument', 'method', 'invalid']) {
    mode = kind;
    order = '';
    current = {get run() {
        order += 'g';
        if (this !== current) throw 'getter receiver';
        if (mode === 'getter') throw stopped;
        if (mode === 'invalid') return null;
        const receiver = this;
        function call(value, token) {
            order += 'm';
            if (this !== receiver || token !== stopped) throw 'lost method operands';
            if (mode === 'method') throw stopped;
            return value;
        }
        return mode === 'proxy' ? new Proxy(call, {apply(fn, self, args) {
            order += 'p';
            gc();
            return Reflect.apply(fn, self, args);
        }}) : call;
    }};
    let result, error;
    try { result = invoke(); } catch (e) { error = e; }
    if (mode === 'ordinary' || mode === 'proxy') {
        if (!Object.is(result, -0) || order !== (mode === 'proxy' ? 'rgabpmt' : 'rgabmt'))
            throw 'method order';
    } else if (mode === 'invalid') {
        if (!(error instanceof TypeError) || order !== 'rgab') throw 'callability check';
    } else if (error !== stopped || order !== (mode === 'getter' ? 'rg' : mode === 'argument' ? 'rga' : 'rgabm')) {
        throw 'abrupt method order';
    }
}
print('packed methods ok');
"#,
        "packed methods ok",
    );
}

#[test]
fn captured_regions_preserve_shared_cells_ordered_fallback_and_callable_replacement() {
    run(
        include_str!("../fixtures/captured_call_regions.js"),
        "captured call regions ok",
    );
}

#[test]
fn captured_regions_keep_foreign_realms_zero_trip_and_depth_fallback() {
    let source = r#"
var rows=[{x:1},{x:2},{x:3},{x:4}], step;
function make(start) { var tick=start; return function(row,index) { 'use strict'; tick=tick+1; return row.x+index+tick; }; }
step=make(0);
function run() { var sum=0; for(var i=0;i<16;i++)sum+=step(rows[i&3],i); return sum; }
var foreign=__scriptwCreateRealm();
var ForeignTypeError=foreign.evalScript('TypeError');
step=foreign.evalScript('(function(row,index){"use strict";return row.x+index;})');
if(run()!==160)throw new Error('foreign live callable');
rows[0]=null;
try{run();throw new Error('missing throw');}catch(error){if(!(error instanceof ForeignTypeError)||error instanceof TypeError)throw new Error('foreign realm');}
rows=[{x:1},{x:2},{x:3},{x:4}];
var observed=0;
step=new Proxy(function(row,index){return row.x+index;},{apply:function(target,receiver,args){observed++;return Reflect.apply(target,receiver,args);}});
function empty() {var sum=0;for(var i=16;i<16;i++)sum+=step(rows[i&3],i);return sum;}
if(empty()!==0||observed!==0)throw new Error('zero trip');
step=make(0);
function recurse(depth){if(depth===0)return run();return recurse(depth-1)+0;}
var overflow=false;
try{recurse(DEPTH_LIMIT);}catch(error){if(!(error instanceof RangeError))throw error;overflow=true;}
if(!overflow)throw new Error('source depth');
if(run()!==296)throw new Error('depth restored');
print('captured call boundaries ok');
"#;
    let limit = scriptw_engine::DEFAULT_MAX_SOURCE_CALL_DEPTH;
    run(
        &source.replace("DEPTH_LIMIT", &limit.to_string()),
        "captured call boundaries ok",
    );
}

#[test]
fn captured_call_domains_preserve_branches_snapshots_and_arbitrary_numbers() {
    for step in [
        "tick=row.x|0;var value=tick;value=(value+3)|0;return (value+tick)|0;",
        "var value=row.x|0;if(row.y<0)value=row.y>>>0;else value=row.y|0;tick=value;return (value+2147483648)|0;",
        "tick=row.x|0;if(row.y<0)tick=row.y;return (tick+1)|0;",
        "tick=row.x|0;var value=tick;tick=row.y;return (value+tick)|0;",
        "tick=row.x|0;var value=tick;if(row.y<0)value=row.y;tick=value;return value;",
    ] {
        run(
            &format!(
                r#"
var rows,step,readTick;
function prepare(x,y) {{
  rows=[{{x:x,y:y}},{{x:x,y:y}},{{x:x,y:y}},{{x:x,y:y}}];
  var tick=x;
  step=function(row) {{{step}}};
  readTick=function(){{return tick;}};
}}
function run() {{var sum=0;for(var i=0;i<32;i++)sum+=step(rows[i&3]);return sum;}}
var values=[-0,0,1.5,-1.5,2147483647,2147483648,4294967295,4294967296,9007199254740991,9007199254740992,NaN,Infinity,-Infinity];
for(var x of values) {{
  for(var y of values) {{
    prepare(x,y);
    var actual=run(),actualTick=readTick();
    prepare(x,y);
    step=new Proxy(step,{{}});
    var expected=run(),expectedTick=readTick();
    if(!Object.is(actual,expected)||!Object.is(actualTick,expectedTick))throw new Error('numeric call domain');
  }}
}}
print('captured call domains ok');
"#
            ),
            "captured call domains ok",
        );
    }
}

#[test]
fn captured_regions_answer_projected_arguments_from_passed_values() {
    run(
        include_str!("../fixtures/captured_call_arguments.js"),
        "captured call arguments ok",
    );
}

#[test]
fn bound_intrinsic_calls_keep_the_captured_callable_and_the_throwing_realm() {
    run(
        r#"
var foreign = __scriptwCreateRealm();
var foreignCall = foreign.evalScript("Function.prototype.call");
var foreignError = foreign.evalScript("TypeError");
var inner = foreignCall.bind(foreignCall);
var wrong = foreignCall.bind(42);
var middle = Function.prototype.call.bind(foreignCall);
var good = true;
for (var invoke of [() => inner(42, null), () => wrong(1), () => middle(null)]) {
    try { invoke(); good = false; } catch (e) {
        good = good && e instanceof foreignError && !(e instanceof TypeError);
    }
}
function receiver(a,b) { "use strict"; return this === 17 && a === 3 && b === 5 && arguments.length === 2; }
var saved = Function.prototype.call.bind(receiver);
var savedCall = Function.prototype.call;
var savedBind = Function.prototype.bind;
Function.prototype.call = () => false;
Function.prototype.bind = () => false;
good = good && saved(17,3,5) && inner(receiver,17,3,5);
Function.prototype.call = savedCall;
Function.prototype.bind = savedBind;
var seen = 0;
var wrapped = new Proxy(receiver,{apply(f,t,a) {seen++; return Reflect.apply(f,t,a); }});
good = good && inner(wrapped,17,3,5) && seen === 1;
if (!good) throw new Error('bound call forwarding');
print('bound call forwarding ok');
"#,
        "bound call forwarding ok",
    );
}

#[test]
fn packed_property_conditions_preserve_getters_throws_and_boolean_coercion() {
    run(
        r#"
let hits = 0, current;
const marker = {};
const leaf = { get flag() { hits++; if (current === marker) throw marker; return current; } };
const root = { get nested() { hits++; return leaf; } };
function read() { return root.nested.flag; }
function test() { return root.nested.flag ? 1 : 0; }
for (const value of [undefined, null, false, 0, -0, NaN, 0n, "", true, 1, -2.5, 1n, "x", "λ", {}, Symbol(), () => 1]) {
    current = value;
    hits = 0;
    if (test() !== Number(Boolean(value)) || !Object.is(read(), value) || hits !== 4)
        throw 'wrong property or truthiness';
}
current = marker;
hits = 0;
try { test(); throw 'missing throw'; }
catch (error) { if (error !== marker || hits !== 2) throw error; }
print('nested conditions ok');
"#,
        "nested conditions ok",
    );
}
