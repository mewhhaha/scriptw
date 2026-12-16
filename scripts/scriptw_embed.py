"""Reusable, isolated Scriptw instances for trusted wtime-aot shared libraries."""

from __future__ import annotations

import asyncio
import ctypes as c
import inspect
import math
import mmap
import os
import platform
import struct
import sys
import time
from concurrent.futures import ThreadPoolExecutor, wait
from contextlib import contextmanager
from dataclasses import dataclass, field
from pathlib import Path
from threading import Event, Lock, TIMEOUT_MAX, local
from typing import Callable, Iterable
from weakref import finalize

_P = c.c_void_p
_Size = c.c_size_t
_Word = c.c_uint64
_Trap = c.c_uint8
_Host = c.CFUNCTYPE(c.c_int32, _P, _P, c.c_uint32, _Word, _Word, c.POINTER(_Word))
_PAGE = 65536


class GuestError(Exception):
    """The guest threw or returned a rejected promise. The instance is reusable."""


class PendingError(GuestError):
    """The guest returned a promise that could not settle at this checkpoint."""


class TrapError(RuntimeError):
    """The instance could not be initialized or had to be discarded."""


def _memory(reader, handle):
    base, size = _P(), _Size()
    reader(handle, c.byref(base), c.byref(size))
    if not base.value:
        raise TrapError("unavailable linear memory")
    return base.value, size.value


def _read(reader, handle, packed):
    ptr, length = packed & 0xFFFFFFFF, packed >> 32
    base, size = _memory(reader, handle)
    if ptr + length > size:
        raise TrapError("invalid guest byte range")
    return c.string_at(base + ptr, length)


@dataclass(frozen=True, eq=False)
class Snapshot:
    """Trusted in-process state bound to the exact Program that created it."""

    _owner: Program = field(repr=False)
    _data: bytes = field(repr=False)

    @property
    def size(self) -> int:
        return len(self._data)


class HostError(Exception):
    """An expected operation failure that may cross into the guest."""


class Linker:
    """Bind explicitly declared module exports for a compiled library."""

    def __init__(self):
        self._bindings = {}

    def define(self, module: str, name: str, value):
        key = (module, name)
        if key in self._bindings:
            raise ValueError(f"duplicate binding {key}")
        self._bindings[key] = value
        return self

    def link(self, path: str | Path) -> Program:
        return Program(path, linker=self)


@dataclass(eq=False)
class _Waiter:
    deadline: float
    event: Event = field(default_factory=Event)


class SharedBuffer:
    """Fixed-size storage shared by native instances on Linux x86-64."""

    def __init__(self, size: int):
        if sys.platform != "linux" or platform.machine() != "x86_64":
            raise NotImplementedError("native shared buffers require Linux x86-64")
        if not 0 < size <= 268435456:
            raise ValueError("invalid shared buffer length")
        self._size = size
        self._pages = (size + _PAGE - 1) & -_PAGE
        self._fd = os.memfd_create("scriptw-shared", os.MFD_CLOEXEC)
        self._close = finalize(self, os.close, self._fd)
        os.ftruncate(self._fd, self._pages)
        self._lock = Lock()
        self._queues = {}

    @property
    def size(self) -> int:
        return self._size

    def _attach(self, base, size, offset):
        # The x64 cdylib owns a dedicated, stable mmap for linear memory.
        # Only replace whole pages explicitly reserved by this module,
        # before running guest code. The handle owns the mapping lifetime.
        if (base % mmap.PAGESIZE or offset < _PAGE or offset % _PAGE or
                offset + self._pages > size or _PAGE % mmap.PAGESIZE):
            raise TrapError("invalid shared region")
        libc = c.CDLL(None, use_errno=True)
        mapping = libc.mmap
        mapping.argtypes = [_P, _Size, c.c_int, c.c_int, c.c_int, c.c_long]
        mapping.restype = _P
        map_fixed = 0x10  # Linux MAP_FIXED
        if mapping(base + offset, self._pages, mmap.PROT_READ | mmap.PROT_WRITE,
                   mmap.MAP_SHARED | map_fixed, self._fd, 0) != base + offset:
            raise OSError(c.get_errno(), "cannot attach shared buffer")

    def _remove(self, key, waiter):
        queue = self._queues.get(key)
        if queue and waiter in queue:
            queue.remove(waiter)
            if not queue:
                del self._queues[key]

    def _request(self, offset, base, record, op, pending):
        if op == 6:
            _, key, waiter = pending[record]
            with self._lock:
                if not waiter.event.is_set() and time.monotonic() < waiter.deadline:
                    return 3
                self._remove(key, waiter)
                del pending[record]
                return 0 if waiter.event.is_set() else 2
        addr, width, expected, timeout = struct.unpack("<IIQd", c.string_at(base + record, 24))
        key = addr - offset
        if not 0 <= key < self.size:
            raise TrapError("invalid shared address")
        with self._lock:
            if op == 4:
                queue = self._queues.get(key, [])
                # Expired waits may still be queued until the next Promise
                # checkpoint. They must not count towards the wake limit.
                now = time.monotonic()
                n = consumed = 0
                for waiter in queue:
                    if n == width:
                        break
                    consumed += 1
                    if now < waiter.deadline:
                        waiter.event.set()
                        n += 1
                del queue[:consumed]
                if not queue:
                    self._queues.pop(key, None)
                return n
            if op not in (3, 5) or width not in (4, 8) or key % width or key + width > self.size:
                raise TrapError("invalid shared wait")
            word = (c.c_uint32 if width == 4 else _Word).from_address(base + addr).value
            if word != expected & ((1 << (width * 8)) - 1):
                return 1
            if timeout <= 0:
                return 2
            delay = timeout / 1000 if math.isfinite(timeout) else math.inf
            waiter = _Waiter(time.monotonic() + delay)
            self._queues.setdefault(key, []).append(waiter)
            if op == 5:
                pending[record] = self, key, waiter
                return 3
        try:
            while not waiter.event.wait(min(delay, TIMEOUT_MAX)):
                delay = waiter.deadline - time.monotonic()
                if delay <= 0:
                    break
        finally:
            with self._lock:
                self._remove(key, waiter)
        return 0 if waiter.event.is_set() else 2


class _Requests:
    """Owned host arguments survive memory growth and Promise checkpoints."""

    def __init__(self):
        self.output = None
        self.futures = {}
        self.pool = None
        self.waits = {}

    def clear_waits(self):
        for buf, key, waiter in self.waits.values():
            with buf._lock:
                buf._remove(key, waiter)
        self.waits.clear()

    def close(self):
        self.clear_waits()
        if self.pool:
            self.pool.shutdown(wait=False, cancel_futures=True)

    @staticmethod
    def _run_async(fn, args):
        value = fn(*args)
        if inspect.isawaitable(value):
            return asyncio.run(value)
        return value

    def invoke(self, binding, base, size, packed):
        fn, sig, offset = binding
        op, ptr = packed >> 32, packed & 0xFFFFFFFF
        if op == 1:
            if self.output is None or ptr + len(self.output) > size:
                raise TrapError("invalid response buffer")
            c.memmove(base + ptr, self.output, len(self.output))
            self.output = None
            return
        if ptr + 32 > size:
            raise TrapError("invalid request")
        if isinstance(fn, SharedBuffer):
            return fn._request(offset, base, ptr, op, self.waits)
        params, result = sig.lstrip("!").split(">")
        args = []
        if op == 0:
            if ptr + 32 + 8 * len(params) > size:
                raise TrapError("invalid argument vector")
            for i, kind in enumerate(params):
                slot = base + ptr + 32 + i * 8
                if kind == "n":
                    args.append(c.c_double.from_address(slot).value)
                else:
                    start, length = struct.unpack("<II", c.string_at(slot, 8))
                    if start + length > size:
                        raise TrapError("invalid host input")
                    data = c.string_at(base + start, length)
                    args.append(data if kind == "b" else data.decode("utf-8", "surrogatepass"))
            if sig.startswith("!"):
                if self.pool is None:
                    self.pool = ThreadPoolExecutor()
                self.futures[ptr] = self.pool.submit(self._run_async, fn, args)
                return
        elif op != 2 or ptr not in self.futures:
            raise TrapError("invalid host operation")
        elif not self.futures[ptr].done():
            wait([self.futures[ptr]], timeout=0.001)
            return 1

        try:
            value = self.futures.pop(ptr).result() if op == 2 else fn(*args)
            if result == "n" and type(value) in (float, int):
                c.c_double.from_address(base + ptr + 24).value = value
                return
            if result == "v" and value is None:
                return
            if result == "b" and isinstance(value, bytes):
                self.output = value
            elif result == "s" and isinstance(value, str):
                self.output = value.encode("utf-8", "surrogatepass")
            else:
                raise TypeError("host result does not match declaration")
            # Slot +24 is reserved for numbers on numeric calls. A synchronous
            # variable-size result may instead have space in the argument vector.
            length = len(self.output)
            if op == 0 and length <= 64 and c.c_uint32.from_address(base + ptr + 24).value == 64:
                if ptr + 32 + length > size:
                    raise TrapError("invalid inline response buffer")
                c.memmove(base + ptr + 32, self.output, length)
                c.c_uint32.from_address(base + ptr + 20).value = length
                c.c_uint32.from_address(base + ptr + 28).value = 1
                self.output = None
                return
        except HostError as exc:
            c.c_uint32.from_address(base + ptr + 16).value = 1
            self.output = str(exc).encode("utf-8", "surrogatepass")
        if len(self.output) > 268435456:
            raise ValueError("host result too large")
        c.c_uint32.from_address(base + ptr + 20).value = len(self.output)


def _dispose(drop, handle, requests):
    requests.close()
    drop(handle)


class Program:
    """Load one 'scriptw precompile --embedded' artifact and share its code."""

    def __init__(self, path: str | Path, *, linker: Linker | None = None):
        self._lib = c.CDLL(str(Path(path).resolve()))

        def bind(name, result, *args):
            fn = getattr(self._lib, "wtime_aot_" + name)
            fn.argtypes = args
            fn.restype = result
            return fn

        if bind("abi_version", c.c_uint32)() != 1:
            raise ValueError("incompatible wtime-aot ABI")
        span = (c.POINTER(_P), c.POINTER(_Size))
        count = bind("import_count", c.c_uint32)()
        name = bind("import_name", c.c_int32, c.c_uint32, *span, *span)
        imports = []
        for i in range(count):
            mod, mlen, field_name, flen = _P(), _Size(), _P(), _Size()
            if name(i, c.byref(mod), c.byref(mlen), c.byref(field_name), c.byref(flen)):
                raise ValueError("unreadable wtime-aot import")
            imports.append((c.string_at(mod, mlen.value), c.string_at(field_name, flen.value)))
        if imports[:3] != [(b"scriptw", key) for key in (b"stdout", b"stderr", b"clock")]:
            raise ValueError("expected a Scriptw embedded library")
        self._bindings = []
        self._shared_end = _PAGE
        for mod, field in imports[3:]:
            name, sig = field.decode().rsplit("|", 1)
            key = mod.decode(), name
            if linker is None or key not in linker._bindings:
                raise ValueError(f"missing host binding {key}")
            target = linker._bindings[key]
            offset = 0
            if sig.startswith("#"):
                if not isinstance(target, SharedBuffer) or target.size != int(sig[1:]):
                    raise ValueError(f"wrong shared buffer for {key}")
                offset = self._shared_end
                self._shared_end += target._pages
            elif not callable(target):
                raise ValueError(f"expected function for {key}")
            self._bindings.append((target, sig, offset))
        self._new = bind("new", _P, _P, _Host, _Word, c.POINTER(_Trap))
        self._drop = bind("drop", None, _P)
        self._call = bind("call_export", c.c_int32, _P, c.c_char_p, _Size, _Word,
                          c.POINTER(_Word), c.POINTER(_Trap))
        self._mem = bind("mem_data", None, _P, *span)
        self._active_mem = bind("active_mem_data", None, _P, *span)
        self._grow = bind("mem_grow", c.c_int64, _P, _Word)

    def instantiate(self, snapshot: Snapshot | None = None, *,
                    write: Callable[[int, bytes], None] | None = None,
                    max_pages: int = 0) -> Instance:
        """Initialize a fresh instance or clone idle state with new host bindings."""
        return Instance(self, snapshot, write, max_pages)

    def map(self, snapshot: Snapshot, name: str, inputs: Iterable[str], *,
            workers: int) -> list[str]:
        """Run parallel, ordered calls with an isolated clone for each input."""
        if not isinstance(snapshot, Snapshot) or snapshot._owner is not self:
            raise ValueError("expected a snapshot from this Program")
        state = local()

        def submit(value):
            if hasattr(state, "instance"):
                state.instance.restore(snapshot)
            else:
                state.instance = self.instantiate(snapshot)
            return state.instance.call(name, value)

        # The worker owns its handle. Thread-local storage releases it
        # through Instance's finalizer on thread exit, including errors.
        with ThreadPoolExecutor(max_workers=workers) as pool:
            return list(pool.map(submit, inputs))


class Instance:
    """A single guest heap. Serialize access and discard the handle on a trap."""

    def __init__(self, program, snapshot, write, max_pages):
        if not 0 <= max_pages <= 65536:
            raise ValueError("invalid memory page limit")
        self._program = program
        self._lock = Lock()
        self._errors = []
        errors = self._errors
        self._requests = requests = _Requests()

        @_Host
        def dispatch(ctx, active, index, token, arg, out):
            try:
                if index >= 3:
                    base, size = _memory(program._active_mem, active)
                    out[0] = requests.invoke(program._bindings[index-3], base, size, arg) or 0
                elif index == 2:
                    out[0] = time.time_ns() if arg == 0 else time.monotonic_ns()
                else:
                    data = _read(program._active_mem, active, arg)
                    if write is None:
                        (sys.stdout if index == 0 else sys.stderr).buffer.write(data)
                    else:
                        write(index + 1, data)
                    out[0] = len(data)
                return 0
            except BaseException as exc:
                errors.append(exc)
                return 1

        self._dispatch = dispatch
        trap = _Trap()
        self._handle = program._new(None, dispatch, max_pages, c.byref(trap))
        if not self._handle:
            raise TrapError(f"cannot create instance (trap {trap.value})")
        self._close = finalize(self, _dispose, program._drop, self._handle, requests)
        try:
            for buf, _, offset in program._bindings:
                if offset:
                    base, size = _memory(program._mem, self._handle)
                    buf._attach(base, size, offset)
            if snapshot is None:
                self._invoke(b"_initialize")
            else:
                self.restore(snapshot)
        except BaseException:
            self._close()
            raise

    def restore(self, snapshot: Snapshot) -> None:
        """Replace guest state on an idle handle, retaining its host bindings."""
        if not isinstance(snapshot, Snapshot) or snapshot._owner is not self._program:
            raise ValueError("snapshot belongs to another Program")
        program = self._program
        with self._idle():
            data = snapshot._data
            base, size = _memory(program._mem, self._handle)
            end = program._shared_end
            length = len(data) + end - _PAGE
            if length > size:
                pages = (length - size + _PAGE - 1) // _PAGE
                if program._grow(self._handle, pages) < 0:
                    raise TrapError("snapshot exceeds memory limit")
                base, size = _memory(program._mem, self._handle)
            if length > size:
                raise TrapError("insufficient memory for snapshot")
            self._requests.clear_waits()
            # Shared pages are live host bindings and never image state.
            if end > _PAGE:
                if len(data) < _PAGE:
                    raise TrapError("short shared snapshot")
                c.memmove(base, data, _PAGE)
                c.memmove(base + end, data[_PAGE:], length - end)
            else:
                c.memmove(base, data, len(data))
            # A previous request may have grown memory beyond this image.
            # Wasm cannot shrink it. Make all remaining bytes pristine.
            c.memset(base + length, 0, size - length)
            self._invoke(b"scriptw_restore")

    def _invoke(self, name, arg=0):
        result, trap = _Word(), _Trap()
        status = self._program._call(self._handle, name, len(name), arg,
                                     c.byref(result), c.byref(trap))
        if status or self._errors:
            self._close()
            if self._errors:
                raise self._errors.pop()
            raise TrapError(f"{name.decode()} failed (status {status}, trap {trap.value})")
        return result.value

    @contextmanager
    def _idle(self):
        if not self._lock.acquire(blocking=False):
            raise RuntimeError("instance is busy")
        try:
            if not self._close.alive:
                raise RuntimeError("instance is closed")
            yield
        finally:
            self._lock.release()

    def call(self, name: str, argument: str | None = None) -> str:
        key = name.encode("utf-8", "surrogatepass")
        data = key if argument is None else key + argument.encode("utf-8", "surrogatepass")
        if len(data) > 0x3FFFFFFF:
            raise ValueError("input too large")
        with self._idle():
            offset = self._invoke(b"scriptw_reserve", len(data))
            base, size = _memory(self._program._mem, self._handle)
            if offset + len(data) > size:
                self._close()
                raise TrapError("invalid guest input range")
            c.memmove(base + offset, data, len(data))
            status = self._invoke(b"scriptw_call", len(key) | (0x80000000 if argument is None else 0))
            result = _read(self._program._mem, self._handle, self._invoke(b"scriptw_result"))
            text = result.decode("utf-8", "surrogatepass")
            if status == 2:
                raise PendingError(text)
            if status:
                raise GuestError(text)
            return text

    def collect(self) -> None:
        with self._idle():
            self._invoke(b"scriptw_collect")

    def maintain(self) -> bool:
        """Offer idle time after a call. Skip this when requests are queued.

        Returns True if the guest ran a synchronous collection.
        """
        with self._idle():
            return bool(self._invoke(b"scriptw_maintain"))

    @property
    def gc_count(self) -> int:
        """Full and partial collections in this instance's snapshot history."""
        with self._idle():
            return self._invoke(b"scriptw_gc_count")

    @property
    def memory_bytes(self) -> int:
        with self._idle():
            return _memory(self._program._mem, self._handle)[1]

    def snapshot(self) -> Snapshot:
        with self._idle():
            length = self._invoke(b"scriptw_save")
            if not length:
                raise RuntimeError("cannot snapshot outstanding waits")
            end = self._program._shared_end
            if end > _PAGE:
                base, size = _memory(self._program._mem, self._handle)
                if not end <= length <= size:
                    raise TrapError("invalid shared image range")
                data = c.string_at(base, _PAGE) + c.string_at(base + end, length - end)
            else:
                data = _read(self._program._mem, self._handle, length << 32)
            return Snapshot(self._program, data)

    def close(self):
        if not self._lock.acquire(blocking=False):
            raise RuntimeError("instance is busy")
        try:
            self._close()
        finally:
            self._lock.release()

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()
