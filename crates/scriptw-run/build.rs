//! Select the full runner's link mode without changing the compiler, the
//! shared runtime or any other package's Cargo fingerprint.
use std::{env, path::Path, process::Command};

fn query(program: &str, args: &[&str]) -> Option<String> {
    let result = Command::new(program).args(args).output().ok()?;
    result.status.success().then_some(())?;
    String::from_utf8(result.stdout).ok()
}

fn system_file(name: &str) -> Option<String> {
    let path = query("cc", &[&format!("-print-file-name={name}")])?;
    let path = path.trim();
    if path.contains([',', '\r', '\n'])
        || !Path::new(path).is_absolute()
        || !Path::new(path).is_file()
    {
        return None;
    }
    Some(path.to_owned())
}

fn static_pie() -> Option<Vec<String>> {
    // Restrict this to the workspace's native cc + lld link. Custom
    // toolchains and cross builds retain their own choice of CRT.
    const TARGET: &str = "x86_64-unknown-linux-gnu";
    if env::var("TARGET").as_deref() != Ok(TARGET)
        || env::var("HOST").as_deref() != Ok(TARGET)
        || env::var("PROFILE").as_deref() != Ok("release")
        || env::var_os("RUSTC_LINKER").is_some()
        || env::var("CARGO_ENCODED_RUSTFLAGS").as_deref() != Ok("-C\x1flink-arg=-fuse-ld=lld")
    {
        return None;
    }
    // glibc's self-relocator needs DT_RELR support for packed relocations.
    let version = query("getconf", &["GNU_LIBC_VERSION"])?;
    let minor = version
        .trim()
        .strip_prefix("glibc 2.")?
        .parse::<u32>()
        .ok()?;
    if minor < 36 || !query("ld.lld", &["--help"])?.contains("--remap-inputs=") {
        return None;
    }
    system_file("rcrt1.o")?;
    let mut args = vec!["-static-pie".into(), "-Wl,-z,pack-relative-relocs".into()];
    // rustc explicitly selects dynamic system libraries before the final
    // link arguments. -static-pie alone would omit the ELF interpreter but
    // leave shared inputs in the link. Resolve those inputs as archives
    // before enabling the static startup files. Use cc's own search paths.
    for (shared, archive) in [
        ("libc", "libc"),
        ("libm", "libm"),
        ("libgcc_s", "libgcc_eh"),
        ("libpthread", "libpthread"),
        ("libdl", "libdl"),
        ("librt", "librt"),
        ("libutil", "libutil"),
    ] {
        let path = system_file(&format!("{archive}.a"))?;
        args.push(format!("-Wl,--remap-inputs=*/{shared}.so={path}"));
    }
    args.push("-lgcc".into());
    Some(args)
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=SCRIPTW_RUN_DYNAMIC");
    if env::var_os("SCRIPTW_RUN_DYNAMIC").is_some() {
        return;
    }
    if let Some(args) = static_pie() {
        for arg in args {
            println!("cargo:rustc-link-arg-bins={arg}");
        }
    }
}
