use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

const FEATURES: &[&str] = &[
    "--mvp-features",
    "--enable-bulk-memory",
    "--enable-reference-types",
    "--enable-gc",
    "--enable-exception-handling",
    "--enable-tail-call",
    "--enable-multivalue",
    "--enable-extended-const",
    "--enable-sign-ext",
    "--enable-nontrapping-float-to-int",
    "--enable-mutable-globals",
    "--enable-simd",
    "--enable-multimemory",
    "--enable-threads",
];
const MAX_WASM_BYTES: u64 = 256 * 1024 * 1024;
const MAX_DIAGNOSTIC_BYTES: u64 = 16 * 1024;

pub(super) fn optimize(
    tool: &Path,
    input: &[u8],
    preserve_outlines: bool,
) -> Result<Vec<u8>, String> {
    let mut command = Command::new(tool);
    command.arg("-").args(FEATURES);
    if preserve_outlines {
        for prefix in super::OUTLINED_HELPER_PREFIXES {
            command.args(["--no-inline", "--pass-arg"]);
            command.arg(format!("no-inline@{prefix}*"));
        }
    }
    let mut child = command
        .args(["-Oz", "-o", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("starting wasm-opt {}: {e}", tool.display()))?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    // All three pipes must make progress even if the tool exits early or emits
    // diagnostics while still reading its input. Keep diagnostics bounded.
    std::thread::scope(|s| {
        let writer = s.spawn(move || stdin.write_all(input));
        let errors = s.spawn(move || -> io::Result<Vec<u8>> {
            let mut bytes = Vec::new();
            stderr
                .by_ref()
                .take(MAX_DIAGNOSTIC_BYTES)
                .read_to_end(&mut bytes)?;
            io::copy(&mut stderr, &mut io::sink())?;
            Ok(bytes)
        });
        let mut output = Vec::new();
        let read = stdout.take(MAX_WASM_BYTES + 1).read_to_end(&mut output);
        if output.len() as u64 > MAX_WASM_BYTES || read.is_err() {
            let _ = child.kill();
        }
        let status = child
            .wait()
            .map_err(|e| format!("waiting for wasm-opt: {e}"))?;
        let written = writer
            .join()
            .map_err(|_| "wasm-opt input worker panicked")?;
        let errors = errors
            .join()
            .map_err(|_| "wasm-opt diagnostics worker panicked")?
            .map_err(|e| format!("reading wasm-opt diagnostics: {e}"))?;
        if output.len() as u64 > MAX_WASM_BYTES {
            return Err("wasm-opt output exceeds the 256 MiB image limit".into());
        }
        read.map_err(|e| format!("reading wasm-opt output: {e}"))?;
        if !status.success() {
            return Err(format!(
                "wasm-opt {} exited with {status}: {}",
                tool.display(),
                String::from_utf8_lossy(&errors).trim()
            ));
        }
        written.map_err(|e| format!("writing wasm-opt input: {e}"))?;
        Ok(output)
    })
}
