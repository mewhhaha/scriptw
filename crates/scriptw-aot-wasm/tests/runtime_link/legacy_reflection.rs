use super::linked_bodies::{linked_bodies, runtime_function_imports};
use scriptw_front::{parse, ParseOptions};

#[test]
fn only_reflective_source_bodies_call_the_shared_publication_and_restore_helpers() {
    let source = "
        function sloppy(next, value) { return next(value); }
        function strict(next, value) { 'use strict'; return next(value); }
        globalThis.entries = [sloppy, strict];
    ";
    let ir = scriptw_ir::lower(&parse(source, ParseOptions::script()).unwrap());
    let artifact = scriptw_aot_wasm::emit(&ir).unwrap();
    let bodies = linked_bodies(&artifact);
    let imports = runtime_function_imports(&artifact.bytes, artifact.runtime().unwrap().bytes());
    for (name, reflective) in [("js::sloppy#", true), ("js::strict#", false)] {
        let body = bodies
            .program
            .iter()
            .find(|b| b.name.starts_with(name))
            .unwrap();
        let calls = body.calls();
        for helper in [
            "helper::legacy_reflection_publish_caller",
            "helper::legacy_reflection_restore",
        ] {
            let target = bodies.unique(helper).index;
            assert_eq!(
                calls.iter().any(|i| imports.get(i) == Some(&target)),
                reflective,
                "{} calling {helper}",
                body.name
            );
        }
    }
}
