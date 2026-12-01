//! Owned values at the foreign ABI. GC arrays never escape a callback.
use super::*;
use crate::wasm_shared_resource::NativeMemoryBuffer;
use scriptw_ir::foreign::{
    ForeignFunctionDeclaration, ForeignFunctionMode, ForeignResultType, ForeignValueType,
};
use wasmtime::{ArrayRef, ArrayRefPre, ArrayType, Caller, ExternType, FuncType, Rooted, Val};

/// A foreign ABI value. Strings and bytes transfer by value. Memory views share
/// native pages with their source.
#[derive(Debug, Clone, PartialEq)]
pub enum ForeignValue {
    Number(f64),
    NumberPair([f64; 2]),
    StringUtf16(Vec<u16>),
    Bytes(Vec<u8>),
    SharedBuffer(wasmtime::SharedMemory),
    /// A thread-confined, live ArrayBuffer. The unsafe native view creation
    /// contract applies to every clone and every receiving runtime.
    MemoryBuffer(wasmtime::PrivateMemoryView),
    Void,
}

impl ForeignValue {
    pub(super) fn matches(&self, expected: ForeignResultType) -> bool {
        matches!(
            (self, expected),
            (Self::Number(_), ForeignResultType::Number)
                | (Self::NumberPair(_), ForeignResultType::NumberPair)
                | (Self::StringUtf16(_), ForeignResultType::StringUtf16)
                | (Self::Bytes(_), ForeignResultType::Bytes)
                | (Self::MemoryBuffer(_), ForeignResultType::MemoryBuffer)
                | (Self::SharedBuffer(_), ForeignResultType::SharedBuffer)
                | (Self::Void, ForeignResultType::Void)
        )
    }
}

/// Arguments to a synchronous foreign function that can inspect or transfer
/// individual values with the caller's Store. The guest data stays in that
/// Store until the callback requests it.
pub struct ForeignArguments<'a> {
    types: &'a [ForeignValueType],
    values: &'a [Val],
}

impl ForeignArguments<'_> {
    fn get(&self, index: usize, expected: ForeignValueType) -> wasmtime::Result<&Val> {
        if self.types.get(index) != Some(&expected) {
            return Err(wasmtime::Error::msg(
                "foreign argument has wrong declared type",
            ));
        }
        self.values
            .get(index)
            .ok_or_else(|| wasmtime::Error::msg("foreign argument is missing"))
    }

    /// Read the numeric argument at `index` without coercion.
    pub fn number(&self, index: usize) -> wasmtime::Result<f64> {
        let Val::F64(bits) = self.get(index, ForeignValueType::Number)? else {
            return Err(wasmtime::Error::msg("foreign number has wrong storage"));
        };
        Ok(f64::from_bits(*bits))
    }

    /// Read the code-unit count before allocating any host string storage.
    pub fn utf16_len(
        &self,
        store: &impl AsContext<Data = WasmStoreState>,
        index: usize,
    ) -> wasmtime::Result<usize> {
        let array = transfer_array(store, self.get(index, ForeignValueType::StringUtf16)?)?;
        Ok(usize::try_from(array.len(store)?)?)
    }

    /// Inspect a string's exact UTF-16 code units, including lone surrogates.
    /// The callback cannot use this Store while its code-unit slice is live.
    pub fn with_utf16<T>(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        index: usize,
        read: impl FnOnce(&[u16]) -> T,
    ) -> wasmtime::Result<T> {
        let array = transfer_array(store, self.get(index, ForeignValueType::StringUtf16)?)?;
        array.with_i16_slice(store, read)
    }

    /// Read the byte count before allocating the receiving buffer.
    pub fn bytes_len(
        &self,
        store: &impl AsContext<Data = WasmStoreState>,
        index: usize,
    ) -> wasmtime::Result<usize> {
        let array = transfer_array(store, self.get(index, ForeignValueType::Bytes)?)?;
        Ok(usize::try_from(array.len(store)?)?)
    }

    /// Copy the guest byte sequence directly into its final owned buffer.
    pub fn copy_bytes(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        index: usize,
    ) -> wasmtime::Result<Vec<u8>> {
        let array = transfer_array(store, self.get(index, ForeignValueType::Bytes)?)?;
        let length = usize::try_from(array.len(&*store)?)?;
        copy_byte_array(store, array, length)
    }
}

fn transfer_array(
    store: &impl AsContext<Data = WasmStoreState>,
    value: &Val,
) -> wasmtime::Result<Rooted<ArrayRef>> {
    let Val::AnyRef(Some(reference)) = value else {
        return Err(wasmtime::Error::msg(
            "foreign transfer value is not a GC array",
        ));
    };
    reference
        .as_array(store)?
        .ok_or_else(|| wasmtime::Error::msg("foreign transfer value is not an array"))
}

fn copy_byte_array(
    store: &mut impl AsContextMut<Data = WasmStoreState>,
    array: Rooted<ArrayRef>,
    length: usize,
) -> wasmtime::Result<Vec<u8>> {
    let mut data = Vec::new();
    data.try_reserve_exact(length)?;
    data.resize(length, 0);
    array.copy_to_i8_slice(store, &mut data)?;
    Ok(data)
}

pub(super) fn copy_array(
    store: &mut impl AsContextMut<Data = WasmStoreState>,
    value: &Val,
    units: bool,
) -> wasmtime::Result<ForeignValue> {
    let array = transfer_array(store, value)?;
    let length = usize::try_from(array.len(&*store)?)?;
    if units {
        let mut data = Vec::new();
        data.try_reserve_exact(length)?;
        data.resize(length, 0);
        array.copy_to_i16_slice(&mut *store, &mut data)?;
        Ok(ForeignValue::StringUtf16(data))
    } else {
        Ok(ForeignValue::Bytes(copy_byte_array(store, array, length)?))
    }
}

pub(super) fn allocate_array(
    store: &mut impl AsContextMut<Data = WasmStoreState>,
    ty: ArrayType,
    value: &ForeignValue,
) -> wasmtime::Result<Val> {
    let allocator = ArrayRefPre::new(&mut *store, ty);
    let array = match value {
        ForeignValue::StringUtf16(units) => {
            u32::try_from(units.len())?;
            ArrayRef::new_from_i16_slice(&mut *store, &allocator, units)?
        }
        ForeignValue::Bytes(bytes) => {
            u32::try_from(bytes.len())?;
            ArrayRef::new_from_i8_slice(&mut *store, &allocator, bytes)?
        }
        ForeignValue::Number(_)
        | ForeignValue::NumberPair(_)
        | ForeignValue::Void
        | ForeignValue::SharedBuffer(_)
        | ForeignValue::MemoryBuffer(_) => {
            return Err(wasmtime::Error::msg("foreign scalar is not an array"));
        }
    };
    Ok(Val::AnyRef(Some(array.to_anyref())))
}

fn native_buffer_result(
    caller: &mut Caller<'_, WasmStoreState>,
    memory: NativeMemoryBuffer,
) -> wasmtime::Result<Val> {
    let backing = caller
        .data()
        .shared_memory_backing
        .as_ref()
        .ok_or_else(|| {
            wasmtime::Error::msg("native memory view requires an imported shared memory arena")
        })?;
    let view = backing.fixed_wasm_view(memory)?;
    Ok(Val::ExternRef(Some(wasmtime::ExternRef::new(
        caller, view,
    )?)))
}

fn arguments(
    caller: &mut Caller<'_, WasmStoreState>,
    types: &[ForeignValueType],
    inputs: &[Val],
) -> wasmtime::Result<Vec<ForeignValue>> {
    let mut values = Vec::new();
    values.try_reserve_exact(types.len())?;
    for (ty, value) in types.iter().zip(inputs) {
        values.push(match ty {
            ForeignValueType::Number => {
                let Val::F64(bits) = value else {
                    return Err(wasmtime::Error::msg("foreign number has wrong storage"));
                };
                ForeignValue::Number(f64::from_bits(*bits))
            }
            ForeignValueType::StringUtf16 => copy_array(caller, value, true)?,
            ForeignValueType::Bytes => copy_array(caller, value, false)?,
        });
    }
    Ok(values)
}

impl EmbeddedRuntime {
    fn foreign_signature(
        &self,
        module: &str,
        name: &str,
        mode: ForeignFunctionMode,
    ) -> Result<(ForeignFunctionDeclaration, FuncType), EngineError> {
        let declaration = self
            .foreign
            .modules()
            .iter()
            .flat_map(|m| m.functions())
            .find(|f| f.import_module() == module && f.import_name() == name)
            .ok_or_else(|| EngineError::new("foreign function was not declared by this program"))?;
        if declaration.mode() != mode {
            return Err(EngineError::new(
                "foreign function registration mode differs from its declaration",
            ));
        }
        let ty = self
            .modules
            .program
            .imports()
            .find(|i| i.module() == module && i.name() == name)
            .ok_or_else(|| {
                EngineError::new("declared foreign function is not an actual program requirement")
            })?
            .ty();
        let ExternType::Func(ty) = ty else {
            return Err(EngineError::new("foreign import is not a function"));
        };
        Ok((declaration.clone(), ty))
    }

    /// Register an owned-value callback with this program's canonical Wasm type.
    /// The callback runs synchronously in its caller's Store and may access its
    /// application data. Argument and result arrays are independent copies.
    pub fn register_foreign<F>(
        &self,
        linker: &mut WasmtimeLinker<WasmStoreState>,
        module: &str,
        name: &str,
        callback: F,
    ) -> Result<(), EngineError>
    where
        F: Fn(&mut Caller<'_, WasmStoreState>, Vec<ForeignValue>) -> wasmtime::Result<ForeignValue>
            + Send
            + Sync
            + 'static,
    {
        self.register_foreign_borrowed(linker, module, name, move |caller, supplied| {
            let values = arguments(caller, supplied.types, supplied.values)?;
            callback(caller, values)
        })
    }

    /// Register a synchronous foreign function whose callback controls when
    /// argument arrays are read or copied. Types and caller authority are
    /// checked using the same declared ABI as [Self::register_foreign].
    pub fn register_foreign_borrowed<F>(
        &self,
        linker: &mut WasmtimeLinker<WasmStoreState>,
        module: &str,
        name: &str,
        callback: F,
    ) -> Result<(), EngineError>
    where
        F: Fn(
                &mut Caller<'_, WasmStoreState>,
                ForeignArguments<'_>,
            ) -> wasmtime::Result<ForeignValue>
            + Send
            + Sync
            + 'static,
    {
        if !WasmtimeEngine::same(linker.engine(), &self.engine) {
            return Err(EngineError::new(
                "foreign Linker belongs to a different Engine",
            ));
        }
        let (declaration, signature) =
            self.foreign_signature(module, name, ForeignFunctionMode::Synchronous)?;
        let output_type = signature.results().next().and_then(|ty| {
            ty.as_ref()
                .and_then(|r| r.heap_type().as_concrete_array())
                .cloned()
        });
        let authority = Arc::clone(&self.authority);
        linker
            .func_new(
                module,
                name,
                signature,
                move |mut caller, inputs, outputs| {
                    check_foreign_caller(&caller, &authority)?;
                    let arguments = ForeignArguments {
                        types: declaration.parameters(),
                        values: inputs,
                    };
                    let value = callback(&mut caller, arguments)?;
                    if !value.matches(declaration.result()) {
                        return Err(wasmtime::Error::msg(
                            "foreign callback returned a value outside its declared result type",
                        ));
                    }
                    match value {
                        ForeignValue::Number(number) => outputs[0] = Val::F64(number.to_bits()),
                        ForeignValue::NumberPair([first, second]) => {
                            outputs[0] = Val::F64(first.to_bits());
                            outputs[1] = Val::F64(second.to_bits());
                        }
                        ForeignValue::StringUtf16(_) | ForeignValue::Bytes(_) => {
                            outputs[0] = allocate_array(
                                &mut caller,
                                output_type.clone().ok_or_else(|| {
                                    wasmtime::Error::msg(
                                        "foreign result has no canonical array type",
                                    )
                                })?,
                                &value,
                            )?
                        }
                        ForeignValue::MemoryBuffer(memory) => {
                            outputs[0] = native_buffer_result(
                                &mut caller,
                                NativeMemoryBuffer::Private(memory),
                            )?;
                        }
                        ForeignValue::SharedBuffer(memory) => {
                            outputs[0] = native_buffer_result(
                                &mut caller,
                                NativeMemoryBuffer::Shared(memory),
                            )?;
                        }
                        ForeignValue::Void => {}
                    }
                    Ok(())
                },
            )
            .map_err(|e| EngineError::new(format!("foreign registration failed: {e:#}")))?;
        Ok(())
    }

    /// Start host work without borrowing the Store across an await. Completing
    /// or dropping the single-use handle queues a settlement for `pump`.
    pub fn register_async_foreign<F>(
        &self,
        linker: &mut WasmtimeLinker<WasmStoreState>,
        module: &str,
        name: &str,
        callback: F,
    ) -> Result<(), EngineError>
    where
        F: Fn(
                &mut Caller<'_, WasmStoreState>,
                Vec<ForeignValue>,
                ForeignCompleter,
            ) -> wasmtime::Result<()>
            + Send
            + Sync
            + 'static,
    {
        if !WasmtimeEngine::same(linker.engine(), &self.engine) {
            return Err(EngineError::new(
                "foreign Linker belongs to a different Engine",
            ));
        }
        let (declaration, signature) =
            self.foreign_signature(module, name, ForeignFunctionMode::Asynchronous)?;
        let authority = Arc::clone(&self.authority);
        linker
            .func_new(
                module,
                name,
                signature,
                move |mut caller, inputs, _outputs| {
                    check_foreign_caller(&caller, &authority)?;
                    let values = arguments(&mut caller, declaration.parameters(), inputs)?;
                    let n = declaration.parameters().len();
                    let resolve = resolver(&mut caller, &inputs[n])?;
                    let reject = resolver(&mut caller, &inputs[n + 1])?;
                    let completer = caller
                        .data_mut()
                        .embedding
                        .as_mut()
                        .unwrap()
                        .async_host
                        .register(resolve, reject, declaration.result())
                        .map_err(wasmtime::Error::new)?;
                    callback(&mut caller, values, completer)
                },
            )
            .map_err(|e| EngineError::new(format!("async foreign registration failed: {e:#}")))?;
        Ok(())
    }
}

fn resolver(
    caller: &mut Caller<'_, WasmStoreState>,
    value: &Val,
) -> wasmtime::Result<wasmtime::OwnedRooted<wasmtime::EqRef>> {
    let Val::AnyRef(Some(reference)) = value else {
        return Err(wasmtime::Error::msg("async foreign resolver is absent"));
    };
    reference
        .as_eqref(&mut *caller)?
        .ok_or_else(|| wasmtime::Error::msg("async foreign resolver is not an eqref"))?
        .to_owned_rooted(caller)
}

fn check_foreign_caller(
    caller: &Caller<'_, WasmStoreState>,
    authority: &Arc<()>,
) -> wasmtime::Result<()> {
    let state = caller
        .data()
        .embedding
        .as_ref()
        .ok_or_else(|| wasmtime::Error::msg("foreign callback has no embedding authority"))?;
    if !Arc::ptr_eq(&state.module, authority) {
        return Err(wasmtime::Error::msg(
            "foreign callback belongs to a different admitted program",
        ));
    }
    Ok(())
}
