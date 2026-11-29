//! Shared benchmark-only host. External native images require trusted producers.
// Rustc links an unused `--extern` crate only when the code names it; this
// makes `--features jemalloc` install the lib's global allocator here too.
// The whole process then runs on jemalloc, its execution phases included,
// unlike scriptw-precompiled-consumer and the runtime examples.
#[cfg(feature = "jemalloc")]
use scriptw_cli as _;
#[path = "benchmark_common/thread_cpu.rs"]
mod benchmark_thread_cpu;
#[path = "runtime_precompiled/callable.rs"]
mod callable;
#[path = "runtime_precompiled/consume.rs"]
#[allow(dead_code)]
mod consume;
#[path = "runtime_precompiled/phase_barriers.rs"]
mod phase_barriers;
#[path = "runtime_precompiled/produce.rs"]
#[allow(dead_code)]
mod produce;
#[path = "runtime_precompiled/residency.rs"]
mod residency;
#[path = "compiler_precompiled_baseline/wasi/envelope.rs"]
mod wasi_envelope;

include!("runtime_precompiled/shared.rs");
use scriptw_engine::PrecompiledEmbeddedProgram;
#[path = "compiler_precompiled_baseline/wasi/produce.rs"]
mod wasi_produce;

fn prepare_scriptw(fixtures: &Path, output: &Path) -> Result<Value, String> {
    let mut report = produce::run_with_config(fixtures, output, configure_producer)?;
    for case in report["cases"]
        .as_array_mut()
        .ok_or("missing producer cases")?
    {
        let name = case["file"].as_str().ok_or("missing producer file")?;
        let wasm_name = format!("{name}.wasm");
        let image_name = case["image"].as_str().ok_or("missing producer image")?;
        // SAFETY: this process just wrote the image in its own directory and
        // keeps the inode unchanged while extracting raw P.
        let image = unsafe { PrecompiledEmbeddedProgram::from_file(&output.join(image_name)) }
            .map_err(|e| e.to_string())?;
        write_new(&output.join(&wasm_name), image.program_wasm())?;
        case["wasm"] = json!(wasm_name);
    }
    report["compiler_enabled"] = json!(true); // precompile required a real compiler.
    let report = decorate(report, "scriptw");
    // Preserve the delegated producer's original receipt, then publish the
    // augmented receipt in this newly created, exclusively owned directory.
    fs::rename(
        output.join("producer.json"),
        output.join("scriptw-producer.json"),
    )
    .map_err(|e| e.to_string())?;
    write_new(&output.join("producer.json"), report.to_string().as_bytes())?;
    Ok(report)
}

fn execute_scriptw(args: &[String]) -> Result<Value, String> {
    let mut report = consume::run_with_config(
        Path::new(&args[1]),
        &args[2],
        &args[3],
        &args[4],
        configure_fresh_store_consumer,
    )?;
    for row in report["observations"]
        .as_array_mut()
        .ok_or("missing observations")?
    {
        // The delegated path has already required normal completion and exact
        // output. It rejects reported exceptions rather than returning rows.
        row["stderr"] = json!("");
        row["matched"] = json!(true);
    }
    Ok(decorate(report, "scriptw"))
}

fn prepare_retained(args: &[String]) -> Result<Value, String> {
    if !(3..=4).contains(&args.len()) {
        return Err(
            "usage: prepare-retained FIXTURES NEW_DIRECTORY [fast|speed|size-optimized]".into(),
        );
    }
    let policy = callable::NativePolicy::parse(args.get(3).map(String::as_str))?;
    callable::prepare(Path::new(&args[1]), Path::new(&args[2]), policy)
}

fn run() -> Result<Value, String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    // Bind/read the executable identically before either adapter's measured
    // load endpoints. Subsequent identity() calls use its immutable cached owner.
    let mut identity = identity()?;
    match (args.first().map(String::as_str), args.len()) {
        (Some("identity"), 1) => {
            identity["schema"] = json!("scriptw-precompiled-shared-host-v1");
            Ok(decorate(identity, "shared"))
        }
        (Some("prepare-scriptw"), 3) => prepare_scriptw(Path::new(&args[1]), Path::new(&args[2])),
        (Some("prepare-retained"), _) => prepare_retained(&args),
        (Some("prepare-wasi"), 3) => wasi_produce::prepare(Path::new(&args[1]), Path::new(&args[2])),
        (Some("execute-scriptw"), 5) => execute_scriptw(&args),
        (Some("execute-retained"), 5) => callable::execute(Path::new(&args[1]), &args[2], &args[3], &args[4]),
        (Some("execute-wasi"), 5) => Err("shared-host WASI execution requires a WASIp1 linker for wtime-aot-host; use the standalone wasi_baseline example for Wasmtime 47".into()),
        _ => Err("usage: compiler_precompiled_baseline identity | prepare-scriptw FIXTURES NEW_DIRECTORY | prepare-retained FIXTURES NEW_DIRECTORY [fast|speed|size-optimized] | prepare-wasi INPUT.wasm NEW_IMAGE | execute-{scriptw|wasi|retained} IMAGE EXPECTED_STDOUT SAMPLES WARMUPS".into()),
    }
}

fn main() {
    let one_arena =
        !cfg!(feature = "jemalloc") && executes_only(std::env::args().nth(1).as_deref());
    let result = (if one_arena {
        use_one_malloc_arena()
    } else {
        Ok(())
    })
    .and_then(|()| {
        std::thread::Builder::new()
            .stack_size(WORKER_STACK_BYTES)
            .spawn(run)
            .map_err(|e| e.to_string())
    })
    .and_then(|thread| {
        thread
            .join()
            .map_err(|_| "shared precompiled host panicked".to_owned())
    })
    .and_then(|result| result);
    match result {
        Ok(value) => println!("{value}"),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_cli_rejects_invalid_arguments_before_filesystem_access() {
        for arguments in [
            vec!["prepare-retained"],
            vec!["prepare-retained", "fixtures"],
            vec!["prepare-retained", "fixtures", "output", "unknown"],
            vec!["prepare-retained", "fixtures", "output", "fast", "extra"],
        ] {
            let arguments: Vec<String> = arguments.into_iter().map(str::to_owned).collect();
            let error = prepare_retained(&arguments).unwrap_err();
            assert!(
                error.contains("usage:") || error.contains("native policy"),
                "{error}"
            );
        }
    }
}
