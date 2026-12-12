//! Execute the public WASI artifact with a deterministic Preview 1 host.
//! Deliver one byte per write, including inside a UTF-8 code point.
use scriptw_engine::{
    configure_wasm_runtime, CompilationJobs, CompileOptions, Engine, NativeCompilationPolicy,
    RealmBuilder, WasiEmitOptions,
};
use wasmtime::{Caller, Config, Extern, Linker, Memory, Module, Store, Trap};

const WASI: &str = "wasi_snapshot_preview1";

fn command(source: &str) -> Module {
    let compiler = Engine::new(RealmBuilder::new().build());
    let unit = compiler
        .compile_script(source, CompileOptions::default())
        .unwrap();
    let artifact = compiler
        .emit_wasm_wasi(&unit, WasiEmitOptions::default())
        .unwrap();
    assert!(artifact.runtime.is_none());
    let mut config = Config::new();
    configure_wasm_runtime(
        &mut config,
        NativeCompilationPolicy::Fast,
        CompilationJobs::current(),
    );
    let engine = wasmtime::Engine::new(&config).unwrap();
    Module::new(&engine, artifact.bytes).unwrap()
}

#[derive(Clone, Copy, Debug)]
enum Fault {
    Clock,
    Write,
    Stalled,
    Overreported,
}

struct Host {
    time_ns: Option<u64>,
    output: Vec<u8>,
    fault: Option<Fault>,
}

fn memory(caller: &mut Caller<'_, Host>) -> Memory {
    let Some(Extern::Memory(memory)) = caller.get_export("memory") else {
        panic!("WASI commands must export memory");
    };
    memory
}

fn fd_write(mut caller: Caller<'_, Host>, fd: i32, iovs: i32, count: i32, result: i32) -> i32 {
    assert_eq!(fd, 1);
    let mem = memory(&mut caller);
    // Fail on the retry. Consume the fault so a broken retry loop cannot
    // spin forever on the same zero-progress response.
    if !caller.data().output.is_empty() {
        if let Some(fault) = caller.data_mut().fault.take() {
            let reported = match fault {
                Fault::Write => return 29, // WASI errno IO
                Fault::Stalled => 0u32,
                Fault::Overreported => u32::MAX,
                Fault::Clock => panic!("write before clock read"),
            };
            mem.write(&mut caller, result as usize, &reported.to_le_bytes())
                .unwrap();
            return 0;
        }
    }
    for i in 0..count {
        let mut iov = [0; 8];
        mem.read(&caller, (iovs + 8 * i) as usize, &mut iov)
            .unwrap();
        if iov[4..] == [0; 4] {
            continue;
        }
        let ptr = u32::from_le_bytes(iov[..4].try_into().unwrap());
        let mut byte = [0];
        mem.read(&caller, ptr as usize, &mut byte).unwrap();
        caller.data_mut().output.push(byte[0]);
        mem.write(&mut caller, result as usize, &1u32.to_le_bytes())
            .unwrap();
        return 0;
    }
    panic!("fd_write received no bytes");
}

fn clock_time_get(mut caller: Caller<'_, Host>, id: i32, _: i64, ptr: i32) -> i32 {
    assert_eq!(id, 0, "Date.now uses CLOCK_REALTIME");
    let nanos = caller
        .data_mut()
        .time_ns
        .take()
        .expect("single time sample");
    if matches!(caller.data().fault, Some(Fault::Clock)) {
        return 29;
    }
    memory(&mut caller)
        .write(&mut caller, ptr as usize, &nanos.to_le_bytes())
        .unwrap();
    0
}

fn run(module: &Module, time_ns: Option<u64>, fault: Option<Fault>) -> Vec<u8> {
    let mut linker = Linker::new(module.engine());
    linker.func_wrap(WASI, "fd_write", fd_write).unwrap();
    if time_ns.is_some() {
        linker
            .func_wrap(WASI, "clock_time_get", clock_time_get)
            .unwrap();
    }
    let mut store = Store::new(
        module.engine(),
        Host {
            time_ns,
            output: Vec::new(),
            fault,
        },
    );
    let instance = linker.instantiate(&mut store, module).unwrap();
    assert!(store.data().output.is_empty());
    assert_eq!(store.data().time_ns, time_ns);
    let start = instance
        .get_typed_func::<(), ()>(&mut store, "_start")
        .unwrap();
    let result = start.call(&mut store, ());
    if let Some(fault) = fault {
        let error = result.expect_err("WASI failure must trap");
        assert!(
            matches!(
                error.downcast_ref::<Trap>(),
                Some(Trap::UnreachableCodeReached)
            ),
            "{fault:?}: {error}"
        );
    } else {
        result.unwrap();
    }
    assert!(store.data().time_ns.is_none());
    std::mem::take(&mut store.data_mut().output)
}

fn check_writes(module: &Module, time: Option<u64>, expected: &[u8]) {
    assert_eq!(run(module, time, None), expected);
    for fault in [Fault::Write, Fault::Stalled, Fault::Overreported] {
        assert_eq!(run(module, time, Some(fault)), &expected[..1]);
    }
}

#[test]
fn constant_lines_resume_at_the_next_byte() {
    let module = command(r#"print("a🌙\u0000"); print("");"#);
    check_writes(&module, None, "a🌙\0\n\n".as_bytes());
}

#[test]
fn clock_driven_output_uses_the_host_sample_and_traps_on_io_failure() {
    let module = command(
        "var n=Date.now()%4+4; print(n);
        (function(){var s=0; for(var i=0;i<n;i++) s+=i; print(s);})();",
    );
    // One nanosecond before a millisecond boundary. Converting to f64
    // before dividing the unsigned timestamp would round up.
    let time = Some(1_700_000_000_003_999_999);
    assert_eq!(run(&module, Some(0), None), b"4\n6\n");
    check_writes(&module, time, b"7\n21\n");
    assert!(run(&module, time, Some(Fault::Clock)).is_empty());
}
