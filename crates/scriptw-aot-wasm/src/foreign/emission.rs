use super::*;
use std::collections::BTreeMap;

use scriptw_ir::foreign::ForeignFunctionId;
use wasm_encoder::{EntityType, ImportSection, TagKind, TagType};

use crate::function_layout::{ForeignImportFunctionIndex, FunctionIndexLayout};

/// Native import type indices cannot be confused with callable function indices.
#[derive(Clone, Copy)]
pub(super) struct ForeignFunctionTypeIndex(pub(super) u32);

#[derive(Clone, Copy)]
struct ForeignErrorTagTypeIndex(u32);

/// Filled only while appending the exact P type declarations.
#[derive(Default)]
pub(crate) struct ForeignImportTypes {
    pub(super) functions: BTreeMap<ForeignFunctionId, ForeignFunctionTypeIndex>,
    error_tag: Option<ForeignErrorTagTypeIndex>,
}

impl ForeignImportTypes {
    pub(crate) fn register_function(&mut self, id: ForeignFunctionId, index: u32) {
        assert!(self
            .functions
            .insert(id, ForeignFunctionTypeIndex(index))
            .is_none());
    }

    pub(crate) fn register_error_tag(&mut self, index: u32) {
        assert!(self
            .error_tag
            .replace(ForeignErrorTagTypeIndex(index))
            .is_none());
    }
}

/// P's optional foreign error tag follows any imported runtime exception tags
/// (e.g. `$js_exn` imported from R as `scriptw_runtime.t0` at tag index 0).
/// This index is minted together with its import base.
#[derive(Clone, Copy)]
pub(crate) struct ForeignErrorTagIndex(u32);

impl ForeignErrorTagIndex {
    pub(crate) fn catch(self, label: u32) -> wasm_encoder::Catch {
        wasm_encoder::Catch::One { tag: self.0, label }
    }
}

#[derive(Clone)]
pub(crate) struct PlannedForeignFunction {
    pub(crate) index: ForeignImportFunctionIndex,
    pub(crate) parameters: Vec<ForeignValueType>,
    pub(crate) result: ForeignResultType,
    pub(crate) mode: ForeignFunctionMode,
}

/// Compilation-time declarations only; never Rust callbacks or ambient state.
#[derive(Default)]
pub(crate) struct ForeignImportPlan {
    registry: ForeignModuleRegistry,
    functions: BTreeMap<ForeignFunctionId, PlannedForeignFunction>,
    types: ForeignImportTypes,
    error_tag: Option<ForeignErrorTagIndex>,
}

impl ForeignImportPlan {
    pub(crate) fn new(
        registry: &ForeignModuleRegistry,
        types: ForeignImportTypes,
        layout: &FunctionIndexLayout,
        imported_runtime_tags: u32,
    ) -> Result<Self, EmitError> {
        let mut functions = BTreeMap::new();
        for (id, declaration) in registry.functions() {
            if !types.functions.contains_key(&id) {
                return Err(foreign_error(
                    "declared function has no registered Wasm type",
                ));
            }
            functions.insert(
                id,
                PlannedForeignFunction {
                    index: layout.foreign_import_index(id)?,
                    parameters: declaration.parameters().to_vec(),
                    result: declaration.result(),
                    mode: declaration.mode(),
                },
            );
        }
        if functions.len() != types.functions.len()
            || registry.error_tag().is_some() != types.error_tag.is_some()
        {
            return Err(foreign_error("declaration and type inventories differ"));
        }
        let error_tag = registry
            .error_tag()
            .map(|_| ForeignErrorTagIndex(imported_runtime_tags));
        Ok(Self {
            registry: registry.clone(),
            functions,
            types,
            error_tag,
        })
    }

    pub(crate) fn function(
        &self,
        id: ForeignFunctionId,
    ) -> Result<&PlannedForeignFunction, EmitError> {
        self.functions
            .get(&id)
            .ok_or_else(|| foreign_error("wrapper references an undeclared import"))
    }

    pub(crate) const fn error_tag(&self) -> Option<ForeignErrorTagIndex> {
        self.error_tag
    }

    pub(crate) fn emit_imports(&self, imports: &mut ImportSection) {
        for (id, declaration) in self.registry.functions() {
            imports.import(
                declaration.import_module(),
                declaration.import_name(),
                EntityType::Function(self.types.functions[&id].0),
            );
        }
        if let Some(tag) = self.registry.error_tag() {
            imports.import(
                tag.module(),
                tag.name(),
                EntityType::Tag(TagType {
                    kind: TagKind::Exception,
                    func_type_idx: self
                        .types
                        .error_tag
                        .expect("planned tag has its registered type")
                        .0,
                }),
            );
        }
    }
}

/// One closed mapping drives emitted signatures and persisted admission.
pub(crate) fn foreign_value_abi_type(value: ForeignValueType) -> crate::gc_types::AbiType {
    use crate::gc_types::{AbiType, GcLayout, GcNullability};
    match value {
        ForeignValueType::Number => AbiType::F64,
        ForeignValueType::StringUtf16 => {
            AbiType::Gc(GcLayout::CodeUnitArray, GcNullability::NonNullable)
        }
        ForeignValueType::Bytes => AbiType::Gc(GcLayout::ByteArray, GcNullability::NonNullable),
    }
}

pub(crate) fn foreign_result_abi_types(
    result: ForeignResultType,
) -> impl Iterator<Item = crate::gc_types::AbiType> {
    use crate::gc_types::{AbiType, GcNullability};
    foreign_results(result, foreign_value_abi_type, || {
        AbiType::ExternRef(GcNullability::NonNullable)
    })
}
