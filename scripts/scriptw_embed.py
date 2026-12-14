"""Reusable, isolated Scriptw instances for trusted wtime-aot shared libraries."""

from __future__ import annotations

import ctypes as c
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from dataclasses import dataclass, field
from pathlib import Path
from threading import Lock, local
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


class Program:
    """Load one 'scriptw precompile --embedded' artifact and share its code."""

    def __init__(self, path: str | Path):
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
        if imports != [(b"scriptw", key) for key in (b"stdout", b"stderr", b"clock")]:
            raise ValueError("expected a Scriptw embedded library")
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

        @_Host
        def dispatch(ctx, active, index, token, arg, out):
            try:
                if index == 2:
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
        self._close = finalize(self, program._drop, self._handle)
        try:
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
            if len(data) > size:
                pages = (len(data) - size + _PAGE - 1) // _PAGE
                if program._grow(self._handle, pages) < 0:
                    raise TrapError("snapshot exceeds memory limit")
                base, size = _memory(program._mem, self._handle)
            if len(data) > size:
                raise TrapError("insufficient memory for snapshot")
            c.memmove(base, data, len(data))
            # A previous request may have grown memory beyond this image.
            # Wasm cannot shrink it. Make all remaining bytes pristine.
            c.memset(base + len(data), 0, size - len(data))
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

    @property
    def memory_bytes(self) -> int:
        with self._idle():
            return _memory(self._program._mem, self._handle)[1]

    def snapshot(self) -> Snapshot:
        with self._idle():
            length = self._invoke(b"scriptw_save")
            if not length:
                raise RuntimeError("cannot snapshot outstanding waits")
            return Snapshot(self._program, _read(self._program._mem, self._handle, length << 32))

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
