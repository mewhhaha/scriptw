// Scriptw compiler CLI entrypoint (written in Goose, compiled via goosew + wtime-aot).
import std;
import os;
import model;
import ast;
import parser;
import prepare;
import modules;
import resolve;
import ir;
import lower;
import opt;
import codegen;

const MODE_BUILD: i64 = 0;
const MODE_CHECK: i64 = 1;
const MODE_DUMP_IR: i64 = 2;

fn print_usage() {
    write_stdout("scriptw-compiler "); write_stdout(SCRIPTW_VERSION);
    write_stdout(" (Goose / goosew + wtime-aot)\nUsage:\n  scriptw-compiler build wasi|wasm|embedded [--module] [--preload ./host.mjs] [--additional-module ABSOLUTE_PATH] [--split-dir DIR] [-o PATH] <file.js|->\n  scriptw-compiler check [--module] [--preload ./host.mjs] <file.js|->\n  scriptw-compiler dump-ir [--module] [--preload ./host.mjs] <file.js|->\n  scriptw-compiler version\n");
}

fn compile_frontend(m: Model&, ir_mod: IrModule&, preloads: const i64[:], additional: const i64[:], chunk_dir: const u8[:], mode: i64, is_module: bool, module_entry: bool, test_host: bool, prelude_bytes: i64, input_path: const u8[:], source_name: const u8[:], binary_source: const u8[:]) -> i32 {
    var opts = CompileOptions { is_module: is_module, compact: false };
    var a = Ast {};
    if additional.len > 0 {
        let argv = args();
        for index in additional { a.additional_modules.push(model_intern(m, argv[index])); }
    }
    if binary_source.len > 0 { a.binary_source = model_intern(m, binary_source); }
    if module_entry { a.entry_unit = 1; }
    if prelude_bytes > 0 {
        if !test_host || is_module || module_entry || prelude_bytes > m.src.len {
            write_stderr("scriptw: invalid host script prelude\n");
            return 2;
        }
        // Keep script boundaries through parsing and declaration
        // instantiation. The entry's directive prologue belongs to
        // the entry alone. Both scripts share a realm and the AST.
        var entry: u8[>..] = [];
        entry.append(m.src[prelude_bytes..]);
        m.src.resize(prelude_bytes, 0);
        parse_program(m, a, opts, 0);
        let body = ast_add_stmt(a, StmtNode { kind: STMT_BLOCK, a: a.root_start, b: a.root_len, pos: 0 });
        var flags = FN_SCRIPT_SOURCE | FN_GLOBAL_SOURCE | FN_EVAL;
        if a.is_strict { flags |= FN_STRICT; }
        a.prelude = ast_add_func(a, FuncNode { body_stmt: body, flags: flags, pos: 0 });
        m.src.append(entry[..]);
    }
    if !m.has_error { parse_program(m, a, opts, prelude_bytes); }
    // Add real side-effect imports without rewriting bytes, offsets, or
    // entry exports. The normal linker owns module identity and ordering.
    if preloads.len > 0 && !m.has_error {
        if !is_module || input_path == "-" {
            write_stderr("scriptw: --preload requires a module file as entry\n");
            return 2;
        }
        let argv = args();
        let first = a.ids.len;
        for index in preloads {
            let path = model_intern(m, argv[index]);
            let sid = ast_add_stmt(a, StmtNode { kind: STMT_IMPORT, a: path });
            a.ids.push(sid);
        }
        for i in a.root_len {
            let sid = a.ids[a.root_start+i];
            a.ids.push(sid);
        }
        a.root_start = first;
        a.root_len += preloads.len;
    }
    if test_host && !m.has_error { parse_agent_entries(m, a); }
    if !m.has_error {
        let async_entry = prepare_program(m, a);
        a.entry_await = async_entry;
    }
    if m.has_error {
        var diag_out: u8[>..] = [];
        model_format_diags(m, diag_out);
        write_stderr(diag_out[..]);
        return 1;
    }

    var r = Res {};
    discover_modules(m, a, source_name);
    if !m.has_error && mode != MODE_CHECK { ee_empty_constructors(m, a); }
    if !m.has_error { resolve_program(a, r); }
    if !m.has_error { link_modules(m, a, r); }
    if m.has_error {
        var diag_out: u8[>..] = [];
        model_format_diags(m, diag_out);
        write_stderr(diag_out[..]);
        return if m.diags[0].kind == DIAG_RESOLUTION { 3 } else { 1 };
    }
    if mode == MODE_CHECK {
        return 0;
    }

    lower_program(m, a, r, ir_mod, chunk_dir.len > 0);
    if m.has_error {
        var diag_out: u8[>..] = [];
        model_format_diags(m, diag_out);
        write_stderr(diag_out[..]);
        return 1;
    }
    return 0;
}

fn compile_driver(explain: bool, preloads: const i64[:], additional: const i64[:], chunk_dir: const u8[:], mode: i64, embedded: bool, registry: const u8[:], is_module: bool, module_entry: bool, test_host: bool, can_block: bool, prelude_bytes: i64, input_path: const u8[:], source_name: const u8[:], binary_source: const u8[:], output_path: const u8[:], report: const u8[:]) -> i32 {
    var m = Model {};
    model_init(m);
    if registry.len > 0 && ((mode == MODE_BUILD && !embedded) || !host_declarations(m, registry)) {
        write_stderr("scriptw: invalid host registry or non-embedded target\n");
        return 2;
    }

    if input_path == "-" {
        read_stdin(m.src);
    } else {
        if !read_file(input_path, m.src) {
            var err: u8[>..] = [];
            err.append("scriptw: cannot read input file '");
            err.append(input_path);
            err.append("'\n");
            write_stderr(err[..]);
            return 1;
        }
    }

    var ir_mod = IrModule { explain: explain };
    let fe_rc = compile_frontend(m, ir_mod, preloads, additional, chunk_dir, mode, is_module, module_entry, test_host, prelude_bytes, input_path, source_name, binary_source);
    if fe_rc != 0 || mode == MODE_CHECK {
        return fe_rc;
    }
    optimize_ir(m, ir_mod, embedded, test_host);

    if mode == MODE_DUMP_IR {
        var dump: u8[>..] = [];
        ir_dump(m, ir_mod, dump);
        write_stdout(dump[..]);
        return 0;
    }

    var wasm: u8[>..] = [];
    codegen_module(m, ir_mod, wasm, test_host, can_block, embedded, chunk_dir);
    if m.has_error {
        var diag_out: u8[>..] = [];
        model_format_diags(m, diag_out);
        write_stderr(diag_out[..]);
        return 1;
    }

    if output_path.len == 0 || output_path == "-" {
        write_stdout(wasm[..]);
        return 0;
    }
    if !write_file(output_path, wasm[..]) {
        var err: u8[>..] = [];
        err.append("scriptw: cannot write output file '");
        err.append(output_path);
        err.append("'\n");
        write_stderr(err[..]);
        return 1;
    }
    if report.len != 0 {
        var info: u8[>..] = [];
        info.append("built ");
        info.append(report);
        format(info, " (", wasm.len, " bytes)\n");
        write_stderr(info[..]);
    }
    return 0;
}

fn cli_main() -> i32 {
    let argv = args();
    var preloads: i64[>..] = [];
    var additional: i64[>..] = [];
    var chunk_idx: i64 = -1;
    if argv.len <= 1 {
        // Default: compile JS from stdin to Wasm on stdout.
        return compile_driver(false, preloads[..], additional[..], "", MODE_BUILD, false, "", false, false, false, true, 0, "-", "-", "", "-", "");
    }

    let cmd = argv[1];
    if cmd == "version" || cmd == "--version" || cmd == "-V" {
        write_stdout("scriptw "); write_stdout(SCRIPTW_VERSION);
        write_stdout(" (Goose / goosew + wtime-aot)\n");
        return 0;
    }
    if cmd == "help" || cmd == "--help" || cmd == "-h" {
        print_usage();
        return 0;
    }

    var embedded = false;
    var mode: i64 = MODE_BUILD;
    var i: i64 = 2;
    if cmd == "check" {
        mode = MODE_CHECK;
    } else if cmd == "dump-ir" {
        mode = MODE_DUMP_IR;
    } else if cmd == "build" {
        mode = MODE_BUILD;
        if i < argv.len && argv[i] == "embedded" {
            embedded = true;
            i += 1;
        } else if i < argv.len && (argv[i] == "wasi" || argv[i] == "wasm") {
            i += 1;
        }
    } else if cmd == "-" {
        return compile_driver(false, preloads[..], additional[..], "", MODE_BUILD, false, "", false, false, false, true, 0, "-", "-", "", "-", "");
    } else {
        var err: u8[>..] = [];
        err.append("scriptw-compiler: unknown command '");
        err.append(cmd);
        err.append("'\n");
        write_stderr(err[..]);
        return 2;
    }

    var is_module = false;
    var module_entry = false;
    var prelude_bytes: i64 = 0;
    var explain = false;
    var test_host = false;
    var can_block = true;
    var in_idx: i64 = -1;
    var host_idx: i64 = -1;
    var binary_idx: i64 = -1;
    var name_idx: i64 = -1;
    var out_idx: i64 = -1;
    var report_idx: i64 = -1;

    while i < argv.len {
        let a = argv[i];
        if a == "--host-registry" && i + 1 < argv.len && host_idx < 0 {
            host_idx = i + 1;
            i += 2;
        } else if a == "--source-name" && i + 1 < argv.len {
            name_idx = i + 1;
            i += 2;
        } else if a == "--empty-binary-source" && i + 1 < argv.len {
            binary_idx = i + 1;
            i += 2;
        } else if a == "--explain" {
            explain = true;
            i += 1;
        } else if a == "--test262-host" {
            test_host = true;
            i += 1;
        } else if a == "--no-block" {
            can_block = false;
            i += 1;
        } else if a == "--prelude-bytes" && i + 1 < argv.len {
            let size = argv[i+1];
            if size.len == 0 || size.len > 9 { return 2; }
            for c in size {
                if c < '0' || c > '9' { return 2; }
                prelude_bytes = prelude_bytes * 10 + (c as i64 - 48);
            }
            i += 2;
        } else if a == "--module-entry" {
            module_entry = true;
            i += 1;
        } else if a == "--additional-module" && i + 1 < argv.len {
            additional.push(i+1);
            i += 2;
        } else if a == "--split-dir" && i + 1 < argv.len && mode == MODE_BUILD {
            chunk_idx = i+1;
            i += 2;
        } else if a == "--preload" && i + 1 < argv.len {
            preloads.push(i+1);
            i += 2;
        } else if a == "--module" {
            is_module = true;
            i += 1;
        } else if a == "--report-build" && i + 1 < argv.len {
            report_idx = i + 1;
            i += 2;
        } else if a == "-o" || a == "--output" {
            if i + 1 >= argv.len {
                write_stderr("scriptw-compiler: -o requires an output path\n");
                return 2;
            }
            out_idx = i + 1;
            i += 2;
        } else if a == "--standalone" || a == "--compact" {
            i += 1;
        } else if a.len > 1 && a[0] == '-' {
            var err: u8[>..] = [];
            err.append("scriptw-compiler: unknown option '");
            err.append(a);
            err.append("'\n");
            write_stderr(err[..]);
            return 2;
        } else {
            in_idx = i;
            i += 1;
        }
    }

    let input_path = if in_idx >= 0 { argv[in_idx] } else { "-" };
    let output_path = if out_idx >= 0 { argv[out_idx] } else { "" };
    if module_entry && (name_idx < 0 || is_module) {
        write_stderr("scriptw: --module-entry requires a script prelude and --source-name\n");
        return 2;
    }
    if embedded && test_host {
        write_stderr("scriptw: the test host is unavailable for embedded modules\n");
        return 2;
    }
    return compile_driver(explain, preloads[..], additional[..], if chunk_idx >= 0 { argv[chunk_idx] } else { "" }, mode, embedded, if host_idx >= 0 { argv[host_idx] } else { "" }, is_module, module_entry, test_host, can_block, prelude_bytes, input_path, if name_idx >= 0 { argv[name_idx] } else { input_path }, if binary_idx >= 0 { argv[binary_idx] } else { "" }, output_path, if report_idx >= 0 { argv[report_idx] } else { "" });
}

fn main() {
    exit(cli_main());
}
