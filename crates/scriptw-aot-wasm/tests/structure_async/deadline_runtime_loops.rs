use std::collections::BTreeMap;

use wasmparser::{FunctionBody, KnownCustom, Name, Operator, Parser, Payload, TypeRef};

#[derive(Clone, Copy, Debug, Default)]
struct LoopEffects {
    gc: bool,
    gc_access: bool,
    memory: bool,
    call: bool,
}

impl LoopEffects {
    fn include(&mut self, other: Self) {
        self.gc |= other.gc;
        self.gc_access |= other.gc_access;
        self.memory |= other.memory;
        self.call |= other.call;
    }

    fn class(self) -> LoopClass {
        if self.gc {
            LoopClass::GcHeap
        } else if self.memory {
            LoopClass::LinearMemory
        } else if self.call {
            LoopClass::Call
        } else {
            LoopClass::PureScalar
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum LoopClass {
    GcHeap,
    LinearMemory,
    Call,
    PureScalar,
}

fn operator_effects(op: &Operator<'_>) -> LoopEffects {
    // All indexed loads, stores and memory atomics carry a MemArg,
    // including the SIMD lane forms. The remaining memory ops are explicit.
    macro_rules! memory_argument {
        () => { false };
        (memarg $($rest:ident)*) => { true };
        ($other:ident $($rest:ident)*) => { memory_argument!($($rest)*) };
    }
    macro_rules! effects {
        ($( @$proposal:ident $op:ident $({ $($arg:ident: $argty:ty),* })?
            => $visit:ident ($($ann:tt)*))*) => {
            match op {
                $(Operator::$op $({ $($arg: _),* })? => {
                    const GC_ACCESS: bool = matches!(stringify!($op).as_bytes(),
                        [b'S', b't', b'r', b'u', b'c', b't', ..] | [b'A', b'r', b'r', b'a', b'y', ..]);
                    LoopEffects {
                        gc: GC_ACCESS || effects!(@gc $proposal),
                        gc_access: GC_ACCESS,
                        memory: effects!(@memory $op) || memory_argument!($($($arg)*)?),
                        call: effects!(@call $op),
                    }
                })*
                _ => panic!("unclassified Wasm operator: {op:?}"),
            }
        };
        (@gc gc) => { true };
        (@gc custom_descriptors) => { true };
        (@gc $other:ident) => { false };
        (@memory MemorySize) => { true };
        (@memory MemoryGrow) => { true };
        (@memory MemoryCopy) => { true };
        (@memory MemoryFill) => { true };
        (@memory MemoryInit) => { true };
        (@memory MemoryDiscard) => { true };
        (@memory $other:ident) => { false };
        (@call Call) => { true };
        (@call CallIndirect) => { true };
        (@call CallRef) => { true };
        (@call ReturnCall) => { true };
        (@call ReturnCallIndirect) => { true };
        (@call ReturnCallRef) => { true };
        (@call $other:ident) => { false };
    }
    wasmparser::for_each_operator!(effects)
}

#[derive(Default)]
struct Frame {
    effects: LoopEffects,
    loop_offset: Option<usize>,
    poll: bool,
    conditional: bool,
    has_conditional_exit: bool,
    writes_local: bool,
}

struct WasmLoop {
    offset: usize,
    effects: LoopEffects,
    poll: bool,
    has_conditional_exit: bool,
    writes_local: bool,
}

fn function_loops(body: &FunctionBody<'_>, poll_address: Option<i32>) -> Vec<WasmLoop> {
    let mut frames = vec![Frame::default()];
    let mut loops = Vec::new();
    let mut reader = body.get_operators_reader().expect("function body opens");
    while !reader.eof() {
        let offset = reader.original_position();
        let op = reader.read().expect("operator decodes");
        frames
            .last_mut()
            .expect("operator inside function")
            .effects
            .include(operator_effects(&op));
        match op {
            Operator::Loop { .. } => frames.push(Frame {
                loop_offset: Some(offset),
                poll: poll_address
                    .is_some_and(|address| starts_with_deadline_poll(reader.clone(), address)),
                ..Frame::default()
            }),
            Operator::Block { .. }
            | Operator::If { .. }
            | Operator::TryTable { .. }
            | Operator::Try { .. } => frames.push(Frame {
                conditional: matches!(op, Operator::If { .. }),
                ..Frame::default()
            }),
            Operator::BrIf { relative_depth } => {
                mark_conditional_exit(&mut frames, relative_depth as usize, true);
            }
            Operator::Br { relative_depth } => {
                mark_conditional_exit(&mut frames, relative_depth as usize, false);
            }
            Operator::Return => {
                let function_depth = frames.len() - 1;
                mark_conditional_exit(&mut frames, function_depth, false);
            }
            Operator::LocalSet { .. } | Operator::LocalTee { .. } => {
                frames
                    .last_mut()
                    .expect("local write inside function")
                    .writes_local = true;
            }
            Operator::End | Operator::Delegate { .. } => {
                let frame = frames.pop().expect("structured control frame");
                if let Some(offset) = frame.loop_offset {
                    loops.push(WasmLoop {
                        offset,
                        effects: frame.effects,
                        poll: frame.poll,
                        has_conditional_exit: frame.has_conditional_exit,
                        writes_local: frame.writes_local,
                    });
                }
                // A nested body is part of every enclosing loop's body. A
                // nested loop's header poll does not poll its outer loop.
                if let Some(parent) = frames.last_mut() {
                    parent.effects.include(frame.effects);
                    if frame.loop_offset.is_none() {
                        parent.writes_local |= frame.writes_local;
                    }
                }
            }
            _ => {}
        }
    }
    assert!(frames.is_empty(), "every control frame has a matching end");
    loops
}

fn mark_conditional_exit(frames: &mut [Frame], target_depth: usize, mut conditional: bool) {
    for (depth, frame) in frames.iter_mut().rev().enumerate() {
        if frame.loop_offset.is_some() {
            // A conditional back edge can fall through. An unconditional
            // branch must leave the loop through an enclosing label.
            frame.has_conditional_exit |= (target_depth == depth && conditional && depth == 0)
                || (target_depth > depth && conditional);
            break;
        }
        conditional |= frame.conditional;
    }
}

fn deadline_poll_address() -> i32 {
    // The emitter keeps the reserved address private to the crate.
    include_str!("../../src/heap.rs")
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("pub(crate) const DEADLINE_POLL_ADDRESS: u32 = ")
        })
        .and_then(|value| value.strip_suffix(';'))
        .expect("deadline poll address is declared")
        .parse()
        .expect("deadline poll address is a literal")
}

fn starts_with_deadline_poll(mut reader: wasmparser::OperatorsReader<'_>, address: i32) -> bool {
    matches!(reader.read(), Ok(Operator::I32Const { value }) if value == address)
        && matches!(reader.read(), Ok(Operator::I32Const { value: 0 }))
        && matches!(reader.read(), Ok(Operator::I32Store8 { memarg }) if memarg.memory == 0 && memarg.offset == 0)
}

fn module_loops(bytes: &[u8], poll_address: Option<i32>) -> BTreeMap<(u32, &str), Vec<WasmLoop>> {
    let mut names = BTreeMap::new();
    let mut bodies = BTreeMap::new();
    let mut next = 0;
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(
            wasmparser::WasmFeatures::default() | wasmparser::WasmFeatures::COMPACT_IMPORTS,
        );
        p
    })(Parser::new(0))
    .parse_all(bytes)
    {
        match payload.expect("module decodes") {
            Payload::ImportSection(imports) => {
                next += imports
                    .into_imports()
                    .filter(|import| {
                        matches!(
                            import.as_ref().expect("import decodes").ty,
                            TypeRef::Func(_) | TypeRef::FuncExact(_)
                        )
                    })
                    .count() as u32;
            }
            Payload::CodeSectionEntry(body) => {
                let loops = function_loops(&body, poll_address);
                if !loops.is_empty() {
                    bodies.insert(next, loops);
                }
                next += 1;
            }
            Payload::CustomSection(section) => {
                if let KnownCustom::Name(subsections) = section.as_known() {
                    for subsection in subsections {
                        if let Name::Function(map) = subsection.expect("name subsection decodes") {
                            for naming in map {
                                let naming = naming.expect("function name decodes");
                                names.insert(naming.index, naming.name);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    bodies
        .into_iter()
        .map(|(index, loops)| {
            let name = names
                .get(&index)
                .unwrap_or_else(|| panic!("loop in unnamed function {index}"));
            ((index, *name), loops)
        })
        .collect()
}

fn audited_scalar_owner(name: &str) -> bool {
    // Date/Temporal use fixed-width arithmetic and bounded calendar
    // searches. The other sites use numeric conversion, fixed-width
    // rounding, or arithmetic sizing before allocating backing storage.
    [
        "builtin::Date.",
        "builtin::Temporal.",
        "builtin::get Temporal.",
        "helper::temporal_",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
        || matches!(
            name,
            "builtin::Date"
                | "builtin::Object.create"
                | "builtin::Object.defineProperty"
                | "builtin::Object.defineProperties"
                | "builtin::Object.seal"
                | "builtin::Object.freeze"
                | "builtin::Object.prototype.__defineGetter__"
                | "builtin::Object.prototype.__defineSetter__"
                | "builtin::Reflect.defineProperty"
                | "builtin::Array Iterator.prototype.next"
                | "builtin::TypedArray.prototype.every"
                | "builtin::TypedArray.prototype.some"
                | "builtin::TypedArray.prototype.map"
                | "builtin::TypedArray.prototype.filter"
                | "builtin::TypedArray.prototype.slice"
                | "builtin::TypedArray.prototype.set"
                | "builtin::TypedArray.prototype.reverse"
                | "builtin::TypedArray.prototype.sort"
                | "builtin::TypedArray.prototype.toReversed"
                | "builtin::TypedArray.prototype.toSorted"
                | "builtin::TypedArray.prototype.with"
                | "builtin::DataView.prototype.getFloat16"
                | "builtin::Float64Array"
                | "builtin::Float32Array"
                | "builtin::Float16Array"
                | "builtin::Int32Array"
                | "builtin::Int16Array"
                | "builtin::Int8Array"
                | "builtin::Uint32Array"
                | "builtin::Uint16Array"
                | "builtin::Uint8Array"
                | "builtin::Uint8ClampedArray"
                | "builtin::BigInt64Array"
                | "builtin::BigUint64Array"
                | "builtin::BigInt.prototype.toString"
                | "builtin::Number"
                | "builtin::Number.prototype.toExponential"
                | "builtin::Number.prototype.toPrecision"
                | "builtin::Number.prototype.toString"
                | "builtin::Math.f16round"
                | "builtin::Intl.NumberFormat.prototype.formatToParts"
                | "builtin::Intl.NumberFormat.prototype.formatRange"
                | "builtin::Intl.NumberFormat.prototype.formatRangeToParts"
                | "builtin::Intl.NumberFormat Format Function"
                | "builtin::Intl.PluralRules.prototype.select"
                | "builtin::Intl.PluralRules.prototype.selectRange"
                | "builtin::JSON.rawJSON"
                | "builtin::JSON.parse"
                | "helper::array_indexed_publish"
                | "helper::compact_shape_index"
                | "helper::computed_property_write"
                | "helper::integer_decimal_string"
                | "helper::number_to_string"
                | "helper::value_to_string"
                | "helper::regexp_matcher"
                | "helper::ordinary_set"
                | "helper::bigint_arithmetic"
                | "helper::object_get_own_property"
        )
}

fn audit_runtime(bytes: &[u8]) {
    let mut totals = BTreeMap::new();
    let mut scalar_by_function = BTreeMap::new();
    let mut violations = Vec::new();
    for ((index, name), loops) in module_loops(bytes, None) {
        for loop_ in loops {
            let class = loop_.effects.class();
            *totals.entry(class).or_insert(0usize) += 1;
            if class == LoopClass::PureScalar {
                *scalar_by_function.entry((index, name)).or_insert(0usize) += 1;
                if !audited_scalar_owner(name) || !loop_.has_conditional_exit || !loop_.writes_local
                {
                    violations.push((
                        name,
                        index,
                        loop_.offset,
                        loop_.has_conditional_exit,
                        loop_.writes_local,
                    ));
                }
            }
        }
    }
    assert!(!totals.is_empty(), "R census is populated");
    assert!(
        violations.is_empty(),
        "review unpolled R loops (function, index, offset, conditional exit, updates a local): {violations:#x?}\n         loop totals: {totals:?}\n         pure scalar loops by (function index, name): {scalar_by_function:#?}"
    );
}

fn audit_program(bytes: &[u8]) {
    let functions = module_loops(bytes, Some(deadline_poll_address()));
    assert!(
        functions.iter().any(|((_, name), loops)| {
            name.starts_with("js::sumTo#")
                && loops
                    .iter()
                    .any(|loop_| loop_.poll && !loop_.effects.gc_access && !loop_.effects.call)
        }),
        "the fixture emits a polled scalar loop in P"
    );
    for ((_, name), loops) in functions {
        for loop_ in loops {
            assert!(
                loop_.poll || loop_.effects.gc_access,
                "{name} loop at Wasm offset {:#x} has no deadline poll or GC access",
                loop_.offset
            );
        }
    }
}

#[test]
fn linked_deadline_loops_preserve_interrupt_paths() {
    let source = "
        function sumTo(n) {
            let sum = 0;
            for (let i = 0; i < n; i++) sum += i;
            return sum;
        }
        sumTo(10);
    ";
    let parsed = scriptw_front::parse(source, scriptw_front::ParseOptions::script()).unwrap();
    let artifact = scriptw_aot_wasm::emit(&scriptw_ir::lower(&parsed)).expect("fixture emits");
    audit_runtime(artifact.runtime().expect("fixture links R").bytes());
    audit_program(&artifact.bytes);
}
