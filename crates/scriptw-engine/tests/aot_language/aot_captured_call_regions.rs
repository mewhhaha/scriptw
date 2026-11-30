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
fn captured_regions_preserve_shared_cells_ordered_fallback_and_callable_replacement() {
    run(
        include_str!("../fixtures/captured_call_regions.js"),
        "captured call regions ok",
    );
}

#[test]
fn captured_regions_keep_foreign_realms_zero_trip_and_depth_fallback() {
    run(
        r#"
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
try{recurse(200);}catch(error){if(!(error instanceof RangeError))throw error;overflow=true;}
if(!overflow)throw new Error('source depth');
if(run()!==296)throw new Error('depth restored');
print('captured call boundaries ok');
"#,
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
