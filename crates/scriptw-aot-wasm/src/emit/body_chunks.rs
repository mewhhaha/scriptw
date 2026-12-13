//! Statement-boundary splitting for oversized script and ordinary function bodies.
//!
//! Large flat statement lists (generated bundles, long initialization scripts,
//! large ordinary functions) can exceed Wasm/Cranelift per-function size or
//! virtual-register limits when emitted as one monolithic Wasm body. This
//! module conservatively plans and emits contiguous statement-slice chunks
//! (`StaticSignature::ScriptBodyChunk` / `StaticSignature::FunctionBodyChunk`)
//! only when an eligible top-level body exceeds [`CHUNK_SPLIT_THRESHOLD_BYTES`].
//! Normal bodies emit zero chunks and produce identical Wasm.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

use scriptw_ir::{
    BindingMode, BlockIr, ClassElementExecutionKind, ClassFunctionKind,
    EnvironmentBindingMutabilityIr, EnvironmentIdentifierOperationIr, ExprIr, ForInitIr,
    FunctionExecutionKind, FunctionId, FunctionIr, FunctionProtocolIr, GlobalBindingPlan,
    LexicalEnvironmentInitializationIr, ObjectPropertyIr, OptionalChainCallReceiverIr,
    OptionalChainOperationIr, OwnedEnvBindingIr, PreparedScriptKind, PreparedScriptUnit,
    PropertyKeyIr, ScriptIr, SpecOperationIr, StatementIr, TypedExpr, LEXICAL_ARGUMENTS_NAME,
};

use super::*;
use crate::arguments_protocol::UserFunctionActivationPlan;
use crate::function_layout::{BodyChunkFunctionIndex, FunctionIndexLayout, SourceFunctions};
use crate::gc_types::{
    Environment, FunctionContext, NonNullable, Nullable, PrivateEnvironment, ProgramInstance,
    ProgramInstanceLocals,
};

/// Minimum number of top-level statements before considering a split.
const CHUNK_MIN_STATEMENTS: usize = 16;
/// Estimated Wasm body weight (bytes) above which a body is split into chunks.
const CHUNK_SPLIT_THRESHOLD_BYTES: usize = 65_536;
/// Target estimated Wasm weight per emitted chunk.
const CHUNK_TARGET_BYTES: usize = 24_576;
/// Upper bound on total activation `Environment` slots so `array.new_fixed` in
/// `emit_allocate_environment_cells` stays well within Wasm/Cranelift limits.
const MAX_PROMOTED_ENV_SLOTS: usize = 512;

/// Role tag for a compiled statement-boundary chunk body. Kept outside
/// `FunctionModuleState` so the closed module-state domain remains strictly
/// the seven canonical emitter roles.
#[derive(Clone, Copy)]
pub(super) enum BodyChunkRole<'a> {
    Main,
    PreparedScript(
        &'a PreparedScriptUnit,
        &'a crate::function_entry::PlannedFunctionEntry,
    ),
    OrdinaryFunction(&'a crate::function_entry::PlannedFunctionEntry),
}

impl<'a> BodyChunkRole<'a> {
    pub(super) const fn signature(&self) -> StaticSignature {
        match self {
            Self::Main | Self::PreparedScript(_, _) => StaticSignature::ScriptBodyChunk,
            Self::OrdinaryFunction(_) => StaticSignature::FunctionBodyChunk,
        }
    }

    pub(super) fn require_genuine_source_site(&self) -> Result<(), EmitError> {
        match self {
            Self::Main => Ok(()),
            Self::PreparedScript(_, entry) | Self::OrdinaryFunction(entry) => {
                if let Some(local) = entry.local_arguments() {
                    local.source_site_owner()?;
                } else {
                    entry.source_site_owner()?;
                }
                Ok(())
            }
        }
    }

    pub(super) const fn has_global_script_bindings(&self) -> bool {
        match self {
            Self::Main => true,
            Self::PreparedScript(unit, _) => unit.has_global_variable_environment(),
            Self::OrdinaryFunction(_) => false,
        }
    }

    pub(super) const fn planned_entry(
        &self,
    ) -> Option<&'a crate::function_entry::PlannedFunctionEntry> {
        match self {
            Self::Main => None,
            Self::PreparedScript(_, entry) | Self::OrdinaryFunction(entry) => Some(entry),
        }
    }
}

#[derive(Debug, Clone)]
struct PlannedBodyChunk {
    range: Range<usize>,
    chunk_local_vars: Vec<String>,
}

#[derive(Debug, Clone)]
pub(super) struct AssignedBodyChunk {
    pub(super) index: BodyChunkFunctionIndex,
    pub(super) chunk_ordinal: u32,
    pub(super) range: Range<usize>,
    pub(super) chunk_local_vars: Vec<String>,
}

#[derive(Debug, Clone)]
struct SplitBodyPlan {
    owner_name: String,
    is_script: bool,
    owned_env_bindings: Vec<OwnedEnvBindingIr>,
    chunks: Vec<PlannedBodyChunk>,
}

#[derive(Debug, Clone)]
pub(super) struct AssignedSplitBodyPlan {
    pub(super) owner_name: String,
    pub(super) is_script: bool,
    pub(super) owned_env_bindings: Vec<OwnedEnvBindingIr>,
    pub(super) chunks: Vec<AssignedBodyChunk>,
}

impl AssignedSplitBodyPlan {
    pub(super) fn owned_env_bindings(&self) -> &[OwnedEnvBindingIr] {
        &self.owned_env_bindings
    }
}

/// Pre-layout body chunk plans for one compiled program module.
pub(super) struct ModuleBodyChunkPlans {
    main: Option<SplitBodyPlan>,
    functions: BTreeMap<FunctionId, SplitBodyPlan>,
    prepared_scripts: BTreeMap<FunctionId, SplitBodyPlan>,
    total_chunks: usize,
}

/// Post-layout body chunk plans with assigned Wasm function indices.
pub(super) struct AssignedModuleBodyChunks {
    main: Option<AssignedSplitBodyPlan>,
    functions: BTreeMap<FunctionId, AssignedSplitBodyPlan>,
    prepared_scripts: BTreeMap<FunctionId, AssignedSplitBodyPlan>,
}

impl ModuleBodyChunkPlans {
    pub(super) fn plan(
        script: &ScriptIr,
        source: &SourceFunctions<'_>,
        enabled: bool,
        allow_main: bool,
    ) -> Result<Self, EmitError> {
        if !enabled {
            return Ok(Self {
                main: None,
                functions: BTreeMap::new(),
                prepared_scripts: BTreeMap::new(),
                total_chunks: 0,
            });
        }
        let functions_by_id: HashMap<&str, &FunctionIr> = script
            .functions
            .iter()
            .map(|function| (function.id.as_str(), function))
            .collect();
        let mut total_chunks = 0usize;
        let main = if allow_main {
            plan_main_body(script, &functions_by_id).inspect(|plan| {
                total_chunks += plan.chunks.len();
            })
        } else {
            None
        };
        let mut functions = BTreeMap::new();
        for function in &source.program {
            if let Some(plan) =
                plan_ordinary_function_body(&source.activations[&function.id], &functions_by_id)?
            {
                total_chunks += plan.chunks.len();
                functions.insert(function.id.clone(), plan);
            }
        }
        let mut prepared_scripts = BTreeMap::new();
        for unit in script.prepared_script_units() {
            if let Some(plan) = plan_prepared_script_body(unit, &functions_by_id) {
                total_chunks += plan.chunks.len();
                prepared_scripts.insert(unit.id.function_id(), plan);
            }
        }
        Ok(Self {
            main,
            functions,
            prepared_scripts,
            total_chunks,
        })
    }

    pub(super) const fn total_chunks(&self) -> usize {
        self.total_chunks
    }

    /// Assigns Wasm indices in the exact order module assembly later emits
    /// chunk bodies: main, then `source.program` in order, then prepared
    /// scripts in order.
    pub(super) fn assign_indices(
        mut self,
        script: &ScriptIr,
        source: &SourceFunctions<'_>,
        layout: &FunctionIndexLayout,
    ) -> AssignedModuleBodyChunks {
        let mut cursor = 0usize;
        let mut assign = |plan: SplitBodyPlan| -> AssignedSplitBodyPlan {
            let chunks = plan
                .chunks
                .into_iter()
                .enumerate()
                .map(|(ordinal, chunk)| {
                    let index = layout.body_chunk_index(cursor);
                    cursor += 1;
                    AssignedBodyChunk {
                        index,
                        chunk_ordinal: u32::try_from(ordinal).expect("chunk ordinal fits in u32"),
                        range: chunk.range,
                        chunk_local_vars: chunk.chunk_local_vars,
                    }
                })
                .collect();
            AssignedSplitBodyPlan {
                owner_name: plan.owner_name,
                is_script: plan.is_script,
                owned_env_bindings: plan.owned_env_bindings,
                chunks,
            }
        };
        let main = self.main.take().map(&mut assign);
        let mut functions = BTreeMap::new();
        for function in &source.program {
            if let Some(plan) = self.functions.remove(&function.id) {
                functions.insert(function.id.clone(), assign(plan));
            }
        }
        let mut prepared_scripts = BTreeMap::new();
        for unit in script.prepared_script_units() {
            let id = unit.id.function_id();
            if let Some(plan) = self.prepared_scripts.remove(&id) {
                prepared_scripts.insert(id, assign(plan));
            }
        }
        assert_eq!(
            cursor, self.total_chunks,
            "every planned body chunk must receive its Wasm function index"
        );
        AssignedModuleBodyChunks {
            main,
            functions,
            prepared_scripts,
        }
    }
}

impl AssignedModuleBodyChunks {
    pub(super) fn main(&self) -> Option<&AssignedSplitBodyPlan> {
        self.main.as_ref()
    }

    pub(super) fn function(&self, id: &str) -> Option<&AssignedSplitBodyPlan> {
        self.functions.get(id)
    }

    pub(super) fn prepared_script(&self, id: &str) -> Option<&AssignedSplitBodyPlan> {
        self.prepared_scripts.get(id)
    }
}

fn plan_main_body(
    script: &ScriptIr,
    functions_by_id: &HashMap<&str, &FunctionIr>,
) -> Option<SplitBodyPlan> {
    if script.template_source.is_some()
        || script.body.lexical_environment.is_some()
        || script.eval_environment.is_some()
        || script.module_entry_evaluation().is_some()
        || script.module_prelude.is_some()
        || script.script_entry_after_prelude.is_some()
    {
        return None;
    }
    plan_script_like_body(
        "main".to_string(),
        &script.body,
        &script.owned_env_bindings,
        &script.global_bindings,
        true,
        true,
        &[],
        functions_by_id,
    )
}

fn plan_prepared_script_body(
    unit: &PreparedScriptUnit,
    functions_by_id: &HashMap<&str, &FunctionIr>,
) -> Option<SplitBodyPlan> {
    if unit.template_source.is_some()
        || unit.body.lexical_environment.is_some()
        || unit.eval_environment.is_some()
        || matches!(unit.kind, PreparedScriptKind::DirectEval(_))
    {
        return None;
    }
    plan_script_like_body(
        unit.id.function_id(),
        &unit.body,
        &unit.owned_env_bindings,
        &unit.global_bindings,
        false,
        unit.has_global_variable_environment(),
        &unit.function_ids,
        functions_by_id,
    )
}

#[allow(clippy::too_many_arguments)]
fn plan_script_like_body(
    owner_name: String,
    body: &BlockIr,
    base_owned_env_bindings: &[OwnedEnvBindingIr],
    global_bindings: &GlobalBindingPlan,
    allow_this: bool,
    has_global_var_env: bool,
    extra_nested_functions: &[FunctionId],
    functions_by_id: &HashMap<&str, &FunctionIr>,
) -> Option<SplitBodyPlan> {
    let ranges = partition_statement_ranges(&body.statements)?;
    let (analysis, chunk_analyses) = analyze_chunks(&body.statements, &ranges, allow_this, false)?;

    let mut owned_env_bindings = base_owned_env_bindings.to_vec();
    let mut existing_env: HashSet<String> = owned_env_bindings
        .iter()
        .map(|binding| binding.name.clone())
        .collect();
    let mut promoted: Vec<(String, EnvironmentBindingMutabilityIr)> = Vec::new();
    let mut promote = |name: &str, mutability: EnvironmentBindingMutabilityIr| {
        if existing_env.insert(name.to_string()) {
            promoted.push((name.to_string(), mutability));
        }
    };

    // Promote any top-level lexical binding touched in more than one chunk.
    for (name, mode) in &analysis.top_level_lexicals {
        if chunk_reference_count(&chunk_analyses, name) >= 2 {
            promote(name, EnvironmentBindingMutabilityIr::lexical(*mode));
        }
    }

    let mut chunk_local_vars_per_chunk: Vec<Vec<String>> = vec![Vec::new(); ranges.len()];
    if has_global_var_env {
        // Script globals backed by the global object do not need activation
        // storage unless an operation requires a `binding_scopes` entry
        // (`UpdateIdentifier`, `CompoundAssignIdentifier`, `ForIn*`,
        // `EnvironmentIdentifier`, or undeclared write-frame bindings).
        for binding in global_bindings.main_frame_write_bindings() {
            let name = &binding.name;
            let needs_frame_storage = !binding.declarations.is_declared()
                || analysis.non_global_fallback_refs.contains(name);
            if needs_frame_storage {
                promote(name, EnvironmentBindingMutabilityIr::Mutable);
            }
        }
    } else {
        drop(promote);
        // Non-global scripts (strict indirect eval / ShadowRealm) hoist `var`
        // inside their own declarative frame like ordinary functions.
        for name in collect_hoisted_vars_block_root(body) {
            let chunks_touching = chunks_referencing(&chunk_analyses, &name);
            match chunks_touching.as_slice() {
                [] => {}
                [only_chunk] if !existing_env.contains(&name) => {
                    chunk_local_vars_per_chunk[*only_chunk].push(name);
                }
                _ => {
                    if existing_env.insert(name.clone()) {
                        promoted.push((name, EnvironmentBindingMutabilityIr::Mutable));
                    }
                }
            }
        }
    }

    if !validate_promoted_bindings(
        base_owned_env_bindings,
        &promoted,
        &analysis,
        extra_nested_functions,
        functions_by_id,
        allow_this,
        false,
    ) {
        return None;
    }
    append_promoted_slots(&mut owned_env_bindings, promoted)?;

    let chunks = ranges
        .into_iter()
        .zip(chunk_local_vars_per_chunk)
        .map(|(range, chunk_local_vars)| PlannedBodyChunk {
            range,
            chunk_local_vars,
        })
        .collect();
    Some(SplitBodyPlan {
        owner_name,
        is_script: true,
        owned_env_bindings,
        chunks,
    })
}

fn plan_ordinary_function_body(
    activation: &UserFunctionActivationPlan<'_>,
    functions_by_id: &HashMap<&str, &FunctionIr>,
) -> Result<Option<SplitBodyPlan>, EmitError> {
    let function = activation.source();
    let (base_owned_env_bindings, has_arguments_object) = activation.binding_storage();
    if !matches!(
        function.protocol,
        FunctionProtocolIr::OrdinaryCallOnly | FunctionProtocolIr::OrdinaryCallAndConstruct
    ) || function.protocol.execution_kind() != FunctionExecutionKind::Ordinary
        || function.protocol.class_kind() != ClassFunctionKind::None
        || function.class_element_execution_kind != ClassElementExecutionKind::None
        || function.class_instance_element_plan.is_some()
        || function.is_derived_constructor
        || function.is_synthetic_default_derived_constructor
        || function.lexical_derived_activation.is_some()
        || function.generator_plan.is_some()
        || function.resumable_plan.is_some()
        || function.template_source.is_some()
        || function.body.lexical_environment.is_some()
        || function.eval_environment.is_some()
        || function.captures_private_environment
        || crate::arguments_protocol::StrictArgumentsProjection::admit(function).is_some()
        || crate::functions::NumericBodyPlan::admit(function).is_some()
    {
        return Ok(None);
    }
    let Some(ranges) = partition_statement_ranges(&function.body.statements) else {
        return Ok(None);
    };
    let Some((analysis, chunk_analyses)) =
        analyze_chunks(&function.body.statements, &ranges, false, true)
    else {
        return Ok(None);
    };

    let mut owned_env_bindings = base_owned_env_bindings.to_vec();
    let mut existing_env: HashSet<String> = owned_env_bindings
        .iter()
        .map(|binding| binding.name.clone())
        .collect();
    let mut promoted: Vec<(String, EnvironmentBindingMutabilityIr)> = Vec::new();
    let mut promote = |name: &str, mutability: EnvironmentBindingMutabilityIr| {
        if existing_env.insert(name.to_string()) {
            promoted.push((name.to_string(), mutability));
        }
    };

    // Any parameter, named-expression self binding, or `arguments` object
    // initialized in the parent prologue and referenced in any chunk must live
    // in the activation `Environment`.
    let mut param_bound_names: HashSet<&str> = HashSet::new();
    for param in &function.params {
        if chunk_reference_count(&chunk_analyses, &param.name) > 0 {
            promote(&param.name, EnvironmentBindingMutabilityIr::Mutable);
        }
        for bound in param.bound_names() {
            param_bound_names.insert(bound.as_str());
            if chunk_reference_count(&chunk_analyses, bound) > 0 {
                promote(bound, EnvironmentBindingMutabilityIr::Mutable);
            }
        }
    }
    if let Some(self_name) = function.activation_self_binding_name() {
        if chunk_reference_count(&chunk_analyses, self_name) > 0 {
            promote(
                self_name,
                EnvironmentBindingMutabilityIr::Immutable {
                    strict: function.strict,
                },
            );
        }
    }
    if has_arguments_object
        && (chunk_reference_count(&chunk_analyses, LEXICAL_ARGUMENTS_NAME) > 0
            || chunk_reference_count(&chunk_analyses, "arguments") > 0)
    {
        promote(
            LEXICAL_ARGUMENTS_NAME,
            EnvironmentBindingMutabilityIr::Mutable,
        );
    }

    // Any top-level `let`/`const` referenced in more than one chunk must be
    // promoted with its exact lexical mutability (starting uninitialized for TDZ).
    for (name, mode) in &analysis.top_level_lexicals {
        if chunk_reference_count(&chunk_analyses, name) >= 2 {
            promote(name, EnvironmentBindingMutabilityIr::lexical(*mode));
        }
    }

    drop(promote);
    // Hoisted `var` bindings outside parameters/`arguments`: single-chunk vars
    // stay chunk-local; multi-chunk vars (or `var arguments` alongside an
    // arguments object) are promoted to `EnvSlot`.
    let mut chunk_local_vars_per_chunk: Vec<Vec<String>> = vec![Vec::new(); ranges.len()];
    for name in collect_hoisted_vars_block_root(&function.body) {
        if param_bound_names.contains(name.as_str())
            || (has_arguments_object && name == LEXICAL_ARGUMENTS_NAME)
        {
            continue;
        }
        if name == "arguments" && has_arguments_object {
            if chunk_reference_count(&chunk_analyses, &name) > 0
                && existing_env.insert(name.clone())
            {
                promoted.push((name, EnvironmentBindingMutabilityIr::Mutable));
            }
            continue;
        }
        let chunks_touching = chunks_referencing(&chunk_analyses, &name);
        match chunks_touching.as_slice() {
            [] => {}
            [only_chunk] if !existing_env.contains(&name) => {
                chunk_local_vars_per_chunk[*only_chunk].push(name);
            }
            _ => {
                if existing_env.insert(name.clone()) {
                    promoted.push((name, EnvironmentBindingMutabilityIr::Mutable));
                }
            }
        }
    }

    if !validate_promoted_bindings(
        base_owned_env_bindings,
        &promoted,
        &analysis,
        &[],
        functions_by_id,
        false,
        !function.captured_bindings.is_empty(),
    ) {
        return Ok(None);
    }
    if append_promoted_slots(&mut owned_env_bindings, promoted).is_none() {
        return Ok(None);
    }

    let owner_name = if function.name.is_empty() {
        function.id.clone()
    } else {
        format!("{}#{}", function.name, function.id)
    };
    let chunks = ranges
        .into_iter()
        .zip(chunk_local_vars_per_chunk)
        .map(|(range, chunk_local_vars)| PlannedBodyChunk {
            range,
            chunk_local_vars,
        })
        .collect();
    Ok(Some(SplitBodyPlan {
        owner_name,
        is_script: false,
        owned_env_bindings,
        chunks,
    }))
}

fn validate_promoted_bindings(
    base_owned_env_bindings: &[OwnedEnvBindingIr],
    promoted: &[(String, EnvironmentBindingMutabilityIr)],
    analysis: &BodyChunkAnalysis,
    extra_nested_functions: &[FunctionId],
    functions_by_id: &HashMap<&str, &FunctionIr>,
    is_main: bool,
    owner_has_captured_bindings: bool,
) -> bool {
    if promoted
        .iter()
        .any(|(name, _)| analysis.nested_lexical_names.contains(name))
    {
        return false;
    }
    if base_owned_env_bindings.is_empty() && !promoted.is_empty() {
        // Adding a new activation `Environment` frame where none previously
        // existed would shift captured-binding `hops` for the owner itself or
        // any nested closure that captures through this activation. For `main`,
        // there is no enclosing declarative scope above the script record.
        if !is_main {
            if owner_has_captured_bindings {
                return false;
            }
            let mut worklist: Vec<&str> = analysis
                .referenced_functions
                .iter()
                .map(String::as_str)
                .chain(extra_nested_functions.iter().map(String::as_str))
                .collect();
            let mut visited: HashSet<&str> = HashSet::new();
            while let Some(id) = worklist.pop() {
                if !visited.insert(id) {
                    continue;
                }
                let Some(nested) = functions_by_id.get(id).copied() else {
                    return false;
                };
                if !nested.captured_bindings.is_empty() || nested.eval_environment.is_some() {
                    return false;
                }
                let Some(children) = collect_direct_function_values_conservatively(&nested.body)
                else {
                    return false;
                };
                for child in children {
                    worklist.push(child);
                }
            }
        }
    }
    true
}

fn append_promoted_slots(
    owned_env_bindings: &mut Vec<OwnedEnvBindingIr>,
    promoted: Vec<(String, EnvironmentBindingMutabilityIr)>,
) -> Option<()> {
    if owned_env_bindings.len().saturating_add(promoted.len()) > MAX_PROMOTED_ENV_SLOTS {
        return None;
    }
    let mut next_slot = u32::try_from(owned_env_bindings.len()).ok()?;
    for (name, mutability) in promoted {
        owned_env_bindings.push(OwnedEnvBindingIr {
            name,
            slot: next_slot,
            mutability,
        });
        next_slot = next_slot.checked_add(1)?;
    }
    Some(())
}

fn partition_statement_ranges(statements: &[StatementIr]) -> Option<Vec<Range<usize>>> {
    if statements.len() < CHUNK_MIN_STATEMENTS {
        return None;
    }
    // Keep contiguous `NumericCallRun` prefixes intact so each chunk sees the
    // exact same static-table key collected during whole-module data collection.
    let mut units: Vec<(Range<usize>, usize)> = Vec::new();
    let mut index = 0usize;
    let mut total_weight = 0usize;
    while index < statements.len() {
        if let Some(run) = crate::call_rows::NumericCallRun::of_prefix(&statements[index..]) {
            let end = index + run.len();
            let weight = 512usize;
            total_weight = total_weight.saturating_add(weight);
            units.push((index..end, weight));
            index = end;
        } else {
            let weight = estimate_statement_wasm_weight(&statements[index]);
            total_weight = total_weight.saturating_add(weight);
            units.push((index..index + 1, weight));
            index += 1;
        }
    }
    if total_weight <= CHUNK_SPLIT_THRESHOLD_BYTES {
        return None;
    }
    let mut ranges = Vec::new();
    let mut start = 0usize;
    let mut current_weight = 0usize;
    for (unit_range, weight) in units {
        if unit_range.start > start && current_weight.saturating_add(weight) > CHUNK_TARGET_BYTES {
            ranges.push(start..unit_range.start);
            start = unit_range.start;
            current_weight = 0;
        }
        current_weight = current_weight.saturating_add(weight);
    }
    if start < statements.len() {
        ranges.push(start..statements.len());
    }
    (ranges.len() >= 2).then_some(ranges)
}

#[derive(Default)]
struct ChunkBindings {
    refs: HashSet<String>,
}

#[derive(Default)]
struct BodyChunkAnalysis {
    top_level_lexicals: BTreeMap<String, BindingMode>,
    nested_lexical_names: HashSet<String>,
    non_global_fallback_refs: HashSet<String>,
    referenced_functions: BTreeSet<FunctionId>,
}

fn chunk_reference_count(chunks: &[ChunkBindings], name: &str) -> usize {
    chunks
        .iter()
        .filter(|chunk| chunk.refs.contains(name))
        .count()
}

fn chunks_referencing(chunks: &[ChunkBindings], name: &str) -> Vec<usize> {
    chunks
        .iter()
        .enumerate()
        .filter_map(|(index, chunk)| chunk.refs.contains(name).then_some(index))
        .collect()
}

fn analyze_chunks(
    statements: &[StatementIr],
    ranges: &[Range<usize>],
    allow_this: bool,
    allow_return: bool,
) -> Option<(BodyChunkAnalysis, Vec<ChunkBindings>)> {
    let mut analysis = BodyChunkAnalysis::default();
    let mut chunk_analyses = Vec::with_capacity(ranges.len());
    for range in ranges {
        let mut chunk = ChunkBindings::default();
        let mut walker = ChunkEligibilityWalker {
            allow_this,
            allow_return,
            block_depth: 0,
            breakable_depth: 0,
            active_labels: Vec::new(),
            analysis: &mut analysis,
            chunk: &mut chunk,
        };
        for statement in &statements[range.clone()] {
            if !walker.walk_statement(statement) {
                return None;
            }
        }
        chunk_analyses.push(chunk);
    }
    Some((analysis, chunk_analyses))
}

fn collect_direct_function_values_conservatively(body: &BlockIr) -> Option<Vec<&str>> {
    let mut analysis = BodyChunkAnalysis::default();
    let mut chunk = ChunkBindings::default();
    let mut walker = ChunkEligibilityWalker {
        allow_this: true,
        allow_return: true,
        block_depth: 0,
        breakable_depth: 0,
        active_labels: Vec::new(),
        analysis: &mut analysis,
        chunk: &mut chunk,
    };
    for statement in &body.statements {
        if !walker.walk_statement(statement) {
            return None;
        }
    }
    // Extract references straight back from the body's `FunctionValue` nodes so
    // the caller can hold `&str` borrows tied to `body`.
    let mut out = Vec::new();
    collect_function_value_borrows_block(body, &mut out);
    Some(out)
}

fn collect_function_value_borrows_block<'a>(block: &'a BlockIr, out: &mut Vec<&'a str>) {
    for statement in &block.statements {
        collect_function_value_borrows_statement(statement, out);
    }
}

fn collect_function_value_borrows_statement<'a>(
    statement: &'a StatementIr,
    out: &mut Vec<&'a str>,
) {
    match statement {
        StatementIr::Empty
        | StatementIr::Debugger
        | StatementIr::Break { .. }
        | StatementIr::Continue { .. } => {}
        StatementIr::Expression(expr)
        | StatementIr::DeclarationEvaluation(expr)
        | StatementIr::Return(expr)
        | StatementIr::Throw(expr) => collect_function_value_borrows_expr(expr, out),
        StatementIr::Lexical { init, .. } => collect_function_value_borrows_expr(init, out),
        StatementIr::LexicalBlock(statements) => {
            for stmt in statements {
                collect_function_value_borrows_statement(stmt, out);
            }
        }
        StatementIr::EmptyStatementCompletion(item) => {
            collect_function_value_borrows_statement(item.statement(), out);
        }
        StatementIr::Var(declarations) => {
            for decl in declarations {
                if let Some(init) = &decl.init {
                    collect_function_value_borrows_expr(init, out);
                }
            }
        }
        StatementIr::Block(block) => collect_function_value_borrows_block(block, out),
        StatementIr::If {
            condition,
            then_branch,
            else_branch,
        } => {
            collect_function_value_borrows_expr(condition, out);
            collect_function_value_borrows_statement(then_branch, out);
            if let Some(else_branch) = else_branch {
                collect_function_value_borrows_statement(else_branch, out);
            }
        }
        StatementIr::While { condition, body } | StatementIr::DoWhile { body, condition } => {
            collect_function_value_borrows_expr(condition, out);
            collect_function_value_borrows_statement(body, out);
        }
        StatementIr::For {
            init,
            test,
            update,
            body,
            ..
        } => {
            if let Some(init) = init {
                match init {
                    ForInitIr::Expression(expr) | ForInitIr::Lexical { init: expr, .. } => {
                        collect_function_value_borrows_expr(expr, out);
                    }
                    ForInitIr::LexicalBlock(bindings) => {
                        for binding in bindings {
                            collect_function_value_borrows_expr(&binding.init, out);
                        }
                    }
                    ForInitIr::Var(decls) => {
                        for decl in decls {
                            if let Some(init) = &decl.init {
                                collect_function_value_borrows_expr(init, out);
                            }
                        }
                    }
                    ForInitIr::Statements(stmts) => {
                        for stmt in stmts {
                            collect_function_value_borrows_statement(stmt, out);
                        }
                    }
                    ForInitIr::SyncDisposable(_) | ForInitIr::AsyncDisposable(_) => {}
                }
            }
            if let Some(test) = test {
                collect_function_value_borrows_expr(test, out);
            }
            if let Some(update) = update {
                collect_function_value_borrows_expr(update, out);
            }
            collect_function_value_borrows_statement(body, out);
        }
        StatementIr::ForInArray { target, body, .. }
        | StatementIr::ForInString { target, body, .. }
        | StatementIr::ForInObject { target, body, .. } => {
            collect_function_value_borrows_expr(target, out);
            collect_function_value_borrows_statement(body, out);
        }
        StatementIr::Switch {
            discriminant,
            lexical_declarations,
            cases,
            ..
        } => {
            collect_function_value_borrows_expr(discriminant, out);
            for decl in lexical_declarations {
                collect_function_value_borrows_statement(decl, out);
            }
            for case in cases {
                if let Some(cond) = &case.condition {
                    collect_function_value_borrows_expr(cond, out);
                }
                collect_function_value_borrows_block(&case.body, out);
            }
        }
        StatementIr::Labelled { statement, .. } => {
            collect_function_value_borrows_statement(statement, out);
        }
        StatementIr::TryCatch {
            try_block,
            catch_block,
            ..
        } => {
            collect_function_value_borrows_block(try_block, out);
            collect_function_value_borrows_block(catch_block, out);
        }
        StatementIr::TryFinally {
            try_block,
            finally_block,
            ..
        } => {
            collect_function_value_borrows_block(try_block, out);
            collect_function_value_borrows_block(finally_block, out);
        }
        StatementIr::TryCatchFinally {
            try_block,
            catch_block,
            finally_block,
            ..
        } => {
            collect_function_value_borrows_block(try_block, out);
            collect_function_value_borrows_block(catch_block, out);
            collect_function_value_borrows_block(finally_block, out);
        }
        _ => {}
    }
}

fn collect_function_value_borrows_key<'a>(key: &'a PropertyKeyIr, out: &mut Vec<&'a str>) {
    match key {
        PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => {}
        PropertyKeyIr::StringExpr(expr) | PropertyKeyIr::ArrayIndex(expr) => {
            collect_function_value_borrows_expr(expr, out);
        }
    }
}

fn collect_function_value_borrows_expr<'a>(expr: &'a TypedExpr, out: &mut Vec<&'a str>) {
    match &expr.expr {
        ExprIr::FunctionValue(id) => out.push(id.as_str()),
        ExprIr::Symbol { description } => {
            if let Some(desc) = description {
                collect_function_value_borrows_expr(desc, out);
            }
        }
        ExprIr::AssignIdentifier { value, .. }
        | ExprIr::CompoundAssignIdentifier { value, .. }
        | ExprIr::GlobalPropertyWrite { value, .. }
        | ExprIr::UnaryPlus { expr: value }
        | ExprIr::UnaryMinusNumeric { expr: value }
        | ExprIr::UnaryBitwiseNumeric { expr: value, .. }
        | ExprIr::Void { expr: value }
        | ExprIr::DeleteValue { expr: value }
        | ExprIr::TypeOf { expr: value }
        | ExprIr::LogicalNot { expr: value }
        | ExprIr::StringFromCharCode { code: value } => {
            collect_function_value_borrows_expr(value, out);
        }
        ExprIr::EnvironmentIdentifier(reference) => {
            for operand in reference.operation.operands() {
                collect_function_value_borrows_expr(operand, out);
            }
        }
        ExprIr::MaterializeBinding { value, body, .. } => {
            collect_function_value_borrows_expr(value, out);
            collect_function_value_borrows_expr(body, out);
        }
        ExprIr::PropertyRead { target, key } | ExprIr::DeleteProperty { target, key, .. } => {
            collect_function_value_borrows_expr(target, out);
            collect_function_value_borrows_key(key, out);
        }
        ExprIr::PropertyWrite {
            target, key, value, ..
        } => {
            collect_function_value_borrows_expr(target, out);
            collect_function_value_borrows_key(key, out);
            collect_function_value_borrows_expr(value, out);
        }
        ExprIr::OptionalPropertyChain { target, chain } => {
            collect_function_value_borrows_expr(target, out);
            for op in chain {
                match op {
                    OptionalChainOperationIr::Property { key, .. } => {
                        collect_function_value_borrows_key(key, out);
                    }
                    OptionalChainOperationIr::Call { args, .. } => {
                        for arg in args {
                            collect_function_value_borrows_expr(arg, out);
                        }
                    }
                    OptionalChainOperationIr::PrivateProperty { .. } => {}
                }
            }
        }
        ExprIr::OrdinaryPropertyAssignment(assignment) => {
            collect_function_value_borrows_expr(assignment.base_and_receiver(), out);
            collect_function_value_borrows_key(assignment.referenced_name(), out);
            collect_function_value_borrows_expr(assignment.rhs(), out);
        }
        ExprIr::OrdinaryPropertyNumericUpdate(update) => {
            collect_function_value_borrows_expr(update.base_and_receiver(), out);
            collect_function_value_borrows_key(update.referenced_name(), out);
        }
        ExprIr::ArrayLiteral(values)
        | ExprIr::SpecOperation {
            operands: values, ..
        } => {
            for value in values {
                collect_function_value_borrows_expr(value, out);
            }
        }
        ExprIr::ObjectLiteral(props) => {
            for prop in props {
                match prop {
                    ObjectPropertyIr::Data { value, .. }
                    | ObjectPropertyIr::NonEnumerableData { value, .. } => {
                        collect_function_value_borrows_expr(value, out);
                    }
                    _ => {}
                }
            }
        }
        ExprIr::CallNamed { args, .. } => {
            for arg in args {
                collect_function_value_borrows_expr(arg, out);
            }
        }
        ExprIr::CallIndirect {
            callee,
            this_arg,
            args,
            ..
        } => {
            collect_function_value_borrows_expr(callee, out);
            if let Some(this_arg) = this_arg {
                collect_function_value_borrows_expr(this_arg, out);
            }
            for arg in args {
                collect_function_value_borrows_expr(arg, out);
            }
        }
        ExprIr::GuardedInlineCall(inline) => {
            collect_function_value_borrows_expr(&inline.callee, out);
            for param in &inline.parameters {
                collect_function_value_borrows_expr(&param.arg, out);
            }
            for arg in &inline.fallback_args {
                collect_function_value_borrows_expr(arg, out);
            }
            for stmt in &inline.body {
                collect_function_value_borrows_statement(stmt, out);
            }
        }
        ExprIr::JsonStringifyPlainObject(json) => {
            collect_function_value_borrows_expr(&json.callee, out);
            collect_function_value_borrows_expr(&json.json_receiver, out);
            for (_, value) in &json.entries {
                collect_function_value_borrows_expr(value, out);
            }
        }
        ExprIr::ConstantTableLookup(lookup) => {
            if let scriptw_ir::ConstantTableLookupKindIr::HasOwn {
                callee,
                object_receiver,
            } = &lookup.kind
            {
                collect_function_value_borrows_expr(callee, out);
                collect_function_value_borrows_expr(object_receiver, out);
            }
            collect_function_value_borrows_expr(&lookup.key, out);
            for (_, value) in &lookup.entries {
                collect_function_value_borrows_expr(value, out);
            }
        }
        ExprIr::CallMethod {
            receiver,
            key,
            args,
        } => {
            collect_function_value_borrows_expr(receiver, out);
            collect_function_value_borrows_key(key, out);
            for arg in args {
                collect_function_value_borrows_expr(arg, out);
            }
        }
        ExprIr::Construct { callee, args, .. } => {
            collect_function_value_borrows_expr(callee, out);
            for arg in args {
                collect_function_value_borrows_expr(arg, out);
            }
        }
        ExprIr::BinaryNumber { lhs, rhs, .. }
        | ExprIr::CoerciveBinaryNumber { lhs, rhs, .. }
        | ExprIr::CoerciveAdd { lhs, rhs }
        | ExprIr::BitwiseNumeric { lhs, rhs, .. }
        | ExprIr::CompareNumber { lhs, rhs, .. }
        | ExprIr::CompareValue { lhs, rhs, .. }
        | ExprIr::StrictEquality { lhs, rhs, .. }
        | ExprIr::LooseEquality { lhs, rhs, .. }
        | ExprIr::LogicalShortCircuit { lhs, rhs, .. }
        | ExprIr::Comma { lhs, rhs }
        | ExprIr::StringConcat { lhs, rhs }
        | ExprIr::In { lhs, rhs }
        | ExprIr::InstanceOf { lhs, rhs }
        | ExprIr::AssertSameValue {
            actual: lhs,
            expected: rhs,
            ..
        } => {
            collect_function_value_borrows_expr(lhs, out);
            collect_function_value_borrows_expr(rhs, out);
        }
        ExprIr::Conditional {
            condition,
            then_expr,
            else_expr,
        } => {
            collect_function_value_borrows_expr(condition, out);
            collect_function_value_borrows_expr(then_expr, out);
            collect_function_value_borrows_expr(else_expr, out);
        }
        _ => {}
    }
}

struct ChunkEligibilityWalker<'a> {
    allow_this: bool,
    allow_return: bool,
    block_depth: usize,
    breakable_depth: usize,
    active_labels: Vec<&'a str>,
    analysis: &'a mut BodyChunkAnalysis,
    chunk: &'a mut ChunkBindings,
}

impl<'a> ChunkEligibilityWalker<'a> {
    fn walk_block(&mut self, block: &'a BlockIr, nested_scope: bool) -> bool {
        if let Some(env) = &block.lexical_environment {
            if env.eval_environment.is_some()
                || !matches!(
                    env.initialization,
                    LexicalEnvironmentInitializationIr::Uninitialized
                )
            {
                return false;
            }
            for binding in &env.bindings {
                self.analysis
                    .nested_lexical_names
                    .insert(binding.name.clone());
            }
        }
        if nested_scope {
            self.block_depth += 1;
        }
        let ok = block
            .statements
            .iter()
            .all(|stmt| self.walk_statement(stmt));
        if nested_scope {
            self.block_depth -= 1;
        }
        ok
    }

    fn walk_statement(&mut self, statement: &'a StatementIr) -> bool {
        match statement {
            StatementIr::Empty | StatementIr::Debugger => true,
            StatementIr::Expression(expr)
            | StatementIr::DeclarationEvaluation(expr)
            | StatementIr::Throw(expr) => self.walk_expr(expr),
            StatementIr::Return(expr) => self.allow_return && self.walk_expr(expr),
            StatementIr::Break { label } | StatementIr::Continue { label } => match label {
                None => self.breakable_depth > 0,
                Some(name) => self.active_labels.iter().any(|active| *active == name),
            },
            StatementIr::Lexical { mode, name, init } => {
                if self.block_depth == 0 {
                    self.analysis.top_level_lexicals.insert(name.clone(), *mode);
                    self.chunk.refs.insert(name.clone());
                } else {
                    self.analysis.nested_lexical_names.insert(name.clone());
                }
                self.walk_expr(init)
            }
            StatementIr::LexicalBlock(statements) => {
                statements.iter().all(|stmt| self.walk_statement(stmt))
            }
            StatementIr::EmptyStatementCompletion(item) => self.walk_statement(item.statement()),
            StatementIr::Var(declarations) => declarations.iter().all(|decl| {
                self.chunk.refs.insert(decl.name.clone());
                decl.init.as_ref().is_none_or(|expr| self.walk_expr(expr))
            }),
            StatementIr::Block(block) => self.walk_block(block, true),
            StatementIr::If {
                condition,
                then_branch,
                else_branch,
            } => {
                if !self.walk_expr(condition) {
                    return false;
                }
                self.block_depth += 1;
                let ok = self.walk_statement(then_branch)
                    && else_branch
                        .as_deref()
                        .is_none_or(|branch| self.walk_statement(branch));
                self.block_depth -= 1;
                ok
            }
            StatementIr::While { condition, body } | StatementIr::DoWhile { body, condition } => {
                if !self.walk_expr(condition) {
                    return false;
                }
                self.breakable_depth += 1;
                self.block_depth += 1;
                let ok = self.walk_statement(body);
                self.block_depth -= 1;
                self.breakable_depth -= 1;
                ok
            }
            StatementIr::For {
                init,
                test,
                update,
                body,
                lexical_environment,
            } => {
                if let Some(env) = lexical_environment {
                    if env.eval_environment.is_some() {
                        return false;
                    }
                    for binding in &env.bindings {
                        self.analysis
                            .nested_lexical_names
                            .insert(binding.name.clone());
                    }
                }
                self.breakable_depth += 1;
                self.block_depth += 1;
                let ok = init.as_ref().is_none_or(|init| self.walk_for_init(init))
                    && test.as_ref().is_none_or(|expr| self.walk_expr(expr))
                    && update.as_ref().is_none_or(|expr| self.walk_expr(expr))
                    && self.walk_statement(body);
                self.block_depth -= 1;
                self.breakable_depth -= 1;
                ok
            }
            StatementIr::ForInArray {
                mode,
                name,
                target,
                body,
                lexical_environment: None,
            }
            | StatementIr::ForInString {
                mode,
                name,
                target,
                body,
                lexical_environment: None,
            }
            | StatementIr::ForInObject {
                mode,
                name,
                target,
                body,
                lexical_environment: None,
            } => {
                if *mode == BindingMode::Var {
                    self.chunk.refs.insert(name.clone());
                    self.analysis.non_global_fallback_refs.insert(name.clone());
                } else {
                    self.analysis.nested_lexical_names.insert(name.clone());
                }
                if !self.walk_expr(target) {
                    return false;
                }
                self.breakable_depth += 1;
                self.block_depth += 1;
                let ok = self.walk_statement(body);
                self.block_depth -= 1;
                self.breakable_depth -= 1;
                ok
            }
            StatementIr::Switch {
                discriminant,
                lexical_environment,
                lexical_declarations,
                cases,
            } => {
                if let Some(env) = lexical_environment {
                    if env.eval_environment.is_some()
                        || !matches!(
                            env.initialization,
                            LexicalEnvironmentInitializationIr::Uninitialized
                        )
                    {
                        return false;
                    }
                    for binding in &env.bindings {
                        self.analysis
                            .nested_lexical_names
                            .insert(binding.name.clone());
                    }
                }
                if !self.walk_expr(discriminant) {
                    return false;
                }
                self.breakable_depth += 1;
                self.block_depth += 1;
                let ok = lexical_declarations
                    .iter()
                    .all(|decl| self.walk_statement(decl))
                    && cases.iter().all(|case| {
                        case.condition
                            .as_ref()
                            .is_none_or(|expr| self.walk_expr(expr))
                            && self.walk_block(&case.body, false)
                    });
                self.block_depth -= 1;
                self.breakable_depth -= 1;
                ok
            }
            StatementIr::Labelled {
                labels,
                statement,
                async_plan: None,
            } => {
                let before = self.active_labels.len();
                self.active_labels.extend(labels.iter().map(String::as_str));
                self.block_depth += 1;
                let ok = self.walk_statement(statement);
                self.block_depth -= 1;
                self.active_labels.truncate(before);
                ok
            }
            StatementIr::TryCatch {
                try_block,
                catch_name,
                catch_source_name,
                catch_parameter_environment,
                catch_block,
                generator_plan: None,
                async_plan: None,
            } => {
                if let Some(env) = catch_parameter_environment {
                    if env.eval_environment.is_some() {
                        return false;
                    }
                    for binding in &env.bindings {
                        self.analysis
                            .nested_lexical_names
                            .insert(binding.name.clone());
                    }
                }
                self.analysis
                    .nested_lexical_names
                    .insert(catch_name.clone());
                self.analysis
                    .nested_lexical_names
                    .insert(catch_source_name.clone());
                self.walk_block(try_block, true) && self.walk_block(catch_block, true)
            }
            StatementIr::TryFinally {
                try_block,
                finally_block,
                generator_plan: None,
                async_plan: None,
            } => self.walk_block(try_block, true) && self.walk_block(finally_block, true),
            StatementIr::TryCatchFinally {
                try_block,
                catch_name,
                catch_source_name,
                catch_parameter_environment,
                catch_block,
                finally_block,
                generator_plan: None,
                async_plan: None,
            } => {
                if let Some(env) = catch_parameter_environment {
                    if env.eval_environment.is_some() {
                        return false;
                    }
                    for binding in &env.bindings {
                        self.analysis
                            .nested_lexical_names
                            .insert(binding.name.clone());
                    }
                }
                self.analysis
                    .nested_lexical_names
                    .insert(catch_name.clone());
                self.analysis
                    .nested_lexical_names
                    .insert(catch_source_name.clone());
                self.walk_block(try_block, true)
                    && self.walk_block(catch_block, true)
                    && self.walk_block(finally_block, true)
            }
            // Conservatively decline splitting on resumable, module,
            // disposable, Annex B, parameter-initializer, or other specialized
            // statements.
            _ => false,
        }
    }

    fn walk_for_init(&mut self, init: &'a ForInitIr) -> bool {
        match init {
            ForInitIr::Expression(expr) => self.walk_expr(expr),
            ForInitIr::Lexical { name, init, .. } => {
                self.analysis.nested_lexical_names.insert(name.clone());
                self.walk_expr(init)
            }
            ForInitIr::LexicalBlock(bindings) => bindings.iter().all(|binding| {
                self.analysis
                    .nested_lexical_names
                    .insert(binding.name.clone());
                self.walk_expr(&binding.init)
            }),
            ForInitIr::Var(declarations) => declarations.iter().all(|decl| {
                self.chunk.refs.insert(decl.name.clone());
                decl.init.as_ref().is_none_or(|expr| self.walk_expr(expr))
            }),
            ForInitIr::Statements(statements) => {
                statements.iter().all(|stmt| self.walk_statement(stmt))
            }
            ForInitIr::SyncDisposable(_) | ForInitIr::AsyncDisposable(_) => false,
        }
    }

    fn walk_key(&mut self, key: &'a PropertyKeyIr) -> bool {
        match key {
            PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => true,
            PropertyKeyIr::StringExpr(expr) | PropertyKeyIr::ArrayIndex(expr) => {
                self.walk_expr(expr)
            }
        }
    }

    fn walk_expr(&mut self, value: &'a TypedExpr) -> bool {
        match &value.expr {
            ExprIr::Undefined
            | ExprIr::ArrayHole
            | ExprIr::Null
            | ExprIr::Boolean(_)
            | ExprIr::Number(_)
            | ExprIr::BigInt(_)
            | ExprIr::WellKnownSymbol(_)
            | ExprIr::String(_)
            | ExprIr::RegExpLiteral { .. }
            | ExprIr::ExecutionGlobalObject
            | ExprIr::RuntimeThrow { .. }
            | ExprIr::GlobalPropertyRead { .. }
            | ExprIr::GlobalIdentifierRead { .. }
            | ExprIr::TypeOfUnresolvedIdentifier { .. }
            | ExprIr::DeleteGlobalProperty { .. } => true,
            ExprIr::This => self.allow_this,
            ExprIr::Symbol { description } => description
                .as_deref()
                .is_none_or(|expr| self.walk_expr(expr)),
            ExprIr::FunctionValue(id) => {
                self.analysis.referenced_functions.insert(id.clone());
                true
            }
            ExprIr::Identifier(name) | ExprIr::DeleteIdentifier { name } => {
                self.chunk.refs.insert(name.clone());
                true
            }
            ExprIr::AssignIdentifier { name, value } => {
                self.chunk.refs.insert(name.clone());
                self.walk_expr(value)
            }
            ExprIr::UpdateIdentifier { name, .. } => {
                self.chunk.refs.insert(name.clone());
                self.analysis.non_global_fallback_refs.insert(name.clone());
                true
            }
            ExprIr::CompoundAssignIdentifier { name, value, .. } => {
                self.chunk.refs.insert(name.clone());
                self.analysis.non_global_fallback_refs.insert(name.clone());
                self.walk_expr(value)
            }
            ExprIr::GlobalPropertyWrite { value, .. } => self.walk_expr(value),
            ExprIr::EnvironmentIdentifier(reference) => {
                if matches!(
                    &reference.operation,
                    EnvironmentIdentifierOperationIr::Call {
                        direct_eval: Some(_),
                        ..
                    }
                ) {
                    return false;
                }
                self.chunk.refs.insert(reference.name.clone());
                self.analysis
                    .non_global_fallback_refs
                    .insert(reference.name.clone());
                reference
                    .operation
                    .operands()
                    .all(|operand| self.walk_expr(operand))
            }
            ExprIr::MaterializeBinding { name, value, body } => {
                self.analysis.nested_lexical_names.insert(name.clone());
                self.walk_expr(value) && self.walk_expr(body)
            }
            ExprIr::PropertyRead { target, key } | ExprIr::DeleteProperty { target, key, .. } => {
                self.walk_expr(target) && self.walk_key(key)
            }
            ExprIr::PropertyWrite {
                target, key, value, ..
            } => self.walk_expr(target) && self.walk_key(key) && self.walk_expr(value),
            ExprIr::OptionalPropertyChain { target, chain } => {
                self.walk_expr(target)
                    && chain.iter().all(|op| match op {
                        OptionalChainOperationIr::Property { key, .. } => self.walk_key(key),
                        OptionalChainOperationIr::Call {
                            args,
                            receiver: OptionalChainCallReceiverIr::ReferenceOrUndefined,
                            ..
                        } => args.iter().all(|arg| self.walk_expr(arg)),
                        OptionalChainOperationIr::Call {
                            receiver: OptionalChainCallReceiverIr::CurrentThis,
                            ..
                        }
                        | OptionalChainOperationIr::PrivateProperty { .. } => false,
                    })
            }
            ExprIr::OrdinaryPropertyAssignment(assignment) => {
                self.walk_expr(assignment.base_and_receiver())
                    && self.walk_key(assignment.referenced_name())
                    && self.walk_expr(assignment.rhs())
            }
            ExprIr::OrdinaryPropertyNumericUpdate(update) => {
                self.walk_expr(update.base_and_receiver())
                    && self.walk_key(update.referenced_name())
            }
            ExprIr::ArrayLiteral(values) => values.iter().all(|v| self.walk_expr(v)),
            ExprIr::ObjectLiteral(properties) => properties.iter().all(|prop| match prop {
                ObjectPropertyIr::Data { value, .. }
                | ObjectPropertyIr::NonEnumerableData { value, .. } => self.walk_expr(value),
                _ => false,
            }),
            ExprIr::CallNamed { name, args } => {
                if name == "eval" {
                    return false;
                }
                self.chunk.refs.insert(name.clone());
                args.iter().all(|arg| self.walk_expr(arg))
            }
            ExprIr::CallIndirect {
                direct_eval: None,
                callee,
                this_arg,
                args,
                ..
            } => {
                self.walk_expr(callee)
                    && this_arg.as_deref().is_none_or(|expr| self.walk_expr(expr))
                    && args.iter().all(|arg| self.walk_expr(arg))
            }
            ExprIr::CallMethod {
                receiver,
                key,
                args,
            } => {
                self.walk_expr(receiver)
                    && self.walk_key(key)
                    && args.iter().all(|arg| self.walk_expr(arg))
            }
            ExprIr::Construct { callee, args, .. } => {
                self.walk_expr(callee) && args.iter().all(|arg| self.walk_expr(arg))
            }
            ExprIr::BinaryNumber { lhs, rhs, .. }
            | ExprIr::CoerciveBinaryNumber { lhs, rhs, .. }
            | ExprIr::CoerciveAdd { lhs, rhs }
            | ExprIr::BitwiseNumeric { lhs, rhs, .. }
            | ExprIr::CompareNumber { lhs, rhs, .. }
            | ExprIr::CompareValue { lhs, rhs, .. }
            | ExprIr::StrictEquality { lhs, rhs, .. }
            | ExprIr::LooseEquality { lhs, rhs, .. }
            | ExprIr::LogicalShortCircuit { lhs, rhs, .. }
            | ExprIr::Comma { lhs, rhs }
            | ExprIr::StringConcat { lhs, rhs }
            | ExprIr::In { lhs, rhs }
            | ExprIr::InstanceOf { lhs, rhs }
            | ExprIr::AssertSameValue {
                actual: lhs,
                expected: rhs,
                ..
            } => self.walk_expr(lhs) && self.walk_expr(rhs),
            ExprIr::UnaryPlus { expr }
            | ExprIr::UnaryMinusNumeric { expr }
            | ExprIr::UnaryBitwiseNumeric { expr, .. }
            | ExprIr::Void { expr }
            | ExprIr::DeleteValue { expr }
            | ExprIr::TypeOf { expr }
            | ExprIr::LogicalNot { expr }
            | ExprIr::StringFromCharCode { code: expr } => self.walk_expr(expr),
            ExprIr::Conditional {
                condition,
                then_expr,
                else_expr,
            } => {
                self.walk_expr(condition) && self.walk_expr(then_expr) && self.walk_expr(else_expr)
            }
            ExprIr::SpecOperation {
                operation:
                    SpecOperationIr::IsCallable
                    | SpecOperationIr::IsConstructor
                    | SpecOperationIr::IsPropertyKey
                    | SpecOperationIr::ToPrimitive(_)
                    | SpecOperationIr::ToBoolean
                    | SpecOperationIr::ToNumeric
                    | SpecOperationIr::ToNumber
                    | SpecOperationIr::ToBigInt
                    | SpecOperationIr::ToString
                    | SpecOperationIr::ToObject
                    | SpecOperationIr::ToPropertyKey
                    | SpecOperationIr::ToIntegerOrInfinity
                    | SpecOperationIr::ToLength
                    | SpecOperationIr::ToIndex
                    | SpecOperationIr::SameValue
                    | SpecOperationIr::SameValueZero
                    | SpecOperationIr::StrictEqualityComparison
                    | SpecOperationIr::IsLooselyEqual
                    | SpecOperationIr::Get
                    | SpecOperationIr::GetV
                    | SpecOperationIr::Set
                    | SpecOperationIr::HasProperty
                    | SpecOperationIr::HasOwnProperty
                    | SpecOperationIr::DeletePropertyOrThrow
                    | SpecOperationIr::CreateDataPropertyOrThrow
                    | SpecOperationIr::CopyDataProperties
                    | SpecOperationIr::GetMethod
                    | SpecOperationIr::Call
                    | SpecOperationIr::Construct,
                operands,
            } => operands.iter().all(|operand| self.walk_expr(operand)),
            _ => false,
        }
    }
}

/// Conservative recursive estimate of emitted Wasm bytes for one statement.
pub(super) fn estimate_statement_wasm_weight(statement: &StatementIr) -> usize {
    match statement {
        StatementIr::Empty | StatementIr::Debugger => 8,
        StatementIr::Break { .. } | StatementIr::Continue { .. } => 24,
        StatementIr::Expression(expr) | StatementIr::DeclarationEvaluation(expr) => {
            48usize.saturating_add(estimate_expr_wasm_weight(expr))
        }
        StatementIr::Return(expr) | StatementIr::Throw(expr) => {
            64usize.saturating_add(estimate_expr_wasm_weight(expr))
        }
        StatementIr::Lexical { init, .. } => {
            96usize.saturating_add(estimate_expr_wasm_weight(init))
        }
        StatementIr::LexicalBlock(statements) => statements.iter().fold(16usize, |acc, stmt| {
            acc.saturating_add(estimate_statement_wasm_weight(stmt))
        }),
        StatementIr::EmptyStatementCompletion(item) => {
            24usize.saturating_add(estimate_statement_wasm_weight(item.statement()))
        }
        StatementIr::Var(declarations) => declarations.iter().fold(24usize, |acc, decl| {
            let init_weight = decl.init.as_ref().map_or(16, |expr| {
                112usize.saturating_add(estimate_expr_wasm_weight(expr))
            });
            acc.saturating_add(init_weight)
        }),
        StatementIr::Block(block) => block.statements.iter().fold(32usize, |acc, stmt| {
            acc.saturating_add(estimate_statement_wasm_weight(stmt))
        }),
        StatementIr::If {
            condition,
            then_branch,
            else_branch,
        } => 64usize
            .saturating_add(estimate_expr_wasm_weight(condition))
            .saturating_add(estimate_statement_wasm_weight(then_branch))
            .saturating_add(
                else_branch
                    .as_deref()
                    .map_or(0, estimate_statement_wasm_weight),
            ),
        StatementIr::While { condition, body } | StatementIr::DoWhile { body, condition } => {
            96usize
                .saturating_add(estimate_expr_wasm_weight(condition))
                .saturating_add(estimate_statement_wasm_weight(body))
        }
        StatementIr::For {
            init,
            test,
            update,
            body,
            ..
        } => {
            let init_weight = init.as_ref().map_or(0, |init| match init {
                ForInitIr::Expression(expr) | ForInitIr::Lexical { init: expr, .. } => {
                    64usize.saturating_add(estimate_expr_wasm_weight(expr))
                }
                ForInitIr::LexicalBlock(bindings) => bindings.iter().fold(32usize, |acc, b| {
                    acc.saturating_add(64)
                        .saturating_add(estimate_expr_wasm_weight(&b.init))
                }),
                ForInitIr::Var(decls) => decls.iter().fold(24usize, |acc, d| {
                    acc.saturating_add(
                        d.init
                            .as_ref()
                            .map_or(16, |e| 96usize.saturating_add(estimate_expr_wasm_weight(e))),
                    )
                }),
                ForInitIr::Statements(stmts) => stmts.iter().fold(16usize, |acc, s| {
                    acc.saturating_add(estimate_statement_wasm_weight(s))
                }),
                ForInitIr::SyncDisposable(_) | ForInitIr::AsyncDisposable(_) => 256,
            });
            112usize
                .saturating_add(init_weight)
                .saturating_add(test.as_ref().map_or(0, estimate_expr_wasm_weight))
                .saturating_add(update.as_ref().map_or(0, estimate_expr_wasm_weight))
                .saturating_add(estimate_statement_wasm_weight(body))
        }
        StatementIr::ForInArray { target, body, .. }
        | StatementIr::ForInString { target, body, .. }
        | StatementIr::ForInObject { target, body, .. } => 256usize
            .saturating_add(estimate_expr_wasm_weight(target))
            .saturating_add(estimate_statement_wasm_weight(body)),
        StatementIr::Switch {
            discriminant,
            lexical_declarations,
            cases,
            ..
        } => {
            let decl_weight = lexical_declarations.iter().fold(0usize, |acc, stmt| {
                acc.saturating_add(estimate_statement_wasm_weight(stmt))
            });
            let cases_weight = cases.iter().fold(0usize, |acc, case| {
                let cond = case
                    .condition
                    .as_ref()
                    .map_or(16, estimate_expr_wasm_weight);
                let body = case.body.statements.iter().fold(16usize, |inner, s| {
                    inner.saturating_add(estimate_statement_wasm_weight(s))
                });
                acc.saturating_add(cond).saturating_add(body)
            });
            96usize
                .saturating_add(estimate_expr_wasm_weight(discriminant))
                .saturating_add(decl_weight)
                .saturating_add(cases_weight)
        }
        StatementIr::Labelled { statement, .. } => {
            32usize.saturating_add(estimate_statement_wasm_weight(statement))
        }
        StatementIr::TryCatch {
            try_block,
            catch_block,
            ..
        } => 160usize
            .saturating_add(try_block.statements.iter().fold(0usize, |acc, s| {
                acc.saturating_add(estimate_statement_wasm_weight(s))
            }))
            .saturating_add(catch_block.statements.iter().fold(0usize, |acc, s| {
                acc.saturating_add(estimate_statement_wasm_weight(s))
            })),
        StatementIr::TryFinally {
            try_block,
            finally_block,
            ..
        } => 192usize
            .saturating_add(try_block.statements.iter().fold(0usize, |acc, s| {
                acc.saturating_add(estimate_statement_wasm_weight(s))
            }))
            .saturating_add(finally_block.statements.iter().fold(0usize, |acc, s| {
                acc.saturating_add(estimate_statement_wasm_weight(s))
            })),
        StatementIr::TryCatchFinally {
            try_block,
            catch_block,
            finally_block,
            ..
        } => 256usize
            .saturating_add(try_block.statements.iter().fold(0usize, |acc, s| {
                acc.saturating_add(estimate_statement_wasm_weight(s))
            }))
            .saturating_add(catch_block.statements.iter().fold(0usize, |acc, s| {
                acc.saturating_add(estimate_statement_wasm_weight(s))
            }))
            .saturating_add(finally_block.statements.iter().fold(0usize, |acc, s| {
                acc.saturating_add(estimate_statement_wasm_weight(s))
            })),
        _ => 128,
    }
}

fn estimate_key_wasm_weight(key: &PropertyKeyIr) -> usize {
    match key {
        PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => 16,
        PropertyKeyIr::StringExpr(expr) | PropertyKeyIr::ArrayIndex(expr) => {
            24usize.saturating_add(estimate_expr_wasm_weight(expr))
        }
    }
}

/// Conservative recursive estimate of emitted Wasm bytes for one expression.
pub(super) fn estimate_expr_wasm_weight(value: &TypedExpr) -> usize {
    match &value.expr {
        ExprIr::Undefined
        | ExprIr::ArrayHole
        | ExprIr::Null
        | ExprIr::Boolean(_)
        | ExprIr::Number(_)
        | ExprIr::BigInt(_)
        | ExprIr::WellKnownSymbol(_)
        | ExprIr::String(_)
        | ExprIr::This
        | ExprIr::NewTarget
        | ExprIr::ExecutionGlobalObject => 20,
        ExprIr::RegExpLiteral { .. } | ExprIr::FunctionValue(_) => 64,
        ExprIr::Identifier(_)
        | ExprIr::GlobalPropertyRead { .. }
        | ExprIr::GlobalIdentifierRead { .. }
        | ExprIr::TypeOfUnresolvedIdentifier { .. }
        | ExprIr::DeleteIdentifier { .. }
        | ExprIr::DeleteGlobalProperty { .. }
        | ExprIr::RuntimeThrow { .. } => 48,
        ExprIr::UpdateIdentifier { .. } => 96,
        ExprIr::Symbol { description } => {
            64usize.saturating_add(description.as_deref().map_or(0, estimate_expr_wasm_weight))
        }
        ExprIr::AssignIdentifier { value, .. }
        | ExprIr::CompoundAssignIdentifier { value, .. }
        | ExprIr::GlobalPropertyWrite { value, .. } => {
            88usize.saturating_add(estimate_expr_wasm_weight(value))
        }
        ExprIr::EnvironmentIdentifier(reference) => reference
            .operation
            .operands()
            .fold(96usize, |acc, operand| {
                acc.saturating_add(estimate_expr_wasm_weight(operand))
            }),
        ExprIr::MaterializeBinding { value, body, .. } => 40usize
            .saturating_add(estimate_expr_wasm_weight(value))
            .saturating_add(estimate_expr_wasm_weight(body)),
        ExprIr::PropertyRead { target, key } | ExprIr::DeleteProperty { target, key, .. } => {
            96usize
                .saturating_add(estimate_expr_wasm_weight(target))
                .saturating_add(estimate_key_wasm_weight(key))
        }
        ExprIr::PropertyWrite {
            target, key, value, ..
        } => 112usize
            .saturating_add(estimate_expr_wasm_weight(target))
            .saturating_add(estimate_key_wasm_weight(key))
            .saturating_add(estimate_expr_wasm_weight(value)),
        ExprIr::OptionalPropertyChain { target, chain } => chain.iter().fold(
            48usize.saturating_add(estimate_expr_wasm_weight(target)),
            |acc, op| match op {
                OptionalChainOperationIr::Property { key, .. } => acc
                    .saturating_add(96)
                    .saturating_add(estimate_key_wasm_weight(key)),
                OptionalChainOperationIr::Call { args, .. } => {
                    args.iter().fold(acc.saturating_add(112), |inner, arg| {
                        inner.saturating_add(estimate_expr_wasm_weight(arg))
                    })
                }
                OptionalChainOperationIr::PrivateProperty { .. } => acc.saturating_add(96),
            },
        ),
        ExprIr::OrdinaryPropertyAssignment(assignment) => 112usize
            .saturating_add(estimate_expr_wasm_weight(assignment.base_and_receiver()))
            .saturating_add(estimate_key_wasm_weight(assignment.referenced_name()))
            .saturating_add(estimate_expr_wasm_weight(assignment.rhs())),
        ExprIr::OrdinaryPropertyNumericUpdate(update) => 112usize
            .saturating_add(estimate_expr_wasm_weight(update.base_and_receiver()))
            .saturating_add(estimate_key_wasm_weight(update.referenced_name())),
        ExprIr::ArrayLiteral(values) => values.iter().fold(64usize, |acc, v| {
            acc.saturating_add(24)
                .saturating_add(estimate_expr_wasm_weight(v))
        }),
        ExprIr::ObjectLiteral(props) => props.iter().fold(80usize, |acc, prop| match prop {
            ObjectPropertyIr::Data { value, .. }
            | ObjectPropertyIr::NonEnumerableData { value, .. } => acc
                .saturating_add(48)
                .saturating_add(estimate_expr_wasm_weight(value)),
            _ => acc.saturating_add(96),
        }),
        ExprIr::CallNamed { args, .. } => args.iter().fold(112usize, |acc, arg| {
            acc.saturating_add(estimate_expr_wasm_weight(arg))
        }),
        ExprIr::CallIndirect {
            callee,
            this_arg,
            args,
            ..
        } => {
            let base = 128usize
                .saturating_add(estimate_expr_wasm_weight(callee))
                .saturating_add(this_arg.as_deref().map_or(0, estimate_expr_wasm_weight));
            args.iter().fold(base, |acc, arg| {
                acc.saturating_add(estimate_expr_wasm_weight(arg))
            })
        }
        ExprIr::GuardedInlineCall(inline) => {
            let mut total = 160usize.saturating_add(estimate_expr_wasm_weight(&inline.callee));
            for param in &inline.parameters {
                total = total.saturating_add(estimate_expr_wasm_weight(&param.arg));
            }
            for arg in &inline.fallback_args {
                total = total.saturating_add(estimate_expr_wasm_weight(arg));
            }
            for stmt in &inline.body {
                total = total.saturating_add(estimate_statement_wasm_weight(stmt));
            }
            total
        }
        ExprIr::JsonStringifyPlainObject(json) => {
            let base = 128usize
                .saturating_add(estimate_expr_wasm_weight(&json.callee))
                .saturating_add(estimate_expr_wasm_weight(&json.json_receiver));
            json.entries.iter().fold(base, |acc, (_, value)| {
                acc.saturating_add(48)
                    .saturating_add(estimate_expr_wasm_weight(value))
            })
        }
        ExprIr::ConstantTableLookup(lookup) => {
            let mut total = 96usize.saturating_add(estimate_expr_wasm_weight(&lookup.key));
            if let scriptw_ir::ConstantTableLookupKindIr::HasOwn {
                callee,
                object_receiver,
            } = &lookup.kind
            {
                total = total
                    .saturating_add(estimate_expr_wasm_weight(callee))
                    .saturating_add(estimate_expr_wasm_weight(object_receiver));
            }
            lookup.entries.iter().fold(total, |acc, (_, value)| {
                acc.saturating_add(32)
                    .saturating_add(estimate_expr_wasm_weight(value))
            })
        }
        ExprIr::CallMethod {
            receiver,
            key,
            args,
        } => {
            let base = 128usize
                .saturating_add(estimate_expr_wasm_weight(receiver))
                .saturating_add(estimate_key_wasm_weight(key));
            args.iter().fold(base, |acc, arg| {
                acc.saturating_add(estimate_expr_wasm_weight(arg))
            })
        }
        ExprIr::Construct { callee, args, .. } => {
            let base = 128usize.saturating_add(estimate_expr_wasm_weight(callee));
            args.iter().fold(base, |acc, arg| {
                acc.saturating_add(estimate_expr_wasm_weight(arg))
            })
        }
        ExprIr::StringConcat { lhs, rhs } => 44usize
            .saturating_add(estimate_expr_wasm_weight(lhs))
            .saturating_add(estimate_expr_wasm_weight(rhs)),
        ExprIr::BinaryNumber { lhs, rhs, .. }
        | ExprIr::CoerciveBinaryNumber { lhs, rhs, .. }
        | ExprIr::CoerciveAdd { lhs, rhs }
        | ExprIr::BitwiseNumeric { lhs, rhs, .. }
        | ExprIr::CompareNumber { lhs, rhs, .. }
        | ExprIr::CompareValue { lhs, rhs, .. }
        | ExprIr::StrictEquality { lhs, rhs, .. }
        | ExprIr::LooseEquality { lhs, rhs, .. }
        | ExprIr::LogicalShortCircuit { lhs, rhs, .. }
        | ExprIr::Comma { lhs, rhs }
        | ExprIr::In { lhs, rhs }
        | ExprIr::InstanceOf { lhs, rhs }
        | ExprIr::AssertSameValue {
            actual: lhs,
            expected: rhs,
            ..
        } => 64usize
            .saturating_add(estimate_expr_wasm_weight(lhs))
            .saturating_add(estimate_expr_wasm_weight(rhs)),
        ExprIr::UnaryPlus { expr }
        | ExprIr::UnaryMinusNumeric { expr }
        | ExprIr::UnaryBitwiseNumeric { expr, .. }
        | ExprIr::Void { expr }
        | ExprIr::DeleteValue { expr }
        | ExprIr::TypeOf { expr }
        | ExprIr::LogicalNot { expr }
        | ExprIr::StringFromCharCode { code: expr } => {
            40usize.saturating_add(estimate_expr_wasm_weight(expr))
        }
        ExprIr::Conditional {
            condition,
            then_expr,
            else_expr,
        } => 64usize
            .saturating_add(estimate_expr_wasm_weight(condition))
            .saturating_add(estimate_expr_wasm_weight(then_expr))
            .saturating_add(estimate_expr_wasm_weight(else_expr)),
        ExprIr::SpecOperation { operands, .. } => operands.iter().fold(48usize, |acc, op| {
            acc.saturating_add(estimate_expr_wasm_weight(op))
        }),
        _ => 96,
    }
}

impl<'a> FunctionBuilder<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new_main_body_chunk(
        schema: &'a RuntimeSchema,
        script: &'a ScriptIr,
        owned_env_bindings: &'a [OwnedEnvBindingIr],
        strings: &'a StringPool,
        functions: &'a FunctionMetaRegistry,
        uses_heap: bool,
        runtime_bootstrap_plan: RuntimeBootstrapPlan,
        runtime_helper_base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
    ) -> Self {
        Self::new_body_chunk(
            schema,
            &script.body,
            &[],
            owned_env_bindings,
            &[],
            strings,
            functions,
            None,
            None,
            FunctionFlavor::Ordinary,
            FunctionArgumentsProtocol::script_main(),
            script.strict,
            None,
            Some(&script.global_bindings),
            uses_heap,
            BodyChunkRole::Main,
            runtime_bootstrap_plan,
            runtime_helper_base,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn new_prepared_script_body_chunk(
        schema: &'a RuntimeSchema,
        unit: &'a PreparedScriptUnit,
        owned_env_bindings: &'a [OwnedEnvBindingIr],
        strings: &'a StringPool,
        functions: &'a FunctionMetaRegistry,
        uses_heap: bool,
        runtime_bootstrap_plan: RuntimeBootstrapPlan,
        runtime_helper_base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
    ) -> Self {
        let entry = &functions
            .get(&unit.id.function_id())
            .expect("prepared Script has its planned entry")
            .entry;
        Self::new_body_chunk(
            schema,
            &unit.body,
            &[],
            owned_env_bindings,
            &[],
            strings,
            functions,
            Some(unit.id.function_id()),
            Some(unit.id.function_id()),
            FunctionFlavor::Ordinary,
            FunctionArgumentsProtocol::script_main(),
            unit.strict,
            None,
            Some(&unit.global_bindings),
            uses_heap,
            BodyChunkRole::PreparedScript(unit, entry),
            runtime_bootstrap_plan,
            runtime_helper_base,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn new_function_body_chunk(
        schema: &'a RuntimeSchema,
        function: &'a FunctionIr,
        owned_env_bindings: &'a [OwnedEnvBindingIr],
        global_bindings: &'a GlobalBindingPlan,
        strings: &'a StringPool,
        functions: &'a FunctionMetaRegistry,
        uses_heap: bool,
        runtime_bootstrap_plan: RuntimeBootstrapPlan,
        runtime_helper_base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
    ) -> Self {
        let entry = &functions
            .get(&function.id)
            .expect("user function has its planned entry")
            .entry;
        Self::new_body_chunk(
            schema,
            &function.body,
            function.params.as_slice(),
            owned_env_bindings,
            function.captured_bindings.as_slice(),
            strings,
            functions,
            Some(function.id.clone()),
            Some(function.binding_cell_proof_owner().to_owned()),
            function.protocol.flavor(),
            FunctionArgumentsProtocol::strict_internal_callable(),
            function.strict,
            function.activation_self_binding_name().map(str::to_owned),
            Some(global_bindings),
            uses_heap,
            BodyChunkRole::OrdinaryFunction(entry),
            runtime_bootstrap_plan,
            runtime_helper_base,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn new_body_chunk(
        schema: &'a RuntimeSchema,
        body: &'a BlockIr,
        params: &'a [FunctionParamIr],
        owned_env_bindings: &'a [OwnedEnvBindingIr],
        captured_bindings: &'a [scriptw_ir::CapturedBindingIr],
        strings: &'a StringPool,
        functions: &'a FunctionMetaRegistry,
        function_id: Option<FunctionId>,
        binding_cell_proof_owner: Option<FunctionId>,
        function_flavor: FunctionFlavor,
        function_arguments_protocol: FunctionArgumentsProtocol,
        strict: bool,
        self_binding_name: Option<String>,
        script_global_bindings: Option<&'a GlobalBindingPlan>,
        uses_heap: bool,
        role: BodyChunkRole<'a>,
        runtime_bootstrap_plan: RuntimeBootstrapPlan,
        runtime_helper_base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
    ) -> Self {
        let parameter_types = schema.signature(role.signature()).parameters().to_vec();
        let mut owned_body = Function::with_parameters(
            LocalDeclarations::from_types(std::iter::empty()),
            parameter_types,
        );
        let current_environment = schema
            .reserve_gc_local::<Environment, Nullable>(&mut owned_body)
            .initialize_null(schema, &mut owned_body);
        let current_private_environment = schema
            .reserve_gc_local::<PrivateEnvironment, Nullable>(&mut owned_body)
            .initialize_null(schema, &mut owned_body);
        let source_global_environment = schema
            .reserve_gc_local::<Environment, Nullable>(&mut owned_body)
            .initialize_null(schema, &mut owned_body);
        let completion = schema.reserve_completion(&mut owned_body);
        completion.initialize(&mut owned_body);
        Self {
            schema,
            owned_body: Some(owned_body),
            current_environment,
            source_global_environment,
            current_private_environment,
            direct_eval_context: None,
            completion,
            local_bindings: Vec::new(),
            bounded_inductions: Vec::new(),
            body_entry_locals: None,
            entry_program: None,
            source_activation: None,
            helper_function_context: None,
            helper_execution_realm: None,
            bootstrap_realm: None,
            body,
            template_source_body: None,
            template_source_execution: None,
            module_prelude_id: None,
            script_entry_after_prelude_id: None,
            global_prelude_phase: None,
            params,
            owned_env_bindings,
            eval_environment: None,
            captured_bindings,
            strings,
            functions,
            binding_cell_proof_owner,
            function_id,
            function_flavor,
            function_arguments_protocol,
            numeric_body: None,
            builtin_entry_guard: None,
            strict_arguments_projection: None,
            projected_arguments: None,
            instanceof_run: None,
            lexical_derived_activation: None,
            is_derived_constructor: false,
            strict,
            self_binding_name,
            script_global_bindings,
            uses_heap,
            completion_exit: CompletionExit::for_return_abi(ReturnAbi::MultiValue),
            function_return_abi: FunctionReturnAbi::Completion,
            module_state: FunctionModuleState::ProgramInitialize,
            body_chunk: Some(role),
            body_chunk_plan: None,
            hoisted_vars: Vec::new(),
            binding_scopes: Vec::new(),
            instantiated_activation_slots: Default::default(),
            root_cell_tables: Default::default(),
            inline_indexed_callee_sites: 0,
            deferred_ordinary_define_flag: None,
            active_partial_descriptor: None,
            emitted_local_count: 0,
            environment_depth: 0,
            control_stack: Vec::new(),
            deadline_polls: DeadlinePolls::Runtime,
            breakable_stack: Vec::new(),
            loop_stack: Vec::new(),
            label_stack: Vec::new(),
            throw_handler_stack: Vec::new(),
            finally_stack: Vec::new(),
            js_throw_catch_regions: Vec::new(),
            generator_finalizer_depth: 0,
            statement_list_value_context: None,
            checked_async_generator_environment_owner: None,
            checked_async_generator_resource_owner: None,
            async_generator_resume_environment_plan: None,
            runtime_bootstrap_plan,
            runtime_helper_base,
            outline_string_equality: true,
            outline_number_to_string: true,
            outline_string_to_number: true,
            outline_value_to_string: true,
            outline_value_to_number: true,
            outline_value_to_numeric: true,
            outline_packed_eq_unpack: true,
            is_source_body: true,
            object_write_strict_flag_local: None,
            active_json_syntax_error_target: None,
        }
    }

    /// Emits sequential calls to every planned chunk of a top-level script
    /// (`Main` or `PreparedScript`), threading `self.completion.value()` across
    /// chunks to preserve ECMA-262 `UpdateEmpty` semantics and propagating any
    /// `Throw` straight to the active main job checkpoint / caller return.
    pub(super) fn emit_script_body_chunk_calls(
        &mut self,
        plan: &AssignedSplitBodyPlan,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        for chunk in &plan.chunks {
            let _ = self.current_environment.load(schema, function);
            let _ = self.current_private_environment.load(schema, function);
            let _ = self.current_program().reference(schema, function);
            self.completion.value().emit(function);
            chunk.index.emit_call(function);
            self.completion.value().store_call_result(
                self.completion.kind(),
                self.completion.target(),
                function,
            );
            self.emit_propagate_current_throw_if_needed(function);
        }
        Ok(())
    }

    /// Emits sequential calls to every planned chunk of an ordinary function
    /// body, branching straight to `source_activation_epilogue` (or returning)
    /// on any `Return` or `Throw` completion without altering the JS activation
    /// depth counter.
    pub(super) fn emit_function_body_chunk_calls(
        &mut self,
        plan: &AssignedSplitBodyPlan,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        for chunk in &plan.chunks {
            let context = self
                .current_function_context()
                .expect("ordinary function owns its FunctionContext");
            let _ = context.load(schema, function);
            let _ = self.current_environment.load(schema, function);
            let _ = self.current_private_environment.load(schema, function);
            let _ = self.current_program().reference(schema, function);
            chunk.index.emit_call(function);
            self.completion.value().store_call_result(
                self.completion.kind(),
                self.completion.target(),
                function,
            );
            self.completion.kind().load(function);
            function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
            function.instruction(&Instruction::I32Ne);
            self.open_frame(ControlFrameKind::If, function);
            self.emit_return_current_completion(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        Ok(())
    }

    /// Compiles one statement-boundary chunk of `Main` or `PreparedScript`.
    pub(super) fn compile_script_body_chunk(
        &mut self,
        chunk: &AssignedBodyChunk,
    ) -> Result<Function, EmitError> {
        let mut function = self.take_owned_body();
        if self.uses_heap {
            self.deadline_polls = DeadlinePolls::Source;
        }
        self.emit_deadline_poll(&mut function);
        let schema = self.runtime_schema();
        let env = schema.parameter_gc::<Environment, Nullable>(0, &mut function);
        let private_env = schema.parameter_gc::<PrivateEnvironment, Nullable>(1, &mut function);
        let program_param = schema.parameter_gc::<ProgramInstance, NonNullable>(2, &mut function);
        let prev_value = schema.parameter_value(3, &mut function);
        self.replace_current_environment(env.load(schema, &mut function), &mut function);
        self.replace_current_private_environment(
            private_env.load(schema, &mut function),
            &mut function,
        );
        let program = ProgramInstanceLocals::bind(
            schema,
            program_param.load(schema, &mut function),
            &mut function,
        );
        self.bind_entry_program(program, &mut function);
        self.completion.set_normal(&prev_value, &mut function);
        prev_value.clear(&mut function);

        let body = self.body;
        let statements = &body.statements[chunk.range.clone()];
        self.push_scope();
        self.bind_chunk_entry_scope(chunk, &mut function);
        self.initialize_direct_lexical_bindings(statements, &mut function);
        let chunk_throw = self.open_frame(ControlFrameKind::Block, &mut function);
        self.throw_handler_stack.push(chunk_throw);
        let js_catch = self.open_js_throw_catch_region(chunk_throw, &mut function);
        self.compile_statement_slice(statements, &mut function)?;
        self.close_js_throw_catch_region(js_catch, &mut function);
        let popped = self.throw_handler_stack.pop();
        debug_assert_eq!(popped, Some(chunk_throw));
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        self.emit_clear_private_argument_lists_in_scope(&mut function)?;
        self.pop_scope();

        self.completion.emit(&mut function);
        let exit = function.begin_exit();
        self.clear_body_entry_roots(&exit, &mut function);
        exit.end(&mut function);
        Ok(self.finish_function(function))
    }

    /// Compiles one statement-boundary chunk of an ordinary function body.
    pub(super) fn compile_function_body_chunk(
        &mut self,
        chunk: &AssignedBodyChunk,
    ) -> Result<Function, EmitError> {
        let mut function = self.take_owned_body();
        if self.uses_heap {
            self.deadline_polls = DeadlinePolls::Source;
        }
        self.emit_deadline_poll(&mut function);
        let schema = self.runtime_schema();
        let context_param = schema.parameter_gc::<FunctionContext, NonNullable>(0, &mut function);
        let env = schema.parameter_gc::<Environment, Nullable>(1, &mut function);
        let private_env = schema.parameter_gc::<PrivateEnvironment, Nullable>(2, &mut function);
        let program_param = schema.parameter_gc::<ProgramInstance, NonNullable>(3, &mut function);
        self.helper_function_context = Some(
            schema
                .reserve_gc_local::<FunctionContext, NonNullable>(&mut function)
                .initialize(context_param.load(schema, &mut function), &mut function),
        );
        self.replace_current_environment(env.load(schema, &mut function), &mut function);
        self.replace_current_private_environment(
            private_env.load(schema, &mut function),
            &mut function,
        );
        let program = ProgramInstanceLocals::bind(
            schema,
            program_param.load(schema, &mut function),
            &mut function,
        );
        self.bind_entry_program(program, &mut function);
        self.completion.initialize(&mut function);

        let body = self.body;
        let statements = &body.statements[chunk.range.clone()];
        self.push_scope();
        self.bind_chunk_entry_scope(chunk, &mut function);
        self.initialize_direct_lexical_bindings(statements, &mut function);
        let chunk_throw = self.open_frame(ControlFrameKind::Block, &mut function);
        self.throw_handler_stack.push(chunk_throw);
        let js_catch = self.open_js_throw_catch_region(chunk_throw, &mut function);
        self.compile_statement_slice(statements, &mut function)?;
        self.close_js_throw_catch_region(js_catch, &mut function);
        let popped = self.throw_handler_stack.pop();
        debug_assert_eq!(popped, Some(chunk_throw));
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        self.emit_clear_private_argument_lists_in_scope(&mut function)?;
        self.pop_scope();

        self.completion.emit(&mut function);
        let exit = function.begin_exit();
        self.clear_helper_function_context(&mut function);
        self.clear_body_entry_roots(&exit, &mut function);
        exit.end(&mut function);
        Ok(self.finish_function(function))
    }

    fn bind_chunk_entry_scope(&mut self, chunk: &AssignedBodyChunk, function: &mut Function) {
        self.bind_captured_bindings(function);
        {
            let scope = self
                .binding_scopes
                .last_mut()
                .expect("binding scope stack must exist");
            for binding in self.owned_env_bindings {
                scope.insert(
                    binding.name.clone(),
                    BindingStorage::EnvSlot {
                        slot: binding.slot,
                        hops: 0,
                    },
                );
            }
        }
        for name in &chunk.chunk_local_vars {
            let storage = self.allocate_initialized_var_binding(function);
            self.initialize_binding_undefined(storage, function);
            self.binding_scopes
                .last_mut()
                .expect("binding scope stack must exist")
                .insert(name.clone(), storage);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write;

    #[test]
    fn plans_large_ordinary_function_body_chunks() {
        let mut source = String::from(
            "function big(seed, mode) {\n\
             let acc = seed;\n\
             const mult = 3;\n\
             var total = 0;\n\
             var constErr = '';\n",
        );
        for i in 0..750 {
            let _ = writeln!(
                source,
                "var t{i} = {i}; if (t{i} >= 0) {{ acc = acc + 1; total = total + 1; }}"
            );
            if i == 250 {
                source.push_str("if (mode === 1) { return acc * mult + total; }\n");
            }
            if i == 500 {
                source
                    .push_str("if (mode === 2) { throw new RangeError('mid-fn-throw:' + acc); }\n");
            }
        }
        source.push_str(
            "try { mult = 99; } catch (e) { constErr = e.name; }\n\
             return acc * mult + total + (constErr === 'TypeError' ? 1 : 0);\n\
             }\n\
             var r0 = big(10, 0);\n",
        );
        let parsed = scriptw_front::parse(&source, scriptw_front::ParseOptions::script()).unwrap();
        let script = scriptw_ir::lower(&parsed).script.unwrap();
        let big = script
            .functions
            .iter()
            .find(|f| f.name == "big")
            .expect("big");
        let functions_by_id: HashMap<&str, &FunctionIr> = script
            .functions
            .iter()
            .map(|function| (function.id.as_str(), function))
            .collect();
        let plan = plan_ordinary_function_body(
            &UserFunctionActivationPlan::for_function(big).unwrap(),
            &functions_by_id,
        )
        .unwrap()
        .expect("large ordinary function body must plan statement chunks");
        assert!(plan.chunks.len() > 1);
    }
}
