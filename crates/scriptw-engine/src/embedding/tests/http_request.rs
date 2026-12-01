use super::*;

fn export(
    instance: &EmbeddedInstance,
    store: &mut WasmtimeStore<WasmStoreState>,
    name: &str,
) -> JsValue {
    let JsCompletion::Normal(value) = instance.get_export(store, name).unwrap() else {
        panic!("export {name} threw during lookup")
    };
    value
}

#[test]
fn packed_http_request_checks_authority_and_drains_exact_completion() {
    let app = artifact(
        r#"
        let jobs = 0;
        export function read() { return jobs; }
        export function observed(req,ctx,done,flags,output,input,now,perf,method,url,id,headers) {
          return arguments[2];
        }
        export function dispatch(req,ctx,done,flags,output,input,now,perf,method,url,id,headers) {
          if (req === "throw") throw 11;
          if (req === "reject") return Promise.reject(19);
          Promise.resolve().then(() => { jobs += 1; });
          return this === undefined && req === "request" && ctx === 4294967295
            && done === 2147483648 && flags === 5 && output === 73 && input === 1024
            && now === 1722123456789 && perf === 0.125 && method === 2
            && url === "https://example.test/"
            && ((id === "external" && headers === "encoded") || (id === null && headers === null));
        }
        "#,
        ForeignModuleRegistry::default(),
    );
    let runtime = EmbeddedRuntime::compile(&shared_wasm_engine().unwrap(), &app).unwrap();
    let mut store = store(&runtime, 0.0);
    let mut linker = linker(&runtime);
    runtime.register(&mut store, &mut linker).unwrap();
    let mut instance = runtime.instantiate(&mut store, &mut linker).unwrap();
    instance.initialize(&mut store).unwrap();
    let dispatch = export(&instance, &mut store, "dispatch");
    let observed = export(&instance, &mut store, "observed");
    let read = export(&instance, &mut store, "read");
    let entry = instance
        .prepare_http_request_call(&mut store, &dispatch)
        .unwrap()
        .unwrap();
    assert!(instance
        .prepare_http_request_call(&mut store, &observed)
        .unwrap()
        .is_none());

    let encoded = instance
        .value(
            &mut store,
            ForeignValue::StringUtf16("encoded".encode_utf16().collect()),
        )
        .unwrap();
    let url = instance
        .value(
            &mut store,
            ForeignValue::StringUtf16("https://example.test/".encode_utf16().collect()),
        )
        .unwrap();
    let arguments = |request_id, input_request_id, headers| HttpRequestArguments {
        request_id,
        url: HostArgument::Value(&url),
        input_request_id,
        headers,
        request_context_handle: u32::MAX,
        completion_handle: 1 << 31,
        max_response_body_bytes: 73,
        max_request_body_bytes: 1024,
        flags: 5,
        method_code: 2,
        now_ms: 1722123456789.0,
        perf_ms: 0.125,
    };
    assert!(matches!(
        instance.call_http_request(&mut store, &entry,
            arguments("request", Some("external"), HostArgument::Value(&encoded))).unwrap(),
        JsCompletion::Normal(value) if value.as_boolean() == Some(true)
    ));
    store.gc(None).unwrap();
    assert!(matches!(
        instance.call_http_request(&mut store, &entry, arguments("request", None, HostArgument::Null)).unwrap(),
        JsCompletion::Normal(value) if value.as_boolean() == Some(true)
    ));
    let mut invalid = arguments("request", None, HostArgument::Null);
    invalid.flags = 8;
    assert!(instance
        .call_http_request(&mut store, &entry, invalid)
        .is_err());
    let status = instance.call(&mut store, &read, None, &[]).unwrap();
    assert!(matches!(status, JsCompletion::Normal(value) if value.as_number() == Some(2.0)));

    assert!(matches!(
        instance.call_http_request(&mut store, &entry, arguments("throw", None, HostArgument::Null)).unwrap(),
        JsCompletion::Throw(value) if value.as_number() == Some(11.0)
    ));
    let completion = instance
        .call_http_request(
            &mut store,
            &entry,
            arguments("reject", None, HostArgument::Null),
        )
        .unwrap();
    let JsCompletion::Normal(promise) = completion else {
        panic!("expected returned Promise")
    };
    assert!(matches!(
        instance.promise_state(&mut store, &promise).unwrap(),
        JsPromiseState::Rejected(value) if value.as_number() == Some(19.0)
    ));
    assert!(matches!(
        instance.pump(&mut store).unwrap(),
        EmbeddedEvaluation::Settled(JsCompletion::Normal(_))
    ));
    assert!(instance.checkpoint_has_no_work(&mut store).unwrap());
}
