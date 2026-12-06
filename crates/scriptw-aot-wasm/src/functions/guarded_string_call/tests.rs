use std::collections::BTreeMap;

use scriptw_front::{parse, ParseOptions};
use scriptw_ir::lower;
use wasmparser::{KnownCustom, Name, Operator, Parser, Payload, TypeRef, Validator, WasmFeatures};

use crate::{emit_with_intl_profile, PromiseRejectionPolicy, RUNTIME_IMPORT_NAMESPACE};

const CALLS: &str = r#"
function pushOne(a, item) { const result = a.push(item()); return result; }
function endsOne(s, search) { const result = s.endsWith(search); return result; }
function indexOne(s, search) { const result = s.indexOf(search); return result; }
function splitOne(s, separator) { const result = s.split(separator); return result; }
function sliceOne(s, from) { const result = s.slice(from); return result; }
function sliceTwo(s, from, to) { const result = s.slice(from, to); return result; }
function arraySliceTwo(value, end) { const result = [value].slice(0, end); return result; }
function trimZero(s) { const result = s.trim(); return result; }
function lowerZero(s) { const result = s.toLowerCase(); return result; }
function spreadPush(a, args) { const result = a.push(...args); return result; }

function expect(actual, expected) {
    if (actual !== expected) throw new Error("guarded call result");
}
const a = [1];
expect(pushOne(a, () => 2), 2);
expect(a[1], 2);
expect(pushOne(a, () => { a.length = 0; return 3; }), 1);
expect(a[0], 3);
const prototype = Object.create(Array.prototype);
let seen;
Object.defineProperty(prototype, "1", {set(value) { seen = value; }});
Object.setPrototypeOf(a, prototype);
expect(pushOne(a, () => 9), 2);
expect(seen, 9);
expect(Object.prototype.hasOwnProperty.call(a, "1"), false);

const arrayLike = {length: 0, push: Array.prototype.push};
expect(pushOne(arrayLike, () => 3), 1);
expect(arrayLike[0], 3);
let order = "";
const custom = { get push() {
    order += "get";
    return function(value) {
        expect(this, custom);
        order += "call";
        return value;
    };
}};
expect(pushOne(custom, () => { order += "arg"; return 4; }), 4);
expect(order, "getargcall");
const saved = [];
expect(pushOne(saved, () => { saved.push = () => -1; return 5; }), 1);
expect(saved[0], 5);
let denied = false;
try { pushOne(Object.preventExtensions([]), () => 0); }
catch (error) { denied = error instanceof TypeError; }
expect(denied, true);

expect(indexOne("a=b", "="), 1);
expect(indexOne("a=b", "!"), -1);
expect(indexOne("a=b", ""), 0);
expect(indexOne("a=b", "=b"), 1);
expect(indexOne(["="], "="), 0);
expect(indexOne("a=b", {toString() { return "="; }}), 1);
expect(endsOne("a/", "/"), true);
expect(endsOne("", "/"), false);
expect(endsOne("a", ""), true);
expect(endsOne("a😀", "😀"), true);
expect(endsOne("a😀", "\ude00"), true);
expect(endsOne("a/", {toString() { return "/"; }}), true);
const originalEndsWith = String.prototype.endsWith;
String.prototype.endsWith = function(suffix) { return this.length + suffix; };
expect(endsOne("a/", 3), 5);
String.prototype.endsWith = originalEndsWith;
expect(splitOne("a/b/c", "/").join("|"), "a|b|c");
expect(splitOne("", "/").join("|"), "");
expect(splitOne("", "/").length, 1);
expect(splitOne("abc", "/").join("|"), "abc");
expect(splitOne("/a/", "/").join("|"), "|a|");
expect(splitOne("//", "/").join("|"), "||");
expect(splitOne("a😀b", "\ud83d")[1].charCodeAt(0), 0xde00);
expect(splitOne("a😀b", "😀").join("|"), "a|b");
expect(splitOne("ab", "").join("|"), "a|b");
expect(splitOne("a/b", undefined).join("|"), "a/b");
expect(splitOne("a/b", /\/+/).join("|"), "a|b");
expect(splitOne("a/b", { [Symbol.split]() { return ["custom"]; } })[0], "custom");
Object.defineProperty(String.prototype, Symbol.split, {
    configurable: true,
    value() { return ["string-proto"]; },
});
expect(splitOne("a/b", "/")[0], "string-proto");
delete String.prototype[Symbol.split];
Object.defineProperty(Object.prototype, Symbol.split, {
    configurable: true,
    value() { return ["object-proto"]; },
});
expect(splitOne("a/b", "/")[0], "object-proto");
delete Object.prototype[Symbol.split];
const originalSplit = String.prototype.split;
String.prototype.split = function(sep) { return [this, sep]; };
expect(splitOne("a/b", "/").join("|"), "a/b|/");
String.prototype.split = originalSplit;
expect(splitOne({ toString() { return "a/b"; }, split: String.prototype.split }, "/").join("|"), "a|b");
expect(sliceOne("abcd", -3), "bcd");
expect(sliceOne("abcd", -1e20), "abcd");
expect(sliceOne("abcd", 1.9), "bcd");
expect(sliceTwo("abcd", 1, undefined), "bcd");
expect(sliceTwo("abcd", 1, Infinity), "bcd");
expect(sliceTwo("abcd", 3, 1), "");
expect(sliceTwo("😀!", 0, 1).charCodeAt(0), 0xd83d);
expect(sliceTwo([1, 2, 3], 1, 2)[0], 2);
expect(arraySliceTwo(9, 1)[0], 9);
expect(trimZero("unchanged"), "unchanged");
expect(trimZero("  a\t"), "a");
expect(trimZero("\u00a0a\ufeff"), "a");
expect(lowerZero("aB!_Z"), "ab!_z");
expect(lowerZero("CAFÉ"), "café");
expect(lowerZero({toString() { return "CAFÉ"; }, toLowerCase: String.prototype.toLowerCase}), "café");
expect(spreadPush([], [1]), 1);
"#;

#[derive(Default)]
struct Module<'a> {
    names: BTreeMap<u32, String>,
    imports: BTreeMap<String, u32>,
    exports: BTreeMap<u32, String>,
    bodies: BTreeMap<u32, Vec<Operator<'a>>>,
}

impl<'a> Module<'a> {
    fn read(bytes: &'a [u8]) -> Self {
        Validator::new_with_features(WasmFeatures::all())
            .validate_all(bytes)
            .expect("guarded call module validates");
        let mut module = Self::default();
        let mut function = 0;
        for payload in crate::runtime_identity::wasm_parser_with_compact_imports().parse_all(bytes)
        {
            match payload.unwrap() {
                Payload::ImportSection(section) => {
                    for import in section.into_imports() {
                        let import = import.unwrap();
                        if matches!(import.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
                            if import.module == RUNTIME_IMPORT_NAMESPACE {
                                module.imports.insert(import.name.into(), function);
                            }
                            function += 1;
                        }
                    }
                }
                Payload::ExportSection(section) => {
                    for export in section {
                        let export = export.unwrap();
                        if matches!(export.kind, wasmparser::ExternalKind::Func) {
                            module.exports.insert(export.index, export.name.into());
                        }
                    }
                }
                Payload::CodeSectionEntry(body) => {
                    module.bodies.insert(
                        function,
                        body.get_operators_reader()
                            .unwrap()
                            .into_iter()
                            .map(Result::unwrap)
                            .collect(),
                    );
                    function += 1;
                }
                Payload::CustomSection(section) => {
                    if let KnownCustom::Name(subsections) = section.as_known() {
                        for subsection in subsections {
                            if let Name::Function(map) = subsection.unwrap() {
                                for name in map {
                                    let name = name.unwrap();
                                    module.names.insert(name.index, name.name.into());
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        module
    }

    fn helper(&self, name: &str) -> u32 {
        let exact = format!("helper::{name}");
        self.names
            .iter()
            .find_map(|(&index, name)| (name == &exact).then_some(index))
            .unwrap()
    }

    fn source(&self, name: &str) -> &[Operator<'a>] {
        let prefix = format!("js::{name}#");
        let (index, _) = self
            .names
            .iter()
            .find(|(_, name)| {
                name.starts_with(prefix.as_str()) && !name.ends_with("$builtin-fallback")
            })
            .unwrap();
        &self.bodies[index]
    }
}

fn calls(body: &[Operator<'_>], index: u32) -> usize {
    body.iter()
        .filter(|op| {
            matches!(
                op,
                Operator::Call { function_index } | Operator::ReturnCall { function_index }
                    if *function_index == index
            )
        })
        .count()
}

#[test]
fn guarded_fixed_calls_keep_native_guards_and_fallback_in_runtime() {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let artifact = emit_with_intl_profile(
                &lower(&parse(CALLS, ParseOptions::script()).unwrap()),
                PromiseRejectionPolicy::Ignore,
                &scriptw_intl::IntlCompilationProfile::Minimal,
            )
            .unwrap();
            let runtime = Module::read(artifact.runtime().unwrap().bytes());
            let program = Module::read(&artifact.bytes);
            for (source, helper, fallback) in [
                ("pushOne", "array_guarded_push1", "local_call_1"),
                ("indexOne", "string_guarded_index_of1", "local_call_1"),
                ("endsOne", "string_guarded_ends_with1", "local_call_1"),
                ("splitOne", "string_guarded_split1", "local_call_1"),
                ("sliceOne", "string_guarded_slice1", "local_call_1"),
                ("sliceTwo", "string_guarded_slice2", "local_call_2"),
                ("trimZero", "string_guarded_trim0", "local_call_0"),
                ("lowerZero", "string_guarded_to_lower_case0", "local_call_0"),
            ] {
                let helper = runtime.helper(helper);
                let fallback = runtime.helper(fallback);
                let program_body = program.source(source);
                let runtime_body = &runtime.bodies[&helper];

                assert_eq!(
                    calls(program_body, program.imports[&runtime.exports[&helper]]),
                    1,
                    "{source}"
                );
                assert!(
                    runtime_body.iter().any(|op| matches!(op, Operator::RefEq)),
                    "{source} checks the actual native callable's defining Realm in R"
                );
                assert!(
                    runtime_body.iter().any(|op| matches!(op,
                    Operator::ReturnCall { function_index } if *function_index == fallback)),
                    "{source} delegates its saved operands on a miss"
                );
            }

            let push = runtime.helper("array_guarded_push1");
            assert_eq!(
                calls(&runtime.bodies[&push], runtime.helper("array_packed_push1")),
                1
            );
            assert_eq!(
                calls(
                    program.source("spreadPush"),
                    program.imports[&runtime.exports[&push]]
                ),
                0
            );
            let search = &runtime.bodies[&runtime.helper("string_guarded_index_of1")];
            assert!(calls(search, runtime.helper("code_unit_find")) >= 1);
            let slice_helper = runtime.helper("string_guarded_slice2");
            assert_eq!(
                calls(
                    program.source("arraySliceTwo"),
                    program.imports[&runtime.exports[&slice_helper]]
                ),
                0,
                "an Array-only receiver does not nominate the String slice guard"
            );
            let slice = &runtime.bodies[&slice_helper];
            assert!(
                slice
                    .iter()
                    .take_while(|op| !matches!(op, Operator::RefEq))
                    .any(|op| matches!(op, Operator::BrIf { .. })),
                "the receiver can decline before the native Realm guard"
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
