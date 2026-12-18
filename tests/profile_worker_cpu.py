"""Sample workerd CPU in Perfetto Wasm compilation spans on Linux x86-64."""

import argparse
import ctypes
import fcntl
import json
import mmap
import os
import platform
import struct
import tempfile
import time
from bisect import bisect_left
from collections import Counter, defaultdict
from pathlib import Path

from bench_split_worker import reference_requests, response_steps, sha
from bench_worker_tiers import orders
from perfetto.protos.perfetto.trace.perfetto_trace_pb2 import Trace
from profile_flight_compiles import prepare
from profile_worker_functions import optimization_events
from test_react import FIXTURES, ROUTES, run

PERIOD_NS = 50_000
CATEGORIES = (
    "*,v8.wasm,disabled-by-default-v8.wasm,disabled-by-default-v8.compile,disabled-by-default-v8.wasm.detailed"
)


def open_clock():
    # perf_event_attr v7. Inherit from the single-threaded runner to capture
    # every new Worker thread, including ones that exit before the last request.
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        raise RuntimeError("Requires Linux x86-64 perf_event_open")
    if len(os.sched_getaffinity(0)) != 1:
        raise RuntimeError("Pin the runner to one CPU with taskset -c")
    (cpu,) = os.sched_getaffinity(0)
    attr = (ctypes.c_ubyte * 128)()
    struct.pack_into("IIQQQ", attr, 0, 1, len(attr), 1, PERIOD_NS, 2 | 4)  # SOFTWARE, TASK_CLOCK, TID + TIME
    # inherit, exclude_kernel, exclude_hv, exclude_callchain_kernel, use_clockid
    struct.pack_into("Q", attr, 40, sum(1 << bit for bit in (1, 5, 6, 21, 25)))
    struct.pack_into("i", attr, 92, time.CLOCK_BOOTTIME)
    libc = ctypes.CDLL(None, use_errno=True)
    fd = libc.syscall(298, ctypes.byref(attr), 0, cpu, -1, 8)  # PERF_FLAG_FD_CLOEXEC
    if fd < 0:
        raise OSError(ctypes.get_errno(), "perf_event_open failed")
    return os.fdopen(fd, "rb", buffering=0)


def record(workerd, dest, chunks, expected):
    trace = dest / "cpu.pftrace"
    trace.unlink(missing_ok=True)
    page = mmap.PAGESIZE
    with tempfile.TemporaryFile() as log, open_clock() as clock, mmap.mmap(clock.fileno(), page * 1025) as buf:
        rows = list(
            response_steps(
                workerd,
                dest,
                chunks,
                expected,
                False,
                ROUTES,
                config="trace.capnp",
                threads=True,
                stdout=log,
                line_buffered=True,
                perfetto=f"{trace}={CATEGORIES}",
                observe=lambda _: [time.clock_gettime_ns(time.CLOCK_BOOTTIME)],
            )
        )
        fcntl.ioctl(clock, 0x2401, 1)  # PERF_EVENT_IOC_DISABLE, PERF_IOC_FLAG_GROUP
        head, tail, offset, capacity = struct.unpack_from("QQQQ", buf, 1024)
        if tail or not 0 < head < capacity:
            raise ValueError("Empty or overrun perf ring")
        samples = defaultdict(list)
        for kind, _, size, pid, tid, ts in struct.iter_unpack("IHHIIQ", buf[offset : offset + head]):
            if kind != 9 or size != 24:
                raise ValueError("Missing or throttled CPU samples")
            if pid != os.getpid():
                samples[pid, tid].append(ts)
        log.seek(0)
        return rows, samples, Trace.FromString(trace.read_bytes()), log.read().decode()


def spans(trace):
    # Each thread emits a packet sequence with incremental boot-clock timestamps.
    times, threads, names = {}, {}, {}
    stacks = defaultdict(list)
    for packet in trace.packet:
        seq = packet.trusted_packet_sequence_id
        if packet.clock_snapshot.clocks:
            clocks = {c.clock_id: c for c in packet.clock_snapshot.clocks}
            if 64 in clocks:
                if not clocks[64].is_incremental or clocks[64].unit_multiplier_ns != 1:
                    raise ValueError("Expected incremental nanoseconds")
                times[seq] = clocks[6].timestamp
        if packet.track_descriptor.HasField("thread"):
            thread = packet.track_descriptor.thread
            threads[seq] = (thread.pid, thread.tid)
        if seq not in times:
            continue
        times[seq] += packet.timestamp
        for item in packet.interned_data.event_names:
            names[seq, item.iid] = item.name
        if not packet.HasField("track_event"):
            continue
        event = packet.track_event
        stack = stacks[seq]
        if event.type == 1:
            name = names.get((seq, event.name_iid), event.name)
            if name == "FlushInstructionCache" and len(stack) >= 2 and stack[-1][0] == "wasm.AddCompiledCode":
                stack[-2][2].append(event.debug_annotations[1].uint_value)
            stack.append((name, times[seq], []))
        elif event.type == 2:
            name, start, sizes = stack.pop()
            if name == "wasm.TopTierCompilation":
                yield threads[seq], start, times[seq], sizes


def analyze(rows, samples, trace, log, sizes):
    events = optimization_events(log, sizes)
    by_size = defaultdict(list)
    for line, mod, i, us, machine in events:
        by_size[(machine + 63) // 64 * 64].append((line, f"{mod}#{i}", us))
    batches = list(spans(trace))
    if not batches:
        raise ValueError("Missing background compilation events")
    # Cache flush lengths are machine code rounded up to 64 bytes on x64.
    # Reject incompatible traces. Leave batches and collisions unattributed.
    lengths = Counter(n for *_, lengths in batches for n in lengths)
    if lengths != Counter({n: len(entries) for n, entries in by_size.items()}):
        raise ValueError(f"Wasm code publication mismatch: {sum(lengths.values())} vs {len(events)}")
    jobs, possible = [], []
    ends = [r.pop() for r in rows]
    counts = [0] * len(ends)
    for (pid, tid), start, end, lengths in batches:
        if tid == pid:
            raise ValueError("Unexpected foreground compilation")
        stamps = samples[pid, tid]
        lo, hi = bisect_left(stamps, start), bisect_left(stamps, end)
        for stamp in stamps[lo:hi]:
            index = bisect_left(ends, stamp)
            if index < len(counts):
                counts[index] += 1
        elapsed = (end - start) // 1000
        jobs.append([hi - lo, elapsed, lengths])
        possible.append(
            [e for e in by_size[lengths[0]] if 0 <= elapsed - e[2] <= 250] if len(lengths) == 1 else []
        )
    uses = Counter(e[0] for matches in possible for e in matches)
    for job, candidates in zip(jobs, possible, strict=True):
        job.append(candidates[0][1] if len(candidates) == 1 and uses[candidates[0][0]] == 1 else None)
    if not sum(counts) or sum(counts) != sum(j[0] for j in jobs):
        raise ValueError("Missing or out-of-window compiler samples")
    sampled_ns = sum(bisect_left(v, ends[-1]) for v in samples.values()) * PERIOD_NS
    if abs(sampled_ns / sum(row[1] for row in rows) - 1) > 0.05:
        raise ValueError("Task-clock samples differ from process CPU by more than 5%")
    return {
        "rows": [[*row, n] for row, n in zip(rows, counts, strict=True)],
        "jobs": jobs,
        "sampled_ns": sampled_ns,
    }


def measure(args, work):
    dd = args.dd.resolve()
    worker = dd / "examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
    sources = [FIXTURES / "utf8.mjs", FIXTURES / "host.mjs", dd / "src/dd_url.js", dd / "src/dd_web_runtime.js"]
    expected = reference_requests(work, worker, sources, args.pairs, ROUTES)
    workerd = args.workerd.resolve()
    flags = ["--trace-wasm-compilation-times"]
    report = {
        "period_ns": PERIOD_NS,
        "cpus": sorted(os.sched_getaffinity(0)),
        "workerd": sha(workerd),
        "version": run(workerd, "--version").decode(),
        "flags": flags,
        "pairs": args.pairs,
        "trials": args.trials,
        "inputs": {p.name: sha(p) for p in [worker, *sources, FIXTURES / "workerd.mjs"]},
        "routes": ROUTES,
        "columns": ["wall_ns", "cpu_ns", "main_ns", "compiler_samples"],
        "job": ["samples", "elapsed_us", "aligned_code_bytes", "function"],
        "builds": {},
        "samples": [],
    }
    sizes, labels = {}, {}
    for key in ("previous", "intermediate", "split", "control"):
        compiler = getattr(args, key)
        if compiler:
            files, sizes[key], labels[key], _ = prepare(work, key, compiler.resolve(), sources, flags)
            report["builds"][key] = {"files": files, "functions": {}}
    for order in orders(list(sizes), args.trials):
        sample = {}
        for key in order:
            chunks = {int(m) for m in sizes[key] if m != "app"}
            result = analyze(*record(workerd, work / key, chunks, expected), sizes[key])
            for _, _, _, name in result["jobs"]:
                if name:
                    report["builds"][key]["functions"][name] = labels[key][name]
            sample[key] = result
        report["samples"].append(sample)
        args.json.write_text(json.dumps(report) + "\n")
        print(f"Checked trial {len(report['samples'])}/{args.trials}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("dd", "workerd", "previous", "json"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--compiler", dest="split", type=Path)
    parser.add_argument("--intermediate", type=Path)
    parser.add_argument("--control", type=Path)
    parser.add_argument("--pairs", type=int, default=160)
    parser.add_argument("--trials", type=int, default=8)
    args = parser.parse_args()
    if min(args.pairs, args.trials) < 1:
        parser.error("Expected positive --pairs and --trials")
    with tempfile.TemporaryDirectory() as tmp:
        measure(args, Path(tmp))
