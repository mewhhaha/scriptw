//! Closure proof for a fresh script Realm. Values may circulate freely among
//! audited user functions. Ambient namespaces and native method values may
//! only enter as the callee of an admitted operation. In particular a dynamic
//! read of a dictionary can retrieve an inherited Object.prototype function:
//! the caller must either consume it as a primitive or prove an own hit.
use scriptw_ir::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

mod expressions;
mod statements;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ProgramLegacyReflectionAudit {
    Observable,
    Unobservable(Arc<ClosedScript>),
}

/// A closed script and its winning global function declarations with no possible
/// later writer. Only a read from the Global Environment can use these targets.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct ClosedScript {
    stable_globals: BTreeMap<String, FunctionId>,
}

impl ClosedScript {
    pub(crate) fn stable_global(&self, name: &str) -> Option<&FunctionId> {
        self.stable_globals.get(name)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ProgramUse {
    Standalone,
    Embeddable,
    RootedSnapshot,
}

impl ProgramLegacyReflectionAudit {
    pub(crate) fn for_program(program: &ProgramIr, usage: ProgramUse) -> Self {
        match usage {
            ProgramUse::Standalone => {}
            ProgramUse::Embeddable | ProgramUse::RootedSnapshot => return Self::Observable,
        }
        let Some(script) = &program.script else {
            return Self::Observable;
        };
        if program.goal != scriptw_front::ParseGoal::Script
            || program.modules.is_some()
            || !script.foreign_modules.modules().is_empty()
            || script.eval_environment.is_some()
            || script.module_prelude.is_some()
            || script.script_entry_after_prelude.is_some()
            || !script.prepared_scripts.is_empty()
            || !script.prepared_dynamic_functions.is_empty()
            || script
                .host_builtins
                .iter()
                .any(|b| *b != HostBuiltinId::Print)
        {
            return Self::Observable;
        }
        let mut audit = Audit {
            script,
            origins: BTreeMap::new(),
            obligations: Vec::new(),
            intrinsic_reads: BTreeSet::new(),
            written_names: BTreeSet::new(),
            guarded_table_keys: Vec::new(),
            unwritten_guarded_keys: BTreeSet::new(),
        };
        for global in &script.global_bindings {
            if global.declarations.is_declared() {
                audit.record(&global.name, Origin::Other);
            }
        }
        for implicit in [
            "arguments",
            LEXICAL_ARGUMENTS_NAME,
            LEXICAL_THIS_NAME,
            LEXICAL_NEW_TARGET_NAME,
        ] {
            audit.record(implicit, Origin::Other);
        }
        if audit.block(&script.body)
            && script.functions.iter().all(|f| {
                audit.function(f)
                    && f.builtin_entry
                        .as_ref()
                        .is_none_or(|pair| audit.function(pair.partner()))
            })
            && audit
                .intrinsic_reads
                .iter()
                .all(|name| !audit.origins.contains_key(name))
            && audit
                .obligations
                .iter()
                .all(|(name, required)| audit.origins.get(name) == Some(required))
            && audit
                .unwritten_guarded_keys
                .iter()
                .all(|name| !audit.written_names.contains(name))
        {
            let stable_globals = script
                .global_bindings
                .entry_declarations()
                .filter_map(|binding| {
                    let GlobalPropertyInitializerIr::SourceFunction(id) = &binding.initializer
                    else {
                        return None;
                    };
                    let name = &binding.name;
                    // Array methods can write numeric indices and length implicitly.
                    // Exclude the ambient native/property names, lexical shadows and
                    // mixed var/function declarations even if their writes look local.
                    (binding.declarations == GlobalDeclarationSetIr::Function
                        && !script.global_bindings.lexical_bindings().contains_key(name)
                        && name.starts_with(|c: char| c.is_ascii_alphabetic())
                        && name != "length"
                        && audit.data_key(name)
                        && audit.definition_key(name)
                        && !audit.written_names.contains(name))
                    .then(|| (name.clone(), id.clone()))
                })
                .collect();
            Self::Unobservable(Arc::new(ClosedScript { stable_globals }))
        } else {
            Self::Observable
        }
    }

    pub(crate) fn closed_script(&self) -> Option<&Arc<ClosedScript>> {
        match self {
            Self::Observable => None,
            Self::Unobservable(script) => Some(script),
        }
    }

    pub(crate) fn is_unobservable(&self) -> bool {
        matches!(self, Self::Unobservable(_))
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
enum Origin {
    Dictionary,
    Numeric,
    Other,
}

struct Audit<'a> {
    script: &'a ScriptIr,
    // Intersect all definitions of a storage spelling across all scopes and
    // activations, including parameters, captured writes and loop heads.
    origins: BTreeMap<String, Origin>,
    obligations: Vec<(String, Origin)>,
    intrinsic_reads: BTreeSet<String>,
    written_names: BTreeSet<String>,
    guarded_table_keys: Vec<(String, String)>,
    unwritten_guarded_keys: BTreeSet<String>,
}

static NATIVE_KEYS: std::sync::LazyLock<BTreeSet<&'static str>> = std::sync::LazyLock::new(|| {
    StandardBuiltinId::all_functions()
        .iter()
        .flat_map(|b| {
            let property = b.debug_name().split_once(".prototype.").map(|(_, key)| key);
            [b.native_function_name(), property].into_iter().flatten()
        })
        .filter(|name| *name != "length")
        .collect()
});
impl Audit<'_> {
    fn record(&mut self, name: &str, origin: Origin) {
        self.origins
            .entry(name.to_owned())
            .and_modify(|previous| {
                if *previous != origin {
                    *previous = Origin::Other
                }
            })
            .or_insert(origin);
    }

    fn require(&mut self, name: &str, origin: Origin) -> bool {
        self.obligations.push((name.to_owned(), origin));
        true
    }

    fn function(&mut self, f: &FunctionIr) -> bool {
        if !matches!(
            f.protocol,
            FunctionProtocolIr::OrdinaryCallOnly
                | FunctionProtocolIr::OrdinaryCallAndConstruct
                | FunctionProtocolIr::Arrow
        ) || f.captures_lexical_this
            || f.captured_bindings.iter().any(|b| b.name != b.source_name)
            || f.class_element_execution_kind != ClassElementExecutionKind::None
            || f.eval_environment.is_some()
            || f.class_instance_element_plan.is_some()
            || f.resumable_plan.is_some()
            || f.generator_plan.is_some()
        {
            return false;
        }
        if !f.name.is_empty() {
            self.record(&f.name, Origin::Other);
        }
        for param in &f.params {
            self.record(&param.name, Origin::Other);
            for name in param.bound_names() {
                self.record(name, Origin::Other);
            }
            if param
                .default_init
                .as_ref()
                .is_some_and(|init| !self.value(init))
            {
                return false;
            }
        }
        self.block(&f.body)
    }

    fn source_global(&self, name: &str) -> bool {
        self.script.global_bindings.get(name).is_some_and(|b| {
            matches!(
                b.initializer,
                GlobalPropertyInitializerIr::SourceFunction(_)
            )
        })
    }

    // Ordinary data accesses cannot retrieve a native function as first-class
    // data. Reject prototype traversal, stack inspection and legacy accessors
    // independently of the builtin catalogue (they need not be methods).
    fn data_key(&self, name: &str) -> bool {
        !matches!(
            name,
            "caller"
                | "arguments"
                | "callee"
                | "prototype"
                | "__proto__"
                | "constructor"
                | "stack"
                | "toJSON"
                | "then"
        ) && !NATIVE_KEYS.contains(name)
    }

    fn definition_key(&self, name: &str) -> bool {
        // A data property may shadow an ordinary prototype method. Coercion
        // and serialization hooks have implicit call sites and must stay intact.
        !matches!(
            name,
            "caller"
                | "arguments"
                | "callee"
                | "prototype"
                | "__proto__"
                | "constructor"
                | "stack"
                | "toJSON"
                | "toString"
                | "toLocaleString"
                | "valueOf"
                | "join"
                | "then"
        )
    }
}
