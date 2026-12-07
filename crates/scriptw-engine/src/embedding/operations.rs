//! Operations execute compiler-emitted bridges using the owning Realm/program.
use super::async_host::ForeignAsyncSettlement;
mod concrete_function;
use concrete_function::{check_bridge, CompletionFunc};
mod http_request;
pub use http_request::{HttpRequestArguments, HttpRequestEntry};

use super::foreign_host::copy_array;
use super::values::{dynamic_completion, retained_completion, retained_value};
use super::*;
use scriptw_aot_wasm::{
    check_gc_main_completion, GcHostField, GcHostValue, EMBEDDING_BYTES,
    EMBEDDING_CHECKPOINT_QUEUE_HEADS, EMBEDDING_OWNED_BYTES,
};
use wasmtime::{
    ArrayRef, ArrayRefPre, ArrayType, EqRef, Func, Global, OwnedRooted, Rooted, StorageType,
    StructRef, StructRefPre, Val,
};

/// A JavaScript call argument supplied by the host. Strings and byte slices
/// are copied into fresh guest values in the call's owning Store.
#[derive(Clone, Copy, Debug)]
pub enum HostArgument<'a> {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    String(&'a str),
    /// Copy bytes into a new mutable `Uint8Array`.
    Bytes(&'a [u8]),
    Value(&'a JsValue),
}

/// Store-local bridge handles. The typed bridges and their GC allocators
/// are resolved lazily on first use.
pub(super) struct Bridges {
    call: OnceLock<CallBridge>,
    string: OnceLock<StringBridge>,
    bytes: OnceLock<BytesBridge>,
    checkpoint: OnceLock<CheckpointBridge>,
    checkpoint_queue_heads: OnceLock<Option<[Global; 4]>>,
    promise_export: Option<(wasmtime::ModuleExport, usize)>,
    promise: OnceLock<Option<(Func, usize)>>,
    realm_export: Option<wasmtime::ModuleExport>,
    realm: OnceLock<Option<Global>>,
    pub(super) module_status: Option<WasmtimeExtern>,
    pub(super) prelude_phase: Option<Global>,
}

struct StringBridge {
    function: CompletionFunc,
    array: ArrayRefPre,
}

enum BytesBridge {
    Owned {
        function: CompletionFunc,
        array: ArrayRefPre,
    },
    Copies {
        function: CompletionFunc,
        array: ArrayRefPre,
    },
}

struct CheckpointBridge {
    function: CompletionFunc,
}

/// `scriptw.embed.call`'s exact parameters: callee and receiver as
/// (tag, scalar, eqref) values, the canonical argument array, then the entry
/// Realm, its global Environment and the defining program.
type CallParameters = (
    i32,
    i64,
    Option<Rooted<EqRef>>,
    i32,
    i64,
    Option<Rooted<EqRef>>,
    Rooted<ArrayRef>,
    Rooted<EqRef>,
    Option<Rooted<EqRef>>,
    Rooted<EqRef>,
);

/// The call bridge retains its canonical guest array and element allocators.
struct CallBridge {
    function: CompletionFunc,
    arguments: ArrayRefPre,
    stored: StructRefPre,
    /// One empty argument array allocated on the first zero-argument call.
    /// A zero-length Wasm GC array has no element a callee could write, and
    /// nothing compares argument arrays by identity. R itself shares one
    /// empty `ValueArray` for every argument-free entry.
    no_arguments: OnceLock<OwnedRooted<ArrayRef>>,
}

impl Bridges {
    pub(super) fn new(
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        program: &Instance,
        modules: &wasm_runtime_link::WasmModules,
    ) -> Self {
        let promise_export = modules
            .roots_embed_promise_export()
            .map(|(export, results)| (*export, results));
        let realm_export = modules.roots_snapshot_entry_realm_export().copied();
        let module_status = modules
            .program_module_status_export()
            .and_then(|export| program.get_module_export(&mut *store, export));
        let prelude_phase = modules
            .program_prelude_phase_export()
            .and_then(|export| program.get_module_export(&mut *store, export))
            .and_then(WasmtimeExtern::into_global);
        Bridges {
            call: OnceLock::new(),
            string: OnceLock::new(),
            bytes: OnceLock::new(),
            checkpoint: OnceLock::new(),
            checkpoint_queue_heads: OnceLock::new(),
            promise_export,
            promise: OnceLock::new(),
            realm_export,
            realm: OnceLock::new(),
            module_status,
            prelude_phase,
        }
    }

    fn promise(
        &self,
        roots: &Instance,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
    ) -> Option<(Func, usize)> {
        *self.promise.get_or_init(|| {
            let (export, results) = self.promise_export?;
            roots
                .get_module_export(&mut *store, &export)
                .and_then(WasmtimeExtern::into_func)
                .map(|function| (function, results))
        })
    }

    fn realm(
        &self,
        roots: &Instance,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
    ) -> Option<Global> {
        *self.realm.get_or_init(|| {
            let export = self.realm_export?;
            roots
                .get_module_export(&mut *store, &export)
                .and_then(WasmtimeExtern::into_global)
        })
    }

    /// Whether the call bridge has been typed and retained.
    #[cfg(test)]
    pub(super) fn has_typed_call(&self) -> bool {
        self.call.get().is_some()
    }

    /// Whether the promise/realm exports have been resolved against `roots`.
    #[cfg(all(test, feature = "compiler"))]
    pub(super) fn has_resolved_lazy_roots(&self) -> bool {
        self.promise.get().is_some() || self.realm.get().is_some()
    }
}

impl CallBridge {
    fn new(
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        function: Func,
    ) -> Result<Self, EngineError> {
        let ty = function.ty(&*store);
        let arguments: ArrayType = ty
            .params()
            .nth(6)
            .and_then(|p| {
                p.as_ref()
                    .and_then(|r| r.heap_type().as_concrete_array())
                    .cloned()
            })
            .ok_or_else(|| EngineError::new("embedding call has no canonical argument array"))?;
        let StorageType::ValType(ValType::Ref(element)) = arguments.element_type() else {
            return Err(EngineError::new(
                "embedding argument array has wrong storage",
            ));
        };
        let stored = element
            .heap_type()
            .as_concrete_struct()
            .cloned()
            .ok_or_else(|| EngineError::new("embedding argument is not a StoredValue"))?;
        let function = CompletionFunc::new::<CallParameters>(&*store, function)
            .map_err(|error| EngineError::new(format!("embedding call signature: {error:#}")))?;
        Ok(CallBridge {
            function,
            arguments: ArrayRefPre::new(&mut *store, arguments),
            stored: StructRefPre::new(&mut *store, stored),
            no_arguments: OnceLock::new(),
        })
    }

    fn empty_arguments(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
    ) -> Result<Rooted<ArrayRef>, EngineError> {
        if let Some(empty) = self.no_arguments.get() {
            return Ok(empty.to_rooted(&mut *store));
        }
        let empty =
            ArrayRef::new_fixed(&mut *store, &self.arguments, &[]).map_err(embedded_error)?;
        let owned = empty.to_owned_rooted(&mut *store).map_err(embedded_error)?;
        let _ = self.no_arguments.set(owned);
        Ok(empty)
    }
}

/// The entry Realm, its global Environment and its defining program, as
/// rooted in one operation's scope.
type EntryRoots = (Rooted<EqRef>, Option<Rooted<EqRef>>, Rooted<EqRef>);

/// The entry Realm, its global Environment and the defining program that
/// every retained operation enters, resolved once after `main` has run.
///
/// None of them can change afterwards. R publishes its entry Realm root only
/// while that root is still null (`retain_snapshot_realm`); CreateRealm
/// installs a Realm's global Environment once; and a Store admits exactly one
/// P/R pair (`StorePhase`), whose P installs its Module graph in the entry
/// Realm once (a second install traps) and, without a source compiler in an
/// embedding Store, no other program can prepend a graph. Re-reading them
/// per call through the host GC API re-derived every field's type and was
/// the largest part of an exported call. `OwnedRooted` keeps them alive and
/// current across moving collections and needs no Store to drop.
pub(super) struct EntryContext {
    realm: OwnedRooted<EqRef>,
    environment: Option<OwnedRooted<EqRef>>,
    program: OwnedRooted<EqRef>,
}

impl EntryContext {
    pub(super) fn resolve(
        bridges: &Bridges,
        roots: &Instance,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
    ) -> Result<Self, EngineError> {
        let (realm, environment, program) = resolve_entry(bridges, roots, store)?;
        let mut owned = |reference: Rooted<EqRef>| {
            reference
                .to_owned_rooted(&mut *store)
                .map_err(embedded_error)
        };
        Ok(EntryContext {
            realm: owned(realm)?,
            environment: environment.map(&mut owned).transpose()?,
            program: owned(program)?,
        })
    }

    fn to_rooted(&self, store: &mut impl AsContextMut<Data = WasmStoreState>) -> EntryRoots {
        (
            self.realm.to_rooted(&mut *store),
            self.environment
                .as_ref()
                .map(|environment| environment.to_rooted(&mut *store)),
            self.program.to_rooted(&mut *store),
        )
    }

    /// Whether a fresh read of the Realm root and its fields still yields
    /// exactly the retained objects.
    fn is_current(
        &self,
        bridges: &Bridges,
        roots: &Instance,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
    ) -> Result<bool, EngineError> {
        let (realm, environment, program) = resolve_entry(bridges, roots, store)?;
        let store = store.as_context();
        let same = |retained: &OwnedRooted<EqRef>, live: &Rooted<EqRef>| {
            Rooted::<EqRef>::ref_eq(&store, retained, live).map_err(embedded_error)
        };
        let environment = match (&self.environment, &environment) {
            (None, None) => true,
            (Some(retained), Some(live)) => same(retained, live)?,
            _ => false,
        };
        Ok(environment && same(&self.realm, &realm)? && same(&self.program, &program)?)
    }
}

/// Read the entry Realm root, its Module graph's defining program and its
/// global Environment through the host GC API.
fn resolve_entry(
    bridges: &Bridges,
    roots: &Instance,
    store: &mut impl AsContextMut<Data = WasmStoreState>,
) -> Result<EntryRoots, EngineError> {
    let realm = bridges
        .realm(roots, store)
        .ok_or_else(|| EngineError::new("compiled program has no embedding Realm root"))?
        .get(&mut *store);
    let realm =
        eqref(store, realm)?.ok_or_else(|| EngineError::new("entry Realm was not initialized"))?;
    let graph_field = wasm_gc_completion::field(store, realm, GcHostField::RealmModules)?;
    let graph = eqref(store, graph_field)?
        .ok_or_else(|| EngineError::new("entry Realm has no Module graph"))?;
    let program_field = wasm_gc_completion::field(store, graph, GcHostField::ModuleGraphProgram)?;
    let program = eqref(store, program_field)?
        .ok_or_else(|| EngineError::new("Module graph has no defining program"))?;
    let environment_field =
        wasm_gc_completion::field(store, realm, GcHostField::RealmGlobalEnvironment)?;
    let environment = eqref(store, environment_field)?;
    Ok((realm, environment, program))
}

impl EmbeddedInstance {
    pub(super) fn check_store(
        &self,
        store: &WasmtimeStore<WasmStoreState>,
    ) -> Result<(), EngineError> {
        let state = store
            .data()
            .embedding
            .as_ref()
            .ok_or_else(|| EngineError::new("Store has no embedding authority"))?;
        if state.store != self.store
            || !matches!(
                state.phase,
                StorePhase::Evaluated | StorePhase::EvaluatedNormally
            )
        {
            return Err(EngineError::new(
                "instance belongs to a different Store, has not initialized, or failed",
            ));
        }
        Ok(())
    }

    pub(super) fn check_ready(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
    ) -> Result<(), EngineError> {
        self.check_store(store)?;
        if matches!(
            module_entry_status(self.bridges.module_status.clone(), store)?,
            Some(WasmModuleEvaluationStatus::Pending | WasmModuleEvaluationStatus::NotStarted)
        ) {
            return Err(EngineError::new(
                "Module entry evaluation has not settled; pump host work before accessing its exports",
            ));
        }
        Ok(())
    }

    fn function(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        name: &str,
        program: bool,
    ) -> Result<Func, EngineError> {
        let instance = if program { &self.program } else { &self.roots };
        instance
            .get_func(store, name)
            .ok_or_else(|| EngineError::new(format!("compiled embedding bridge is absent: {name}")))
    }

    /// The entry context retained at initialize, re-rooted in the caller's
    /// scope. Before initialize retains it (or when entry left it
    /// unresolvable), each operation reads it afresh and reports exactly what
    /// a fresh read finds.
    fn context(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
    ) -> Result<EntryRoots, EngineError> {
        let Some(entry) = &self.entry else {
            return resolve_entry(&self.bridges, &self.roots, store);
        };
        debug_assert!(
            matches!(
                entry.is_current(&self.bridges, &self.roots, store),
                Ok(true)
            ),
            "retained embedding entry context went stale"
        );
        Ok(entry.to_rooted(store))
    }

    /// Whether the retained entry context still equals a fresh read; `None`
    /// when initialize retained none.
    #[cfg(test)]
    pub(super) fn entry_context_is_current(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
    ) -> Result<Option<bool>, EngineError> {
        let mut roots = wasmtime::RootScope::new(store);
        self.entry
            .as_ref()
            .map(|entry| entry.is_current(&self.bridges, &self.roots, &mut roots))
            .transpose()
    }

    fn execute(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        function: Func,
        inputs: &[Val],
    ) -> Result<Vec<Val>, EngineError> {
        let results = function.ty(&*store).results().len();
        self.execute_with(store, function, results, inputs)
    }

    /// `execute` for a bridge whose result count is already known.
    fn execute_with(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        function: Func,
        results: usize,
        inputs: &[Val],
    ) -> Result<Vec<Val>, EngineError> {
        let mut results = vec![Val::I32(0); results];
        if let Err(error) = function.call(&mut *store, inputs, &mut results) {
            if let Some(state) = store.as_context_mut().data_mut().embedding.as_mut() {
                state.phase = StorePhase::Failed;
            }
            return Err(embedded_error(error));
        }
        Ok(results)
    }

    /// Copy host data into an ordinary JavaScript value in this instance.
    pub fn value(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        value: ForeignValue,
    ) -> Result<JsValue, EngineError> {
        self.check_store(store)?;
        run_on_execution_stack(|| {
            let mut roots = wasmtime::RootScope::new(store);
            self.value_inner(&mut roots, value)
        })
    }

    /// Copy a UTF-8 Rust `&str` directly into a JavaScript String in this instance,
    /// avoiding an intermediate heap `Vec<u16>` allocation for short ASCII strings.
    pub fn value_str(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        text: &str,
    ) -> Result<JsValue, EngineError> {
        self.check_store(store)?;
        run_on_execution_stack(|| {
            let mut roots = wasmtime::RootScope::new(store);
            let completion = self.string_completion(&mut roots, text)?;
            Self::retain_factory_value(&mut roots, completion)
        })
    }

    fn string_completion(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        text: &str,
    ) -> Result<GcMainCompletion, EngineError> {
        if text.len() <= 256 && text.is_ascii() {
            let mut stack_buf = [0u16; 256];
            for (dst, &b) in stack_buf.iter_mut().zip(text.as_bytes()) {
                *dst = u16::from(b);
            }
            self.utf16_completion(store, &stack_buf[..text.len()])
        } else {
            let units: Vec<u16> = text.encode_utf16().collect();
            self.utf16_completion(store, &units)
        }
    }

    fn string_bridge(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
    ) -> Result<&StringBridge, EngineError> {
        if let Some(bridge) = self.bridges.string.get() {
            return Ok(bridge);
        }
        let factory = self.function(store, "scriptw.embed.string", false)?;
        let ty = factory
            .ty(&*store)
            .params()
            .next()
            .and_then(|p| {
                p.as_ref()
                    .and_then(|r| r.heap_type().as_concrete_array())
                    .cloned()
            })
            .ok_or_else(|| {
                EngineError::new("embedding string factory has no canonical array parameter")
            })?;
        let typed = CompletionFunc::new::<(Rooted<ArrayRef>,)>(&*store, factory)
            .map_err(|error| EngineError::new(format!("embedding string signature: {error:#}")))?;
        let bridge = StringBridge {
            function: typed,
            array: ArrayRefPre::new(&mut *store, ty),
        };
        Ok(self.bridges.string.get_or_init(|| bridge))
    }

    fn bytes_bridge(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
    ) -> Result<&BytesBridge, EngineError> {
        if let Some(bridge) = self.bridges.bytes.get() {
            return Ok(bridge);
        }
        let (factory, owned) = match self.roots.get_func(&mut *store, EMBEDDING_OWNED_BYTES) {
            Some(function) => (function, true),
            None => (self.function(store, EMBEDDING_BYTES, false)?, false),
        };
        let ty = factory
            .ty(&*store)
            .params()
            .next()
            .and_then(|p| {
                p.as_ref()
                    .and_then(|r| r.heap_type().as_concrete_array())
                    .cloned()
            })
            .ok_or_else(|| {
                EngineError::new("embedding bytes factory has no canonical array parameter")
            })?;
        let array = ArrayRefPre::new(&mut *store, ty);
        let bridge = if owned {
            let function =
                CompletionFunc::new::<(Rooted<ArrayRef>, i32, Rooted<EqRef>)>(&*store, factory)
                    .map_err(|error| {
                        EngineError::new(format!("embedding bytes signature: {error:#}"))
                    })?;
            BytesBridge::Owned { function, array }
        } else {
            let function =
                CompletionFunc::new::<(Rooted<ArrayRef>, Rooted<EqRef>)>(&*store, factory)
                    .map_err(|error| {
                        EngineError::new(format!("embedding bytes signature: {error:#}"))
                    })?;
            BytesBridge::Copies { function, array }
        };
        Ok(self.bridges.bytes.get_or_init(|| bridge))
    }

    fn utf16_completion(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        units: &[u16],
    ) -> Result<GcMainCompletion, EngineError> {
        let bridge = self.string_bridge(store)?;
        u32::try_from(units.len()).map_err(|e| EngineError::new(e.to_string()))?;
        let array = ArrayRef::new_from_i16_slice(&mut *store, &bridge.array, units)
            .map_err(embedded_error)?;
        match bridge.function.call(&mut *store, &[array.into()]) {
            Ok(completion) => Ok(completion),
            Err(error) => {
                if let Some(state) = store.as_context_mut().data_mut().embedding.as_mut() {
                    state.phase = StorePhase::Failed;
                }
                Err(embedded_error(error))
            }
        }
    }

    fn bytes_completion(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        bytes: &[u8],
        realm: Option<Rooted<EqRef>>,
    ) -> Result<GcMainCompletion, EngineError> {
        let bridge = self.bytes_bridge(store)?;
        let length = u32::try_from(bytes.len()).map_err(|e| EngineError::new(e.to_string()))?;
        let realm = match realm {
            Some(realm) => realm,
            None => self.context(store)?.0,
        };
        let completion = match bridge {
            BytesBridge::Owned { function, array } => {
                // One host copy into the new ArrayBuffer's final backing.
                let backing = ArrayRef::new_from_i8_slice_padded(&mut *store, array, bytes)
                    .map_err(embedded_error)?;
                function.call(
                    &mut *store,
                    &[backing.into(), Val::I32(length as i32), realm.into()],
                )
            }
            BytesBridge::Copies { function, array } => {
                let copy = ArrayRef::new_from_i8_slice(&mut *store, array, bytes)
                    .map_err(embedded_error)?;
                function.call(&mut *store, &[copy.into(), realm.into()])
            }
        };
        match completion {
            Ok(completion) => Ok(completion),
            Err(error) => {
                if let Some(state) = store.as_context_mut().data_mut().embedding.as_mut() {
                    state.phase = StorePhase::Failed;
                }
                Err(embedded_error(error))
            }
        }
    }

    fn retain_factory_value(
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        completion: GcMainCompletion,
    ) -> Result<JsValue, EngineError> {
        match retained_completion(store, completion)? {
            JsCompletion::Normal(value) => Ok(value),
            JsCompletion::Throw(_) => Err(EngineError::new(
                "embedding value factory unexpectedly threw",
            )),
        }
    }

    fn value_inner(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        value: ForeignValue,
    ) -> Result<JsValue, EngineError> {
        self.value_in_realm(store, value, None)
    }

    fn value_in_realm(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        value: ForeignValue,
        realm: Option<Rooted<EqRef>>,
    ) -> Result<JsValue, EngineError> {
        match value {
            ForeignValue::Number(number) => retained_value(
                store,
                JsValueKind::Number.tag(),
                number.to_bits() as i64,
                None,
            ),
            ForeignValue::NumberPair(_) => Err(EngineError::new(
                "number pairs can only be returned by synchronous foreign functions",
            )),
            ForeignValue::SharedBuffer(_) | ForeignValue::MemoryBuffer(_) => Err(EngineError::new(
                "shared buffers can only be returned by synchronous foreign functions",
            )),
            ForeignValue::Void => retained_value(store, JsValueKind::Undefined.tag(), 0, None),
            ForeignValue::StringUtf16(units) => {
                let completion = self.utf16_completion(store, &units)?;
                Self::retain_factory_value(store, completion)
            }
            ForeignValue::Bytes(bytes) => {
                let completion = self.bytes_completion(store, &bytes, realm)?;
                Self::retain_factory_value(store, completion)
            }
        }
    }

    /// Read a live module export after entry evaluation settles.
    pub fn get_export(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        name: &str,
    ) -> Result<JsCompletion, EngineError> {
        self.get_export_utf16(store, &name.encode_utf16().collect::<Vec<_>>())
    }

    /// Look up a live module export using a UTF-16 key.
    pub fn get_export_utf16(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        name: &[u16],
    ) -> Result<JsCompletion, EngineError> {
        self.check_ready(store)?;
        run_on_execution_stack(|| {
            let mut roots = wasmtime::RootScope::new(store);
            let key = self.value_inner(&mut roots, ForeignValue::StringUtf16(name.to_vec()))?;
            let (realm, _, program) = self.context(&mut roots)?;
            let function = self.function(&mut roots, "scriptw.embed.export", true)?;
            let key = key
                .reference
                .as_ref()
                .ok_or_else(|| EngineError::new("export name has no String root"))?
                .to_rooted(&mut roots);
            let results = self.execute(
                &mut roots,
                function,
                &[
                    Val::AnyRef(Some(key.to_anyref())),
                    Val::AnyRef(Some(realm.to_anyref())),
                    Val::AnyRef(Some(program.to_anyref())),
                ],
            )?;
            dynamic_completion(&mut roots, &results)
        })
    }

    /// Execute ordinary JavaScript Get, including getters and Proxy traps.
    pub fn get_property(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        target: &JsValue,
        key: &[u16],
    ) -> Result<JsCompletion, EngineError> {
        self.check_ready(store)?;
        target.check(store)?;
        run_on_execution_stack(|| {
            let mut roots = wasmtime::RootScope::new(store);
            let key = self.value_inner(&mut roots, ForeignValue::StringUtf16(key.to_vec()))?;
            let mut inputs = target.arguments(&mut roots)?.to_vec();
            inputs.push(Val::AnyRef(Some(
                key.reference
                    .as_ref()
                    .unwrap()
                    .to_rooted(&mut roots)
                    .to_anyref(),
            )));
            let (realm, environment, program) = self.context(&mut roots)?;
            inputs.extend(context_arguments(realm, environment, program));
            let function = self.function(&mut roots, "scriptw.embed.read", false)?;
            let result = self.execute(&mut roots, function, &inputs)?;
            dynamic_completion(&mut roots, &result)
        })
    }

    /// Invoke a retained callable with an explicit receiver and exact JS args.
    /// Bound functions, proxies, strict `this`, throws and Realm entry use the
    /// same runtime dispatch as calls emitted from JavaScript source.
    /// Top-level execution and synchronous host callbacks use the caller's
    /// thread on a guarded stack. Reentry receives an independent stack.
    pub fn call(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        callable: &JsValue,
        receiver: Option<&JsValue>,
        arguments: &[JsValue],
    ) -> Result<JsCompletion, EngineError> {
        self.check_ready(store)?;
        callable.check(store)?;
        if let Some(receiver) = receiver {
            receiver.check(store)?;
        }
        for argument in arguments {
            argument.check(store)?;
        }
        run_on_execution_stack(|| {
            let mut roots = wasmtime::RootScope::new(store);
            self.call_inner(
                &mut roots,
                callable,
                receiver,
                arguments,
                |store, argument| argument.arguments(store),
            )
        })
    }

    /// Invoke a retained callable with borrowed host arguments. Argument
    /// construction and the call share one guarded stack and GC root scope.
    /// The receiver and every retained value must belong to this Store.
    pub fn call_with_host_arguments(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        callable: &JsValue,
        receiver: Option<&JsValue>,
        arguments: &[HostArgument<'_>],
    ) -> Result<JsCompletion, EngineError> {
        self.check_ready(store)?;
        callable.check(store)?;
        if let Some(receiver) = receiver {
            receiver.check(store)?;
        }
        for argument in arguments {
            if let HostArgument::Value(value) = argument {
                value.check(store)?;
            }
        }
        run_on_execution_stack(|| {
            let mut roots = wasmtime::RootScope::new(store);
            self.call_inner(
                &mut roots,
                callable,
                receiver,
                arguments,
                |store, argument| self.host_arguments(store, *argument),
            )
        })
    }

    fn host_arguments(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        argument: HostArgument<'_>,
    ) -> Result<[Val; 3], EngineError> {
        let (tag, scalar) = match argument {
            HostArgument::Undefined => (JsValueKind::Undefined, 0),
            HostArgument::Null => (JsValueKind::Null, 0),
            HostArgument::Boolean(value) => (JsValueKind::Boolean, i64::from(value)),
            HostArgument::Number(number) => (JsValueKind::Number, number.to_bits() as i64),
            HostArgument::Value(value) => return value.arguments(store),
            HostArgument::String(text) => {
                return Self::factory_arguments(self.string_completion(store, text)?);
            }
            HostArgument::Bytes(bytes) => {
                return Self::factory_arguments(self.bytes_completion(store, bytes, None)?);
            }
        };
        Ok([Val::I32(tag.tag()), Val::I64(scalar), Val::AnyRef(None)])
    }

    fn factory_arguments(
        (tag, scalar, reference, kind, target): GcMainCompletion,
    ) -> Result<[Val; 3], EngineError> {
        if check_gc_main_completion(kind, target).map_err(EngineError::new)?
            != CompletionKindIr::Normal
        {
            return Err(EngineError::new(
                "embedding value factory unexpectedly threw",
            ));
        }
        GcHostValue::check(tag, scalar, reference.is_some()).map_err(EngineError::new)?;
        Ok([
            Val::I32(tag),
            Val::I64(scalar),
            Val::AnyRef(reference.map(|reference| reference.to_anyref())),
        ])
    }

    fn call_inner<S: AsContextMut<Data = WasmStoreState>, A>(
        &self,
        store: &mut S,
        callable: &JsValue,
        receiver: Option<&JsValue>,
        arguments: &[A],
        mut to_arguments: impl FnMut(&mut S, &A) -> Result<[Val; 3], EngineError>,
    ) -> Result<JsCompletion, EngineError> {
        let bridge = match self.bridges.call.get() {
            Some(bridge) => bridge,
            None => {
                let function = self.function(store, "scriptw.embed.call", false)?;
                let bridge = CallBridge::new(store, function)?;
                self.bridges.call.get_or_init(|| bridge)
            }
        };
        let args = if arguments.is_empty() {
            bridge.empty_arguments(store)?
        } else if arguments.len() <= 16 {
            let mut stack_elems = [
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
                Val::I32(0),
            ];
            let tag_idx = GcHostField::StoredTag.definition().index() as usize;
            let scalar_idx = GcHostField::StoredScalar.definition().index() as usize;
            let ref_idx = GcHostField::StoredReference.definition().index() as usize;
            for (dst, argument) in stack_elems.iter_mut().zip(arguments.iter()) {
                let [tag, scalar, reference] = to_arguments(store, argument)?;
                let mut fields = [Val::I32(0); 3];
                fields[tag_idx] = tag;
                fields[scalar_idx] = scalar;
                fields[ref_idx] = reference;
                let value =
                    StructRef::new(&mut *store, &bridge.stored, &fields).map_err(embedded_error)?;
                *dst = Val::AnyRef(Some(value.to_anyref()));
            }
            ArrayRef::new_fixed(
                &mut *store,
                &bridge.arguments,
                &stack_elems[..arguments.len()],
            )
            .map_err(embedded_error)?
        } else {
            u32::try_from(arguments.len())
                .map_err(|_| EngineError::new("argument count exceeds Wasm32"))?;
            let mut elements = Vec::new();
            elements
                .try_reserve_exact(arguments.len())
                .map_err(|e| EngineError::new(e.to_string()))?;
            let tag_idx = GcHostField::StoredTag.definition().index() as usize;
            let scalar_idx = GcHostField::StoredScalar.definition().index() as usize;
            let ref_idx = GcHostField::StoredReference.definition().index() as usize;
            for argument in arguments {
                let [tag, scalar, reference] = to_arguments(store, argument)?;
                let mut fields = [Val::I32(0); 3];
                fields[tag_idx] = tag;
                fields[scalar_idx] = scalar;
                fields[ref_idx] = reference;
                let value =
                    StructRef::new(&mut *store, &bridge.stored, &fields).map_err(embedded_error)?;
                elements.push(Val::AnyRef(Some(value.to_anyref())));
            }
            ArrayRef::new_fixed(&mut *store, &bridge.arguments, &elements)
                .map_err(embedded_error)?
        };
        let (callee_tag, callee_scalar, callee) = callable.parts(store)?;
        // An absent receiver is exactly the undefined value: tag, zero, no root.
        let (this_tag, this_scalar, this) = match receiver {
            Some(receiver) => receiver.parts(store)?,
            None => (JsValueKind::Undefined.tag(), 0, None),
        };
        let (realm, environment, program) = self.context(store)?;
        let completion = bridge.function.call(
            &mut *store,
            &[
                Val::I32(callee_tag),
                Val::I64(callee_scalar),
                Val::AnyRef(callee.map(|r| r.to_anyref())),
                Val::I32(this_tag),
                Val::I64(this_scalar),
                Val::AnyRef(this.map(|r| r.to_anyref())),
                args.into(),
                realm.into(),
                Val::AnyRef(environment.map(|r| r.to_anyref())),
                program.into(),
            ],
        );
        retained_call_completion(store, completion)
    }

    /// Copy an attached, in-bounds Uint8Array view into host-owned bytes.
    pub fn to_bytes(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        value: &JsValue,
    ) -> Result<Vec<u8>, EngineError> {
        self.check_store(store)?;
        value.check(store)?;
        run_on_execution_stack(|| {
            let mut roots = wasmtime::RootScope::new(store);
            let inputs = value.arguments(&mut roots)?;
            let function = self.function(&mut roots, "scriptw.embed.bytes.read", false)?;
            let results = self.execute(&mut roots, function, &inputs)?;
            let [value @ Val::AnyRef(Some(_))] = results.as_slice() else {
                return Err(EngineError::new(
                    "value is not an attached, in-bounds Uint8Array",
                ));
            };
            let ForeignValue::Bytes(bytes) =
                copy_array(&mut roots, value, false).map_err(embedded_error)?
            else {
                unreachable!()
            };
            Ok(bytes)
        })
    }

    /// Adopt a Promise for the host and inspect its current settled value.
    pub fn promise_state(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        value: &JsValue,
    ) -> Result<JsPromiseState, EngineError> {
        self.check_store(store)?;
        value.check(store)?;
        run_on_execution_stack(|| {
            let mut roots = wasmtime::RootScope::new(store);
            let inputs = value.arguments(&mut roots)?;
            let results = match self.bridges.promise(&self.roots, &mut roots) {
                Some((function, results)) => {
                    self.execute_with(&mut roots, function, results, &inputs)?
                }
                None => {
                    let function = self.function(&mut roots, "scriptw.embed.promise", false)?;
                    self.execute(&mut roots, function, &inputs)?
                }
            };
            let Some(Val::I32(state)) = results.get(5) else {
                return Err(EngineError::new("Promise bridge has wrong status storage"));
            };
            match *state {
                0 => Ok(JsPromiseState::Pending),
                1 => Ok(JsPromiseState::Fulfilled(
                    dynamic_completion(&mut roots, &results[..5])?.into_value(),
                )),
                2 => Ok(JsPromiseState::Rejected(
                    dynamic_completion(&mut roots, &results[..5])?.into_value(),
                )),
                -1 => Err(EngineError::new("JavaScript value is not a Promise")),
                _ => Err(EngineError::new("Promise bridge returned an invalid state")),
            }
        })
    }

    pub fn pending_host_operations(
        &self,
        store: &WasmtimeStore<WasmStoreState>,
    ) -> Result<usize, EngineError> {
        self.check_store(store)?;
        Ok(store
            .data()
            .embedding
            .as_ref()
            .unwrap()
            .async_host
            .pending_count())
    }

    /// Returns whether an immediate follow-up Scriptw pump would have no
    /// work after a successfully drained call. The embedder must separately
    /// guard its own I/O and inspector and must not run guest code between
    /// this check and using it. A Store whose entry did not settle normally
    /// during initialization, a Store restored from serialized bytes, or
    /// missing optional witnesses require a pump.
    pub fn checkpoint_has_no_work(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
    ) -> Result<bool, EngineError> {
        self.check_store(store)?;
        let store_state = store.data().embedding.as_ref().expect("checked Store");
        // The native "settled" status by itself also describes a rejected
        // module entry, which can still report a throw on the next pump.
        if store_state.phase != StorePhase::EvaluatedNormally
            || store_state.async_host.pending_count() != 0
            || !store
                .data()
                .weak
                .checkpoint_is_idle(store.gc_weak_retire_count())
        {
            return Ok(false);
        }
        let queue_heads = self.bridges.checkpoint_queue_heads.get_or_init(|| {
            let [jobs, unhandled, timers, wait_async] = EMBEDDING_CHECKPOINT_QUEUE_HEADS;
            Some([
                self.roots.get_global(&mut *store, jobs)?,
                self.roots.get_global(&mut *store, unhandled)?,
                self.roots.get_global(&mut *store, timers)?,
                self.roots.get_global(&mut *store, wait_async)?,
            ])
        });
        let Some(queue_heads) = queue_heads else {
            return Ok(false);
        };
        let mut roots = wasmtime::RootScope::new(store);
        if !queue_heads
            .iter()
            .all(|head| matches!(head.get(&mut roots), Val::AnyRef(None)))
        {
            return Ok(false);
        }
        Ok(matches!(
            module_entry_status(self.bridges.module_status.clone(), &mut roots)?,
            None | Some(WasmModuleEvaluationStatus::Settled)
        ))
    }

    /// Deliver a finite batch of completed/cancelled host work, then drain JS
    /// jobs and checkpoint top-level await. This never waits for host I/O.
    pub fn pump(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
    ) -> Result<EmbeddedEvaluation, EngineError> {
        self.check_store(store)?;
        let result = run_on_execution_stack(|| {
            let mut roots = wasmtime::RootScope::new(&mut *store);
            let ready = roots
                .as_context_mut()
                .data_mut()
                .embedding
                .as_mut()
                .unwrap()
                .async_host
                .take_ready();
            for settlement in ready {
                // Release transfer arrays and argument temporaries per request;
                // only real Promise/JS roots survive across the batch.
                let mut roots = wasmtime::RootScope::new(&mut roots);
                let (resolver, data) = match settlement.settlement {
                    ForeignAsyncSettlement::Fulfill(value) => (settlement.resolve, Some(value)),
                    ForeignAsyncSettlement::Reject(value) => (settlement.reject, Some(value)),
                    ForeignAsyncSettlement::Cancelled => (settlement.reject, None),
                };
                let reference = resolver.to_rooted(&mut roots);
                let context_field = wasm_gc_completion::field(
                    &mut roots,
                    reference,
                    GcHostField::FunctionObjectContext,
                )?;
                let context = eqref(&mut roots, context_field)?
                    .ok_or_else(|| EngineError::new("foreign resolver has no FunctionContext"))?;
                let realm_field =
                    wasm_gc_completion::field(&mut roots, context, GcHostField::ContextRealm)?;
                let operation_realm = eqref(&mut roots, realm_field)?
                    .ok_or_else(|| EngineError::new("foreign resolver has no defining Realm"))?;
                let argument = match data {
                    Some(value) => self.value_in_realm(&mut roots, value, Some(operation_realm))?,
                    None => {
                        let (_, _, program) = self.context(&mut roots)?;
                        let factory = self.function(&mut roots, "scriptw.embed.cancel", false)?;
                        let results = self.execute(
                            &mut roots,
                            factory,
                            &[
                                Val::AnyRef(Some(operation_realm.to_anyref())),
                                Val::AnyRef(Some(program.to_anyref())),
                            ],
                        )?;
                        dynamic_completion(&mut roots, &results)?.into_value()
                    }
                };
                let callable =
                    retained_value(&mut roots, JsValueKind::Function.tag(), 0, Some(reference))?;
                match self.call_inner(
                    &mut roots,
                    &callable,
                    None,
                    &[argument],
                    |store, value| value.arguments(store),
                )? {
                    JsCompletion::Normal(_) => {}
                    JsCompletion::Throw(value) => {
                        roots
                            .as_context_mut()
                            .data_mut()
                            .embedding
                            .as_mut()
                            .unwrap()
                            .phase = StorePhase::Failed;
                        return Ok(EmbeddedEvaluation::Settled(JsCompletion::Throw(value)));
                    }
                }
            }
            let (realm, _, program) = self.context(&mut roots)?;
            let checkpoint = match self.bridges.checkpoint.get() {
                Some(bridge) => bridge,
                None => {
                    let function = self.function(&mut roots, "scriptw.embed.checkpoint", true)?;
                    let typed =
                        CompletionFunc::new::<(Rooted<EqRef>, Rooted<EqRef>)>(&roots, function)
                            .map_err(|error| {
                                EngineError::new(format!(
                                    "embedding checkpoint signature: {error:#}"
                                ))
                            })?;
                    self.bridges
                        .checkpoint
                        .get_or_init(|| CheckpointBridge { function: typed })
                }
            };
            let completion = match checkpoint
                .function
                .call(&mut roots, &[realm.into(), program.into()])
            {
                Ok(completion) => completion,
                Err(error) => {
                    if let Some(state) = roots.as_context_mut().data_mut().embedding.as_mut() {
                        state.phase = StorePhase::Failed;
                    }
                    return Err(embedded_error(error));
                }
            };
            if matches!(
                module_entry_status(self.bridges.module_status.clone(), &mut roots)?,
                Some(WasmModuleEvaluationStatus::Pending)
            ) {
                return Ok(EmbeddedEvaluation::Pending);
            }
            Ok(EmbeddedEvaluation::Settled(retained_completion(
                &mut roots, completion,
            )?))
        });
        // A failed conversion may have detached an entire ready batch. Do not
        // leave a reusable Store whose unresolved Promises lost their roots.
        if result.is_err() {
            store.data_mut().embedding.as_mut().unwrap().phase = StorePhase::Failed;
        }
        result
    }

    pub fn take_output(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
    ) -> Result<Vec<HostOutputEvent>, EngineError> {
        self.check_store(store)?;
        Ok(store.data().output_events.take())
    }

    /// Return a private realm-bound function `fn()` (get) / `fn(v)` (set) for
    /// continuation-preserved embedder data (`AsyncContext`), without exposing
    /// any property on `globalThis`.
    pub fn async_context_accessor(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
    ) -> Result<JsValue, EngineError> {
        self.check_ready(store)?;
        run_on_execution_stack(|| {
            let mut roots = wasmtime::RootScope::new(store);
            let (realm, _, program) = self.context(&mut roots)?;
            let factory =
                self.function(&mut roots, scriptw_aot_wasm::EMBEDDING_ASYNC_CONTEXT, false)?;
            let results = self.execute(
                &mut roots,
                factory,
                &[
                    Val::AnyRef(Some(realm.to_anyref())),
                    Val::AnyRef(Some(program.to_anyref())),
                ],
            )?;
            Ok(dynamic_completion(&mut roots, &results)?.into_value())
        })
    }
}

fn context_arguments(
    realm: Rooted<EqRef>,
    environment: Option<Rooted<EqRef>>,
    program: Rooted<EqRef>,
) -> [Val; 3] {
    [
        Val::AnyRef(Some(realm.to_anyref())),
        Val::AnyRef(environment.map(|r| r.to_anyref())),
        Val::AnyRef(Some(program.to_anyref())),
    ]
}

fn eqref(
    store: &mut impl AsContextMut<Data = WasmStoreState>,
    value: Val,
) -> Result<Option<Rooted<EqRef>>, EngineError> {
    let Val::AnyRef(reference) = value else {
        return Err(EngineError::new(
            "embedding context field is not a GC reference",
        ));
    };
    reference
        .map(|r| {
            r.as_eqref(&mut *store)
                .map_err(embedded_error)?
                .ok_or_else(|| EngineError::new("embedding context reference is not eqref"))
        })
        .transpose()
}

fn retained_call_completion(
    store: &mut impl AsContextMut<Data = WasmStoreState>,
    completion: wasmtime::Result<GcMainCompletion>,
) -> Result<JsCompletion, EngineError> {
    match completion {
        Ok(completion) => retained_completion(store, completion),
        Err(error) => {
            if let Some(state) = store.as_context_mut().data_mut().embedding.as_mut() {
                state.phase = StorePhase::Failed;
            }
            Err(embedded_error(error))
        }
    }
}
