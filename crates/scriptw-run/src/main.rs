use scriptw_engine::{
    configure_precompiled_wasm_runtime, EmbeddedRuntime, HostHooks, ObservedCompletion,
    ObservedJsValue, PrecompiledEmbeddedProgram, RealmBuilder, RunOutcome,
};
use std::ffi::OsStr;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

#[cfg(not(feature = "standalone-only"))]
const USAGE: &str = "Usage: scriptw-run <image.swep>";
#[cfg(feature = "standalone-only")]
const USAGE: &str = "Usage: scriptw-run <image.swep> (standalone images only)";

fn write_stdout_line(text: impl std::fmt::Display) {
    if let Err(error) = writeln!(std::io::stdout().lock(), "{text}") {
        // HostHooks::print_line cannot return an error to the evaluator.
        // Never report a successful run after losing any of its output.
        let _ = writeln!(std::io::stderr(), "cannot write to stdout: {error}");
        std::process::exit(1);
    }
}

struct StdoutHostHooks;

impl HostHooks for StdoutHostHooks {
    fn report_exception(&self, text: &str) {
        eprintln!("{text}");
    }

    fn print_line(&self, text: &str) {
        write_stdout_line(text);
    }
}

fn main() -> ExitCode {
    match run(|_| {}, cfg!(target_os = "linux")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn run(phase: impl FnMut(&'static str), exit_after_output: bool) -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let image = args
        .next()
        .ok_or_else(|| format!("missing image path\n{USAGE}"))?;
    if args.next().is_some() {
        return Err(format!("expected exactly one image path\n{USAGE}"));
    }
    match image.to_str() {
        Some("--help") => {
            write_stdout_line(format_args!(
                "{USAGE}\n\nRun a trusted image from scriptw precompile. Keep the image file unchanged during execution."
            ));
            Ok(())
        }
        Some("--version") => {
            write_stdout_line(concat!("scriptw-run ", env!("CARGO_PKG_VERSION")));
            Ok(())
        }
        _ => {
            let path = Path::new(&image);
            if path.extension() != Some(OsStr::new("swep")) {
                return Err(format!(
                    "expected a .swep image, got {}\n{USAGE}",
                    path.display()
                ));
            }
            run_image(path, phase, exit_after_output)
        }
    }
}

#[allow(unsafe_code)]
fn run_image(
    path: &Path,
    mut phase: impl FnMut(&'static str),
    exit_after_output: bool,
) -> Result<(), String> {
    phase("startup");
    // SAFETY: Invoking the runner supplies a trusted, same-build producer
    // image and promises to keep the opened inode unchanged until exit.
    // Every derived Wasmtime owner is scoped to this invocation.
    let image = unsafe { PrecompiledEmbeddedProgram::from_file_for_single_run(path) };
    #[cfg(not(feature = "standalone-only"))]
    let image = image.map_err(|error| error.to_string())?;
    // A linked image can fail receipt validation before we get a typed
    // image. Keep the loader's diagnostic even for unrelated file errors.
    #[cfg(feature = "standalone-only")]
    let image = image.map_err(|error| {
        format!("{error}\nThis runner accepts standalone images only. For linked images, rebuild scriptw-run without standalone-only")
    })?;
    // A unified Cargo build can still include the compiler's runtime.
    #[cfg(feature = "standalone-only")]
    if image.runtime_key().is_some() {
        return Err(
            "image requires the shared runtime. Rebuild scriptw-run without standalone-only".into(),
        );
    }
    phase("image");
    let mut config = wasmtime::Config::new();
    configure_precompiled_wasm_runtime(&mut config);
    let engine = wasmtime::Engine::new(&config)
        .map_err(|error| format!("cannot create the precompiled Wasmtime Engine: {error:#}"))?;
    phase("engine");
    let runtime =
        EmbeddedRuntime::from_precompiled(&engine, &image).map_err(|error| error.to_string())?;
    phase("attach");
    let prepared = runtime
        .prepare_standard()
        .map_err(|error| error.to_string())?;
    phase("link");
    let realm = RealmBuilder::new()
        .with_host_hooks(Box::new(StdoutHostHooks))
        .build();
    let state = runtime
        .new_state(realm, ())
        .map_err(|error| error.to_string())?;
    let mut store = wasmtime::Store::new(&engine, state);
    store.limiter(|state| state.limits_mut());
    phase("state");
    let instance = prepared
        .instantiate(&mut store)
        .map_err(|error| error.to_string())?;
    phase("instantiate");
    let observed = instance
        .evaluate(&mut store)
        .map_err(|error| error.to_string())?;
    phase("evaluate");
    match observed.completion {
        ObservedCompletion::Normal(value) => {
            let outcome = RunOutcome {
                backend_used: observed.backend_used,
                note: format_completion(&value),
            };
            write_stdout_line(format_args!("run outcome: {outcome:?}"));
            if exit_after_output {
                // In the single-shot runner the kernel can reclaim the store,
                // engine and image mappings together. The diagnostic runner
                // returns normally to measure teardown.
                std::io::stdout()
                    .flush()
                    .map_err(|error| format!("cannot flush stdout: {error}"))?;
                std::process::exit(0);
            }
            Ok(())
        }
        ObservedCompletion::Throw(value) => {
            Err(format!("uncaught throw: {}", format_completion(&value)))
        }
    }
}

fn format_completion(value: &ObservedJsValue) -> String {
    let completion = match value {
        ObservedJsValue::Undefined => "undefined(undefined)".to_owned(),
        ObservedJsValue::Null => "null(null)".to_owned(),
        ObservedJsValue::Boolean(value) => format!("boolean({value})"),
        ObservedJsValue::Number(value) => format!("number({})", value.to_f64()),
        ObservedJsValue::String(units) => format!("string({})", String::from_utf16_lossy(units)),
        ObservedJsValue::BigInt(value) => format!("bigint({}n)", value.as_str()),
        ObservedJsValue::Symbol => "symbol".to_owned(),
        ObservedJsValue::Object => "object".to_owned(),
    };
    format!("wasm-aot completion: {completion}")
}
