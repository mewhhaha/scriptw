"""Direct allocation sites, property fallback keys and UTF-8 reuse on temporary modules."""

import re

from profile_worker_functions import read_counters
from test_react import run


# This probe targets the Scriptw NaN-box layout and WABT flat disassembly.
# Use the fixture's discarded stderr return channel to summarize strings
# synchronously, before the next allocation can recycle an address.
def modify(path, symbols):
    mod = path.stem
    wat = run("wasm2wat", path).decode()
    alloc = symbols["alloc"]
    counters = set()
    if mod != "app":
        alloc = int(
            re.search(
                r'\(import "entry" "f' + str(alloc) + r'" \(func \(;(\d+);\)', wat
            )[1]
        )
    else:
        err = int(re.search(r'\(import "scriptw" "stderr" \(func \(;(\d+);\)', wat)[1])

        def inject(symbol, code):
            nonlocal wat
            i = symbols[symbol]
            match = re.search(
                r"^  \(func \(;" + str(i) + r";\)[^\n]*(?:\n    \(local [^\n]*)?",
                wat,
                re.MULTILINE,
            )
            at = match.end()
            wat = wat[:at] + "\n    " + code + wat[at:]

        for k in (
            "get_receiver",
            "cached_get",
            "prop_find_own",
            "prop_scan",
            "prop_get",
            "utf8_encode",
            "utf8_decode",
            "alloc",
            "gc_collect",
            "gc_mark",
            "str_concat",
            "str_offset",
            "utf16_at",
            "rx_run",
            "seq",
            "call",
        ):
            if k in symbols and symbols[k] >= 0:
                counters.add(k)
                inject(
                    k, f"global.get $hit_{k} i64.const 1 i64.add global.set $hit_{k}"
                )
        inject(
            "utf8_encode",
            f"local.get 0 i64.extend_i32_u i64.const 4294967296 i64.or call {err} drop",
        )
        inject(
            "get_receiver",
            f"local.get 1 i64.const 48 i64.shr_u i64.const 65529 i64.eq if local.get 1 i64.const 4294967295 i64.and i64.const 8589934592 i64.or call {err} drop end",
        )
        a = wat.index(f"  (func (;{symbols['cached_get']};)")
        end = wat.index("\n  (", a)
        target = f"call {symbols['prop_get']}"
        if wat[a:end].count(target) != 1:
            raise ValueError("Unexpected cached lookup")
        # Tag 3 is a primitive receiver. For objects, arrays and functions,
        # record 4 + the header kind before the generic getter can run.
        receiver = (
            "local.get 0 i64.const 48 i64.shr_u i32.wrap_i64 i32.const 65530 i32.sub "
            "i32.const 2 i32.le_u if (result i64) "
            "local.get 0 i32.wrap_i64 i64.load32_u i64.const 4 i64.add "
            "else i64.const 3 end i64.const 32 i64.shl "
        )
        wat = (
            wat[:a]
            + wat[a:end].replace(
                target,
                receiver + f"local.get 1 i64.const 4294967295 i64.and i64.or call {err} drop "
                + target,
            )
            + wat[end:]
        )
        a = wat.index(f"  (func (;{symbols['builtin.typed_search']};)")
        end = wat.index("\n  (", a)
        part = wat[a:end]
        for op, k in [
            ("local.set 12", "searches"),
            (f"call {symbols['seq']}", "comparisons"),
        ]:
            if op not in part:
                raise ValueError("Unexpected typed search")
            counters.add(k)
            part = part.replace(
                op,
                op + f" global.get $hit_{k} i64.const 1 i64.add global.set $hit_{k}",
                1,
            )
        # Local 12 holds the kind (TAK_U8=2), 0 the builtin
        # (BI_TARR_INDEX_OF=413), and 15 the boxed search value.
        counters.add("byteIndex")
        part = part.replace(
            "local.set 15",
            "local.set 15 local.get 12 i32.const 2 i32.eq local.get 0 i32.const 413 i32.eq i32.and local.get 15 f64.const 10 i64.reinterpret_f64 i64.eq i32.and if global.get $hit_byteIndex i64.const 1 i64.add global.set $hit_byteIndex end",
            1,
        )
        wat = wat[:a] + part + wat[end:]
    # Preserve the size operand while counting each immediate allocator caller.
    lines = []
    for line in wat.splitlines():
        if m := re.match(r"  \(func \(;(\d+);\)", line):
            func = int(m[1])
        if line.strip().rstrip(")") in (f"call {alloc}", f"return_call {alloc}"):
            key = f"{mod}_{func}"
            count, size = f"c{key}", f"b{key}"
            counters.update((count, size))
            lines.append(
                f"    global.set $length global.get $hit_{count} i64.const 1 i64.add global.set $hit_{count} global.get $hit_{size} global.get $length i64.extend_i32_u i64.add global.set $hit_{size} global.get $length"
            )
        lines.append(line)
    decl = "(global $length (mut i32) (i32.const 0))\n" + "".join(
        f'(global $hit_{k} (export "hit_{k}") (mut i64) (i64.const 0))\n'
        for k in sorted(counters)
    )
    wat = "\n".join(lines)
    out = path.with_suffix(".wat")
    out.write_text(wat[: wat.rindex(")")] + decl + ")\n")
    run("wat2wasm", out, "-o", path)


def measure_counts(dest, paths, exe, expected, symbols):
    chunks = {int(m) for m in paths if m != "app"}
    for path in paths.values():
        modify(path, symbols)
    host = dest / "host.mjs"
    host.write_text(
        """
let stats, values;
function record(x) {
  if (!stats) return 0n;
  const tag=Number(x>>32n), p=Number(x&0xffffffffn);
  const bytes=new Uint8Array(e.memory.buffer);
  const n=new DataView(bytes.buffer).getUint32(p,true);
  if(tag===1) {
    stats.bytes+=n;
    if(n<=64) stats.small++;
    let s="";
    for(let i=0;i<n;i++) s+=String.fromCharCode(bytes[p+8+i]);
    if(values.has(s)){stats.repeats++;stats.repeatedBytes+=n;}
    values.add(s);
  } else {
    const k=n<=64 ? new TextDecoder().decode(bytes.subarray(p+8,p+8+n)) : "(long)";
    const keys=tag===2 ? stats.reads:stats.fallback;
    keys[k]=(keys[k]||0)+1;
    if(tag>=3) {
      const byKey=stats.receivers[tag-4]??=Object.create(null);
      byKey[k]=(byKey[k]||0)+1;
    }
  }
  return 0n;
}
"""
        + host.read_text()
        .replace("stderr: x => x >> 32n", "stderr: record")
        .replace(
            "const status = e.scriptw_call(6);",
            """stats={receivers:Object.create(null),reads:Object.create(null),fallback:Object.create(null),bytes:0,small:0,repeats:0,repeatedBytes:0};values=new Set();
    const status = e.scriptw_call(6);""",
        )
    )
    rows = read_counters(dest, exe, chunks, expected, snapshot_fields="stats")
    for row in rows:
        calls = sum(
            v for k, v in row.items() if re.fullmatch(r"c(app|[0-9]+)_[0-9]+", k)
        )
        if calls != row.get("alloc", 0):
            raise ValueError(
                f"Unattributed allocation calls: {calls} != {row.get('alloc')}"
            )
    return rows
