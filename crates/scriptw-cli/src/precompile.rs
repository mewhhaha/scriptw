//! `scriptw precompile`: the embedder's precompiled image, produced ahead of
//! deployment through the same API an embedder calls.
mod native_outline;
mod native_startup;
mod profile_digest;

use scriptw_engine::{
    configure_wasm_runtime, CompilationJobs, CompileOptions, EmbeddedRuntime, Engine,
    ExecutionProfileUse, HostSurfacePolicy, NativeCompilationPolicy, NativeFunctionPlacement,
    NativeStartupLayoutMap, PrecompiledProgramFormat, RealmBuilder,
};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PrecompilePolicy {
    #[default]
    Speed,
    Fast,
    Size,
}

impl PrecompilePolicy {
    fn native(self) -> NativeCompilationPolicy {
        match self {
            Self::Speed => NativeCompilationPolicy::Speed,
            Self::Size => NativeCompilationPolicy::SizeOptimized,
            Self::Fast => NativeCompilationPolicy::Fast,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Speed => "speed",
            Self::Fast => "fast",
            Self::Size => "size",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct PrecompileArgs {
    policy: PrecompilePolicy,
    source: String,
    module: bool,
    standalone: bool,
    static_builtins: bool,
    native_only: bool,
    size_optimizer: Option<PathBuf>,
    native_layout: Option<PathBuf>,
    native_layout_map: Option<PathBuf>,
    native_outline: Option<PathBuf>,
    native_startup: Option<PathBuf>,
    native_startup_map: Option<PathBuf>,
    output: PathBuf,
    /// An execution profile of this same program and compiler to build
    /// with (feature `profile-experiments` only).
    #[cfg(feature = "profile-experiments")]
    profile: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<PrecompileArgs, String> {
    let mut policy = None;
    let mut source = None;
    let mut force_module = false;
    let mut standalone = false;
    let mut static_builtins = false;
    let mut native_only = false;
    let mut size_optimizer = None;
    let mut native_layout = None;
    let mut native_layout_map = None;
    let mut native_outline = None;
    let mut native_startup = None;
    let mut native_startup_map = None;
    let mut output = None;
    #[cfg(feature = "profile-experiments")]
    let mut profile = None;
    let mut args = args.iter();
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--policy" if policy.is_none() => {
                policy = Some(match args.next().map(String::as_str) {
                    Some("speed") => PrecompilePolicy::Speed,
                    Some("fast") => PrecompilePolicy::Fast,
                    Some("size") => PrecompilePolicy::Size,
                    Some(value) => {
                        return Err(format!(
                            "unknown --policy value: {value} (expected speed, fast, or size)"
                        ))
                    }
                    None => return Err("--policy needs speed, fast, or size".into()),
                });
            }
            "-o" | "--output" if output.is_none() => {
                let path = args
                    .next()
                    .filter(|path| !path.is_empty())
                    .ok_or_else(|| format!("{argument} needs an image path"))?;
                output = Some(PathBuf::from(path));
            }
            #[cfg(feature = "profile-experiments")]
            "--profile" if profile.is_none() => {
                let path = args
                    .next()
                    .filter(|path| !path.is_empty())
                    .ok_or_else(|| "--profile needs an execution profile path".to_owned())?;
                profile = Some(PathBuf::from(path));
            }
            "--size-optimizer" if size_optimizer.is_none() => {
                let path = args
                    .next()
                    .filter(|path| !path.is_empty() && !path.starts_with('-'))
                    .ok_or_else(|| "--size-optimizer needs a trusted wasm-opt path".to_owned())?;
                size_optimizer = Some(PathBuf::from(path));
            }
            "--native-layout" if native_layout.is_none() => {
                native_layout = Some(layout_path(argument, args.next())?);
            }
            "--native-layout-map" if native_layout_map.is_none() => {
                native_layout_map = Some(layout_path(argument, args.next())?);
            }
            "--native-outline" if native_outline.is_none() => {
                native_outline = Some(layout_path(argument, args.next())?);
            }
            "--native-startup" if native_startup.is_none() => {
                native_startup = Some(layout_path(argument, args.next())?);
            }
            "--native-startup-map" if native_startup_map.is_none() => {
                native_startup_map = Some(layout_path(argument, args.next())?);
            }
            "--module" if !force_module => force_module = true,
            "--standalone" if !standalone => standalone = true,
            "--pruning" if !static_builtins => {
                if args.next().map(String::as_str) != Some("static") {
                    return Err("precompile supports only --pruning static".into());
                }
                static_builtins = true;
            }
            "--native-only" if !native_only => native_only = true,
            "--policy"
            | "-o"
            | "--output"
            | "--module"
            | "--standalone"
            | "--native-only"
            | "--size-optimizer"
            | "--native-layout"
            | "--native-layout-map"
            | "--native-outline"
            | "--native-startup"
            | "--native-startup-map" => {
                return Err(format!("{argument} may only be specified once"));
            }
            #[cfg(feature = "profile-experiments")]
            "--profile" => {
                return Err(format!("{argument} may only be specified once"));
            }
            value if !value.starts_with('-') && source.is_none() => source = Some(value.to_owned()),
            value => return Err(format!("unknown precompile argument: {value}")),
        }
    }
    let source = source.ok_or_else(|| "precompile needs a source file".to_string())?;
    Ok(PrecompileArgs {
        policy: policy.unwrap_or_default(),
        module: force_module || super::is_module_path(&source),
        standalone,
        static_builtins,
        native_only,
        size_optimizer,
        native_layout,
        native_layout_map,
        native_outline,
        native_startup,
        native_startup_map,
        source,
        output: output.ok_or_else(|| "precompile needs -o IMAGE".to_string())?,
        #[cfg(feature = "profile-experiments")]
        profile,
    })
}

fn layout_path(flag: &str, value: Option<&String>) -> Result<PathBuf, String> {
    value
        .filter(|path| !path.is_empty() && !path.starts_with('-'))
        .map(PathBuf::from)
        .ok_or_else(|| format!("{flag} needs a file path"))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PlacementFile {
    format: String,
    wasm_sha256: String,
    defined_order: Vec<u32>,
}

fn read_native_layout(path: &Path) -> Result<NativeFunctionPlacement, String> {
    let read = || {
        let profile: PlacementFile =
            serde_json::from_slice(&fs::read(path).map_err(|error| error.to_string())?)
                .map_err(|error| error.to_string())?;
        if profile.format != "scriptw-native-layout-v1" {
            return Err("unsupported native layout profile format".into());
        }
        let digest = profile_digest::parse_sha256(&profile.wasm_sha256, "wasm_sha256")?;
        NativeFunctionPlacement::new(digest, profile.defined_order)
            .map_err(|error| error.to_string())
    };
    read().map_err(|error| format!("{}: {error}", path.display()))
}

fn load_outline(
    path: &Path,
    placement: Option<NativeFunctionPlacement>,
) -> Result<NativeFunctionPlacement, String> {
    let profile = native_outline::read_native_outline(path)?;
    let mut functions: Vec<_> = profile
        .functions
        .into_iter()
        .map(|function| wasmtime::NativeOutlineFunction {
            defined_ordinal: function.defined_ordinal,
            body_sha256: function.body_sha256,
            sites: function
                .sites
                .into_iter()
                .map(|[start, end, group]| wasmtime::NativeOutlineSite { start, end, group })
                .collect(),
        })
        .collect();
    functions.sort_unstable_by_key(|function| function.defined_ordinal);
    let load = || {
        let outline = wasmtime::NativeOutlinePlan::new(functions)?;
        let placement = match placement {
            Some(placement) => placement,
            None => NativeFunctionPlacement::new(profile.wasm_sha256, Vec::new())
                .map_err(|error| error.to_string())?,
        };
        placement
            .with_outline(profile.wasm_sha256, outline)
            .map_err(|error| error.to_string())
    };
    load().map_err(|error| format!("{}: {error}", path.display()))
}

fn hex_digest(digest: [u8; 32]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn load_startup(path: &Path) -> Result<wasmtime::NativeStartupPlan, String> {
    let profile = native_startup::read_native_startup(path)?;
    let mut functions: Vec<_> = profile
        .functions
        .into_iter()
        .map(|function| wasmtime::NativeStartupFunction {
            defined_ordinal: function.defined_ordinal,
            block_count: function.block_count,
            hot_blocks: function.hot_blocks,
        })
        .collect();
    functions.sort_unstable_by_key(|function| function.defined_ordinal);
    wasmtime::NativeStartupPlan::new(profile.wasm_sha256, functions, profile.metadata_adjacent)
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn publish_startup_map(path: &Path, map: NativeStartupLayoutMap) -> Result<(), String> {
    let functions: Vec<_> = map
        .layout
        .functions
        .into_iter()
        .map(|function| {
            serde_json::json!({
                "defined_ordinal": function.defined_ordinal,
                "entry": function.entry,
                "cold": function.cold,
                "local_rodata": function.local_rodata,
                "blocks": function.blocks,
            })
        })
        .collect();
    let receipt = serde_json::json!({
        "format": "scriptw-native-startup-map-v1",
        "image_sha256": hex_digest(map.image_sha256),
        "wasm_sha256": hex_digest(map.wasm_sha256),
        "store_metadata": map.layout.store_metadata,
        "functions": functions,
    });
    let bytes = serde_json::to_vec_pretty(&receipt).map_err(|error| error.to_string())?;
    publish(path, &bytes)
}

fn publication_location(path: &Path) -> Option<PathBuf> {
    let parent = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    Some(
        fs::canonicalize(parent.unwrap_or_else(|| Path::new(".")))
            .ok()?
            .join(path.file_name()?),
    )
}

/// The execution profile `--profile` names, decoded.
#[cfg(feature = "profile-experiments")]
fn execution_profile(arguments: &PrecompileArgs) -> Result<ExecutionProfileUse, String> {
    let Some(profile) = &arguments.profile else {
        return Ok(ExecutionProfileUse::None);
    };
    let bytes =
        fs::read(profile).map_err(|error| format!("cannot read {}: {error}", profile.display()))?;
    scriptw_engine::ExecutionProfile::decode(&bytes)
        .map(|profile| ExecutionProfileUse::Apply(std::sync::Arc::new(profile)))
        .map_err(|error| format!("{}: {error}", profile.display()))
}

/// Without the feature a precompiled image is never profiled.
#[cfg(not(feature = "profile-experiments"))]
fn execution_profile(_: &PrecompileArgs) -> Result<ExecutionProfileUse, String> {
    Ok(ExecutionProfileUse::None)
}

pub(super) fn command(
    args: Vec<String>,
    host_surface_policy: HostSurfacePolicy,
) -> Result<(), String> {
    let arguments = parse(&args)?;
    let execution_profile = execution_profile(&arguments)?;
    let PrecompileArgs {
        policy,
        source: path,
        module,
        standalone,
        static_builtins,
        native_only,
        size_optimizer,
        native_layout,
        native_layout_map,
        native_outline,
        native_startup,
        native_startup_map,
        output,
        ..
    } = arguments;
    if native_layout_map.is_some() && (native_startup.is_some() || native_startup_map.is_some()) {
        return Err("use --native-startup-map to record ranges for a startup layout".into());
    }
    if native_layout_map
        .as_ref()
        .or(native_startup_map.as_ref())
        .is_some_and(|map| {
            map == &output
                || publication_location(map)
                    .is_some_and(|location| Some(location) == publication_location(&output))
        })
    {
        return Err("the native layout map and image need distinct output paths".into());
    }
    let placement = native_layout
        .as_deref()
        .map(read_native_layout)
        .transpose()?;
    let placement = match native_outline {
        Some(path) => Some(load_outline(&path, placement)?),
        None => placement,
    };
    let startup = native_startup.as_deref().map(load_startup).transpose()?;
    let source = super::read_source(&path)?;
    let compiler = Engine::new(RealmBuilder::new().build());
    let has_execution_profile = !matches!(execution_profile, ExecutionProfileUse::None);
    let options = CompileOptions {
        filename: Some(path.clone()),
        host_surface_policy,
        execution_profile,
        ..CompileOptions::default()
    };
    let unit = if module {
        compiler.compile_module(&source, options)
    } else {
        compiler.compile_script(&source, options)
    }
    .map_err(|error| error.to_string())?;
    let can_prune_standalone = !module
        && policy != PrecompilePolicy::Fast
        && standalone
        && !has_execution_profile
        && size_optimizer.is_none()
        && placement.is_none()
        && native_layout_map.is_none()
        && startup.is_none()
        && native_startup_map.is_none();
    if static_builtins && !can_prune_standalone {
        return Err("--pruning static requires --standalone on a script with speed or size policy and no profile, optimizer or layout options".into());
    }
    let pruned_standalone = if static_builtins {
        compiler
            .emit_wasm_standalone_pruned(&unit, policy == PrecompilePolicy::Size)
            .map_err(|error| error.to_string())?
    } else {
        None
    };
    let artifact = match pruned_standalone {
        Some(artifact) => artifact,
        None => match policy {
            _ if standalone => {
                compiler.emit_wasm_standalone(&unit, policy == PrecompilePolicy::Size)
            }
            PrecompilePolicy::Size => compiler.emit_wasm_compact(&unit),
            PrecompilePolicy::Speed | PrecompilePolicy::Fast => compiler.emit_wasm(&unit),
        }
        .map_err(|error| error.to_string())?,
    };
    drop(unit);
    drop(compiler);
    let jobs = CompilationJobs::current();
    let mut config = wasmtime::Config::new();
    configure_wasm_runtime(&mut config, policy.native(), jobs);
    let engine = wasmtime::Engine::new(&config)
        .map_err(|error| format!("cannot create the Wasmtime Engine: {error:#}"))?;
    let format = if native_only {
        PrecompiledProgramFormat::NativeOnly
    } else {
        PrecompiledProgramFormat::PortableAndNative
    };
    let image = if startup.is_some() || native_startup_map.is_some() {
        let (image, map) = EmbeddedRuntime::precompile_with_native_startup_layout(
            &engine,
            &artifact,
            size_optimizer.as_deref(),
            format,
            placement.as_ref(),
            startup.as_ref(),
        )
        .map_err(|error| error.to_string())?;
        if let Some(map_path) = native_startup_map {
            publish_startup_map(&map_path, map)?;
        }
        image
    } else if placement.is_some() || native_layout_map.is_some() {
        let (image, map) = EmbeddedRuntime::precompile_with_native_layout(
            &engine,
            &artifact,
            size_optimizer.as_deref(),
            format,
            placement.as_ref(),
        )
        .map_err(|error| error.to_string())?;
        if let Some(map_path) = native_layout_map {
            let functions: Vec<_> = map
                .functions
                .iter()
                .map(|function| {
                    serde_json::json!({
                        "defined_ordinal": function.defined_ordinal,
                        "file_offset": function.file_offset,
                        "span": function.span,
                    })
                })
                .collect();
            let receipt = serde_json::json!({
                "format": "scriptw-native-layout-map-v1",
                "image_sha256": hex_digest(map.image_sha256),
                "wasm_sha256": hex_digest(map.wasm_sha256),
                "functions": functions,
            });
            let bytes = serde_json::to_vec_pretty(&receipt).map_err(|error| error.to_string())?;
            publish(&map_path, &bytes)?;
        }
        image
    } else {
        match (size_optimizer.as_deref(), native_only) {
            (Some(wasm_opt), _) => EmbeddedRuntime::precompile_with_size_optimizer(
                &engine, &artifact, wasm_opt, format,
            ),
            (None, true) => EmbeddedRuntime::precompile_native_only(&engine, &artifact),
            (None, false) => EmbeddedRuntime::precompile(&engine, &artifact),
        }
        .map_err(|error| error.to_string())?
    };
    publish(&output, image.as_bytes())?;
    println!(
        "precompiled image: {} ({} bytes, {} policy, {} compilation job(s))",
        output.display(),
        image.as_bytes().len(),
        policy.label(),
        jobs.get()
    );
    Ok(())
}

/// Write a synced read-only sibling, then rename it over `path`: a reader sees
/// either the previous image or the complete new one, never a partial file.
///
/// The image's mode is the creation mode the umask allows, without write
/// bits (0444 under the usual umask 022, 0400 under 077). The mode does not
/// protect the image from replacement: rename needs only write access to the
/// directory, so the directory is the trust boundary.
fn publish(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path
        .file_name()
        .ok_or_else(|| "precompile output needs a file name".to_owned())?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let (temporary, mut file) = create_transaction(parent, name)?;
    let result: Result<(), String> = (|| {
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|error| format!("cannot write {}: {error}", temporary.display()))?;
        // Creation already masked 0444 with the umask; this clears the
        // write bits where creation could not (and on other platforms),
        // never adding a read bit the umask removed.
        let mut permissions = file
            .metadata()
            .map_err(|error| format!("cannot inspect {}: {error}", temporary.display()))?
            .permissions();
        permissions.set_readonly(true);
        file.set_permissions(permissions)
            .map_err(|error| format!("cannot make {} read-only: {error}", temporary.display()))?;
        drop(file);
        fs::rename(&temporary, path).map_err(|error| {
            format!(
                "cannot publish precompiled image {}: {error}",
                path.display()
            )
        })
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result?;
    #[cfg(unix)]
    fs::File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| {
            format!("precompiled image was published but directory sync failed: {error}")
        })?;
    Ok(())
}

/// Creates a new transaction file next to the image. Its name carries the
/// process id and a random suffix, so a file a killed run left behind (whose
/// process id a later run may have again) never blocks publication.
fn create_transaction(
    parent: &Path,
    name: &std::ffi::OsStr,
) -> Result<(std::path::PathBuf, fs::File), String> {
    use std::hash::{BuildHasher, Hasher};
    let mut attempts = 0;
    loop {
        let random = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        let mut temporary_name = std::ffi::OsString::from(".");
        temporary_name.push(name);
        temporary_name.push(format!(
            ".scriptw-precompile-{}-{random:016x}.tmp",
            std::process::id()
        ));
        let temporary = parent.join(temporary_name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o444);
        match options.open(&temporary) {
            Ok(file) => return Ok((temporary, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && attempts < 8 => {
                attempts += 1;
            }
            Err(error) => {
                return Err(format!(
                    "cannot create precompiled image transaction {}: {error}",
                    temporary.display()
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn arguments_choose_policy_goal_and_output_once() {
        assert_eq!(
            parse(&strings(&["app.js", "-o", "app.swep"])).unwrap(),
            PrecompileArgs {
                policy: PrecompilePolicy::Speed,
                source: "app.js".into(),
                module: false,
                standalone: false,
                static_builtins: false,
                native_only: false,
                size_optimizer: None,
                native_layout: None,
                native_layout_map: None,
                native_outline: None,
                native_startup: None,
                native_startup_map: None,
                output: "app.swep".into(),
                #[cfg(feature = "profile-experiments")]
                profile: None,
            }
        );
        #[cfg(feature = "profile-experiments")]
        assert_eq!(
            parse(&strings(&["app.js", "--profile", "p.swprof", "-o", "a"]))
                .map(|args| args.profile),
            Ok(Some("p.swprof".into()))
        );
        #[cfg(not(feature = "profile-experiments"))]
        assert!(parse(&strings(&["app.js", "--profile", "p.swprof", "-o", "a"])).is_err());
        let parsed = parse(&strings(&[
            "--policy", "fast", "--module", "app.js", "--output", "a",
        ]));
        assert_eq!(
            parsed.as_ref().map(|args| args.policy),
            Ok(PrecompilePolicy::Fast)
        );
        assert_eq!(parsed.map(|args| args.module), Ok(true));
        assert!(parse(&strings(&["app.mjs", "-o", "a"])).unwrap().module);
        assert_eq!(
            parse(&strings(&["--policy", "size", "app.js", "-o", "a"])).map(|args| args.policy),
            Ok(PrecompilePolicy::Size)
        );
        assert!(
            parse(&strings(&["--standalone", "app.js", "-o", "a"]))
                .unwrap()
                .standalone
        );
        for invalid in [
            &["--standalone", "--standalone", "app.js", "-o", "a"][..],
            &["app.js"][..],
            &["-o", "a"],
            &["app.js", "-o"],
            &["app.js", "-o", ""],
            &["app.js", "-o", "a", "-o", "b"],
            &["app.js", "other.js", "-o", "a"],
            &["--policy", "small", "app.js", "-o", "a"],
            &["--policy", "fast", "--policy", "fast", "app.js", "-o", "a"],
            &["--module", "--module", "app.js", "-o", "a"],
            &["--native-only", "--native-only", "app.js", "-o", "a"],
            &["--size-optimizer", "--native-only", "app.js", "-o", "a"],
            &["--native-layout", "--native-only", "app.js", "-o", "a"],
            &[
                "--native-layout-map",
                "a.json",
                "--native-layout-map",
                "b.json",
                "app.js",
                "-o",
                "a",
            ],
            &["--jobs", "2", "app.js", "-o", "a"],
            &["app.js", "-o", "a", "--profile"],
            &["app.js", "-o", "a", "--profile", ""],
            &["app.js", "-o", "a", "--profile", "p", "--profile", "q"],
        ] {
            assert!(parse(&strings(invalid)).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn publication_replaces_the_image_read_only_and_leaves_no_transaction() {
        let directory =
            std::env::temp_dir().join(format!("scriptw-precompile-publish-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir(&directory).unwrap();
        let image = directory.join("app.swep");
        publish(&image, b"first").unwrap();
        publish(&image, b"second").unwrap();
        assert_eq!(fs::read(&image).unwrap(), b"second");
        let permissions = fs::metadata(&image).unwrap().permissions();
        assert!(permissions.readonly());
        #[cfg(target_os = "linux")]
        {
            let umask = fs::read_to_string("/proc/self/status")
                .unwrap()
                .lines()
                .find_map(|line| line.strip_prefix("Umask:"))
                .map(|mask| u32::from_str_radix(mask.trim(), 8).unwrap())
                .unwrap();
            assert_eq!(
                std::os::unix::fs::PermissionsExt::mode(&permissions) & 0o777,
                0o444 & !umask
            );
        }
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        fs::remove_dir_all(&directory).unwrap();
    }
}
