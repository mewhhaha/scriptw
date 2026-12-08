//! Closed masked row loops reuse scalar storage and retain the generic continuation.
use crate::{linked_bodies::module_bodies, property_read_plans::Module};
use scriptw_aot_wasm::{
    emit_with_rooted_snapshot, GcSnapshotField, GcSnapshotLayout, PromiseRejectionPolicy,
    RUNTIME_IMPORT_NAMESPACE,
};
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::lower;
use wasmparser::{HeapType, Operator, UnpackedIndex, Validator, WasmFeatures};

#[path = "../../src/functions/guarded_builtin_call/tests/linked_core_types.rs"]
mod linked_core_types;
pub(crate) use linked_core_types::assert_linked_core_types;

pub(super) fn loops<'a>(body: &'a [Operator<'a>]) -> Vec<&'a [Operator<'a>]> {
    let mut frames = Vec::new();
    let mut loops = Vec::new();
    for (index, op) in body.iter().enumerate() {
        match op {
            Operator::Loop { .. } => frames.push(Some(index)),
            Operator::Block { .. } | Operator::If { .. } | Operator::TryTable { .. } => {
                frames.push(None)
            }
            Operator::End => {
                if let Some(Some(start)) = frames.pop() {
                    loops.push(&body[start + 1..index]);
                }
            }
            _ => {}
        }
    }
    loops
}

pub(super) fn read_only(body: &[Operator<'_>]) -> bool {
    body.iter().all(|op| {
        !matches!(
            op,
            Operator::Call { .. }
                | Operator::CallRef { .. }
                | Operator::CallIndirect { .. }
                | Operator::ReturnCall { .. }
                | Operator::ReturnCallRef { .. }
                | Operator::ReturnCallIndirect { .. }
                | Operator::StructSet { .. }
                | Operator::ArraySet { .. }
                | Operator::GlobalSet { .. }
                | Operator::StructNew { .. }
                | Operator::StructNewDefault { .. }
                | Operator::ArrayNew { .. }
                | Operator::ArrayNewDefault { .. }
                | Operator::ArrayNewFixed { .. }
                | Operator::ArrayNewData { .. }
                | Operator::ArrayNewElem { .. }
        )
    })
}

#[test]
fn masked_rows_require_complete_private_effect_free_proofs_and_keep_real_fallbacks() {
    std::thread::Builder::new().name("scalar-masked-rows".into()).stack_size(64 * 1024 * 1024).spawn(|| {
        // One-period controls retain the live guarded-row path; the exact
        // repeated metadata source is covered by scalar_row_projection.
        let source = r#"
var rows, seed;
export function prepare(input) {
  seed = input;
  var targets = [{length: 1, name: 'Array'}, {length: 0, name: 'Map'},
    {length: 0, name: 'Set'}, {length: 7, name: 'Date'},
    {length: 1, name: 'Number'}, {length: 1, name: 'String'},
    {length: 1, name: 'Boolean'}, {length: 3, name: 'Uint8Array'}];
  rows = [];
  for (var i = 0; i < 64; i++) rows.push(targets[(input + i) & 7]);
}
export function run() {
  var sum = seed;
  for (var i = 0; i < 64; i++) {
    var row = rows[i & 63];
    sum += row.length + row.name.length;
  }
  print(sum);
}
export function setRows(value) { rows=value; }
export function captured(seed, unused, extra) {
    var sum=seed; for(var i=0;i<4;i++){var row=rows[i&3];sum+=row.width+row.label.length;} return [sum,i,row];
}
export function local(array, seed, extra) {
    var sum=seed; for(var i=2;i<4;i++){var row=array[i&3];sum+=row.width+row.label.length;} return [sum,i,row];
}
export function split(seed, unused, extra) {
    var sum=seed, row='before';
    try { for(var i=0;i<4;i++){var row=rows[i&3];sum+=row.width;sum+=row.label.length;} }
    catch(error) { return [sum,i,row,error]; }
    return [sum,i,row];
}
export function callback(array, seed, observe) {
    var sum=seed; for(var i=0;i<32;i++){var row=array[i&3];sum+=row.width+row.label.length;observe();} return sum;
}
export function mutation(array, seed, extra) {
    var sum=seed; for(var i=0;i<32;i++){var row=array[i&3];sum+=row.width+row.label.length;row.width=4;} return sum;
}
export function aliasEscape(array, seed, extra) {
    var sum=seed; for(var i=0;i<32;i++){var row=array[i&3];sum+=row.width+row.label.length;extra=row;} return extra;
}
export function capturedAlias(array, seed, extra) {
    var sum=seed; function read(){return row;} for(var i=0;i<32;i++){var row=array[i&3];sum+=row.width+row.label.length;} return read;
}
export function movingCounter(array, seed, extra) {
    var sum=seed; for(var i=0;i<32;i++){var row=array[i&3];sum+=row.width+row.label.length;i++;} return sum;
}
export function dynamicMask(array, seed, mask) {
    var sum=seed; for(var i=0;i<32;i++){var row=array[i&mask];sum+=row.width+row.label.length;} return sum;
}
export function reversedIndex(array, seed, extra) {
    var sum=seed; for(var i=0;i<32;i++){var row=array[3&i];sum+=row.width+row.label.length;} return sum;
}
export function zeroTrip(array, seed, extra) {
    var sum=seed; for(var i=32;i<32;i++){var row=array[i&3];sum+=row.width+row.label.length;} return sum;
}
export function lexicalRow(array, seed, extra) {
    var sum=seed; for(var i=0;i<32;i++){let row=array[i&3];sum+=row.width+row.label.length;} return sum;
}
export function prefixEffect(array, seed, extra) {
    var sum=seed; for(var i=0;i<32;i++){sum++;var row=array[i&3];sum+=row.width+row.label.length;} return sum;
}
export function dynamicTrip(array, seed, limit) {
    var sum=seed; for(var i=0;i<limit;i++){var row=array[i&3];sum+=row.width+row.label.length;} return sum;
}
"#;
        let parsed=parse(source, ParseOptions::module()).unwrap();
        let ir=lower(&parsed);
        assert!(ir.is_wasm_supported(), "{:?}",ir.diagnostics);
        let artifact=emit_with_rooted_snapshot(&ir,PromiseRejectionPolicy::Ignore,&scriptw_intl::IntlCompilationProfile::Minimal).unwrap();
        for bytes in [artifact.bytes.as_slice(), artifact.runtime().unwrap().bytes()] {
            Validator::new_with_features(WasmFeatures::all()).validate_all(bytes).unwrap();
        }
        let module=Module::read(&artifact.bytes,true);
        let runtime_bytes=artifact.runtime().unwrap().bytes();
        let runtime=Module::read(runtime_bytes,false);
        // Authenticate R's GC witness indices before using them on P's instructions.
        assert_linked_core_types(&artifact.bytes, runtime_bytes);
        let object=runtime.witness_type(GcSnapshotLayout::Object);
        let inline_shape=GcSnapshotField::ObjectInlineShape.index();
        let values=runtime.witness_type(GcSnapshotLayout::ArrayValues);
        let string=runtime.witness_type(GcSnapshotLayout::String);
        let bodies=module_bodies(&artifact.bytes);
        for (name, expected, mask) in [
            ("run",1,63),("captured",1,3),("local",1,3),("split",1,3),("callback",0,3),("mutation",0,3),
            ("aliasEscape",0,3),("capturedAlias",0,3),("movingCounter",0,3),
            ("dynamicMask",0,3),("reversedIndex",0,3),("zeroTrip",0,3),("lexicalRow",0,3),
            ("prefixEffect",0,3),("dynamicTrip",0,3),
        ] {
            let variants=bodies.iter().filter(|body| body.name.starts_with(&format!("js::{name}#"))).collect::<Vec<_>>();
            assert!(!variants.is_empty(),"source body {name} is present");
            for variant in variants {
                let (_,body)=module.named(&variant.name);
                let regions=loops(body);
                let closed=regions.iter().filter(|region| read_only(region)
                    && region.iter().any(|op| matches!(op,Operator::StructGet{struct_type_index,field_index} if *struct_type_index==object && *field_index==inline_shape))
                    && region.iter().any(|op| matches!(op,Operator::ArrayGet{array_type_index} if *array_type_index==values))
                    && region.iter().any(|op| matches!(op,Operator::RefEq))
                    && region.iter().any(|op| matches!(op,Operator::F64Add))).collect::<Vec<_>>();
                assert_eq!(closed.len(),expected,"complete proof for {}",variant.name);
                if expected==0 { continue; }
                let region=closed[0];
                assert!(region.windows(2).any(|ops| matches!(ops,[Operator::I32Const{value},Operator::I32And] if *value==mask)),"masked physical row slot");
                assert!(region.iter().any(|op| match op {
                    Operator::RefTestNonNull { hty: HeapType::Concrete(UnpackedIndex::Module(ty)) } => {
                        *ty == string || *ty == string + 1 || *ty == string + 2
                    }
                    Operator::BrOnCast { to_ref_type, .. } | Operator::BrOnCastFail { to_ref_type, .. } => {
                        !to_ref_type.is_nullable()
                            && matches!(
                                to_ref_type.heap_type(),
                                HeapType::Concrete(index) if matches!(
                                    index.as_module_index(),
                                    Some(ty) if ty == string || ty == string + 1 || ty == string + 2
                                )
                            )
                    }
                    _ => false,
                }),"own primitive String is guarded");
                assert!(region.iter().any(|op| matches!(op,Operator::StructGet{struct_type_index,field_index} if *struct_type_index==string && *field_index==GcSnapshotField::StringLength.index())),"String length uses its immutable base LENGTH field");
                assert_eq!(region.windows(2).filter(|ops| matches!(ops,[Operator::StructGet{struct_type_index,field_index},Operator::F64ConvertI32U] if *struct_type_index==string && *field_index==GcSnapshotField::StringLength.index())).count(),1,"one String length Number conversion");
                assert!(regions.iter().any(|region| region.iter().any(|op| matches!(op,Operator::Call{..}|Operator::CallRef{..}))),"the complete original loop remains for every guard miss");
            }
        }
    }).unwrap().join().unwrap();
}
