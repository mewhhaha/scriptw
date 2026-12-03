use super::*;
use scriptw_aot_wasm::{EMBEDDING_HTTP_REQUEST, EMBEDDING_HTTP_REQUEST_ADMISSION};

/// Retained authority to enter the given same-Realm source closure with the
/// packed HTTP request signature. Reacquire it after restoring into a Store.
#[derive(Clone)]
pub struct HttpRequestEntry {
    callable: JsValue,
    function: CompletionFunc,
}

/// Twelve actuals for a bodyless request to a known HTTP method. The closure
/// consumes them in this order: request ID, context handle, completion handle,
/// flags, response limit, request limit, wall time, elapsed time, method code,
/// URL, optional input request ID and optional encoded headers.
pub struct HttpRequestArguments<'a> {
    pub request_id: &'a str,
    pub url: HostArgument<'a>,
    pub input_request_id: Option<&'a str>,
    pub headers: HostArgument<'a>,
    pub request_context_handle: u32,
    pub completion_handle: u32,
    pub max_response_body_bytes: u32,
    pub max_request_body_bytes: u32,
    pub flags: u32,
    pub method_code: u32,
    pub now_ms: f64,
    pub perf_ms: f64,
}

type Reference = Rooted<EqRef>;
type MaybeReference = Option<Reference>;

// The clocks travel as raw Number bits. The two unsigned pairs preserve all
// 32 bits of each handle and limit. Every pointer is a moving-GC root.
type HttpRequestParameters = (
    Reference,
    Reference,
    Reference,
    MaybeReference,
    MaybeReference,
    i64,
    i64,
    i32,
    i64,
    i64,
);

impl EmbeddedInstance {
    /// Attest one ordinary source closure for the packed request bridge.
    /// Missing bridge exports, other Realms and closures without a published
    /// extended entry return None before any user function is called.
    pub fn prepare_http_request_call(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        callable: &JsValue,
    ) -> Result<Option<HttpRequestEntry>, EngineError> {
        self.check_ready(store)?;
        callable.check(store)?;
        let Some(function) = self.roots.get_func(&mut *store, EMBEDDING_HTTP_REQUEST) else {
            return Ok(None);
        };
        let Some(admission) = self
            .roots
            .get_func(&mut *store, EMBEDDING_HTTP_REQUEST_ADMISSION)
        else {
            return Ok(None);
        };
        let function = CompletionFunc::new::<HttpRequestParameters>(&*store, function)
            .map_err(embedded_error)?;
        check_bridge::<(i32, i64, MaybeReference, Reference, Reference), i32>(&*store, admission)
            .map_err(embedded_error)?;
        run_on_execution_stack(|| {
            let mut roots = wasmtime::RootScope::new(store);
            let (tag, scalar, reference) = callable.parts(&mut roots)?;
            let (realm, _, program) = self.context(&mut roots)?;
            let mut result = [Val::I32(0)];
            admission
                .call(
                    &mut roots,
                    &[
                        Val::I32(tag),
                        Val::I64(scalar),
                        Val::AnyRef(reference.map(|r| r.to_anyref())),
                        realm.into(),
                        program.into(),
                    ],
                    &mut result,
                )
                .map_err(embedded_error)?;
            Ok((matches!(result, [Val::I32(1)])).then(|| HttpRequestEntry {
                callable: callable.clone(),
                function,
            }))
        })
    }

    /// Call the attested closure with undefined as the receiver. Fresh string
    /// factories and the final invocation share one guarded stack and scope.
    pub fn call_http_request(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        entry: &HttpRequestEntry,
        arguments: HttpRequestArguments<'_>,
    ) -> Result<JsCompletion, EngineError> {
        self.check_ready(store)?;
        entry.callable.check(store)?;
        if arguments.flags > 7 || arguments.method_code > 6 {
            return Err(EngineError::new("unsupported packed HTTP request options"));
        }
        check_http_string(store, arguments.url, false)?;
        check_http_string(store, arguments.headers, true)?;

        let handles = pack_u32_pair(
            arguments.request_context_handle,
            arguments.completion_handle,
        );
        let limits = pack_u32_pair(
            arguments.max_response_body_bytes,
            arguments.max_request_body_bytes,
        );
        let options = ((arguments.flags << 3) | arguments.method_code) as i32;
        run_on_execution_stack(|| {
            let mut roots = wasmtime::RootScope::new(store);
            let (_, _, callable) = entry.callable.parts(&mut roots)?;
            let callable =
                callable.ok_or_else(|| EngineError::new("missing retained HTTP closure"))?;
            let request_id = self.http_string(&mut roots, arguments.request_id)?;
            let url = self
                .http_string_argument(&mut roots, arguments.url)?
                .ok_or_else(|| EngineError::new("missing URL string"))?;
            let input_request_id = arguments
                .input_request_id
                .map(|value| self.http_string(&mut roots, value))
                .transpose()?;
            let headers = self.http_string_argument(&mut roots, arguments.headers)?;
            let completion = entry.function.call(
                &mut roots,
                &[
                    callable.into(),
                    request_id.into(),
                    url.into(),
                    Val::AnyRef(input_request_id.map(|r| r.to_anyref())),
                    Val::AnyRef(headers.map(|r| r.to_anyref())),
                    Val::I64(handles),
                    Val::I64(limits),
                    Val::I32(options),
                    Val::I64(arguments.now_ms.to_bits() as i64),
                    Val::I64(arguments.perf_ms.to_bits() as i64),
                ],
            );
            retained_call_completion(&mut roots, completion)
        })
    }

    fn http_string(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        text: &str,
    ) -> Result<Reference, EngineError> {
        let (tag, scalar, reference, kind, target) = self.string_completion(store, text)?;
        if check_gc_main_completion(kind, target).map_err(EngineError::new)?
            != CompletionKindIr::Normal
        {
            return Err(EngineError::new(
                "embedding value factory unexpectedly threw",
            ));
        }
        let value =
            GcHostValue::check(tag, scalar, reference.is_some()).map_err(EngineError::new)?;
        if value.tag() != JsValueKind::String {
            return Err(EngineError::new(
                "embedding factory did not return a string",
            ));
        }
        reference.ok_or_else(|| EngineError::new("missing embedding string root"))
    }

    fn http_string_argument(
        &self,
        store: &mut impl AsContextMut<Data = WasmStoreState>,
        argument: HostArgument<'_>,
    ) -> Result<MaybeReference, EngineError> {
        match argument {
            HostArgument::String(text) => self.http_string(store, text).map(Some),
            HostArgument::Value(value) => value.parts(store).map(|(_, _, reference)| reference),
            HostArgument::Null => Ok(None),
            _ => Err(EngineError::new("unsupported HTTP string operand")),
        }
    }
}

fn check_http_string(
    store: &WasmtimeStore<WasmStoreState>,
    argument: HostArgument<'_>,
    nullable: bool,
) -> Result<(), EngineError> {
    match argument {
        HostArgument::String(_) => Ok(()),
        HostArgument::Value(value) if value.kind() == JsValueKind::String => value.check(store),
        HostArgument::Null if nullable => Ok(()),
        _ => Err(EngineError::new("unsupported HTTP string operand")),
    }
}

fn pack_u32_pair(low: u32, high: u32) -> i64 {
    (u64::from(low) | (u64::from(high) << 32)) as i64
}
