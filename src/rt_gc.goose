// Non-moving collection at host job boundaries and compiler-selected
// statement loops. Allocation itself never runs a collector.
import std;
import wasm_enc;
import rt_layout;
import rt_core;

// Each allocation has two header words. The first is its aligned total
// byte size and three low tag bits. The second links either the mark
// worklist or a size-segregated free list. Scratch allocations that rewind
// the bump pointer are not part of the heap at a checkpoint.
fn gc_add(b: u8[>..]&, local: i64, delta: i64) {
    w_local_get(b, local); w_i32_const(b, delta); w_i32_add(b);
}

fn gc_size(b: u8[>..]&, local: i64) {
    w_local_get(b, local); w_i32_load(b, 0); w_i32_const(b, -8); w_i32_and(b);
}

fn gc_bin(b: u8[>..]&, rt: const RtPlan&, size: i64) {
    w_local_get(b, size); w_i32_const(b, GC_BIN_MAX); w_i32_le_u(b);
    w_if(b, WT_I32);
        w_local_get(b, size); w_i32_const(b, 1); w_i32_shr_u(b); w_i32_const(b, rt.gc_bins); w_i32_add(b);
    w_else(b);
        // Group by exponent and leading fraction bits. A single list
        // per power of two hides reusable buffers behind smaller holes
        // when a worker repeatedly allocates several similar sizes.
        w_i32_const(b, rt.gc_bins + GC_LARGE_BASE + (21 << (GC_BIN_BITS + 2)));
        w_local_get(b, size); w_i32_clz(b); w_i32_const(b, GC_BIN_BITS + 2); w_i32_shl(b); w_i32_sub(b);
        w_local_get(b, size); w_i32_const(b, 31 - GC_BIN_BITS);
        w_local_get(b, size); w_i32_clz(b); w_i32_sub(b); w_i32_shr_u(b);
        w_i32_const(b, (1 << GC_BIN_BITS) - 1); w_i32_and(b); w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b);
    w_end(b);
}

fn gc_release(b: u8[>..]&, rt: const RtPlan&, ptr: i64, size: i64, bin: i64, small: i64) {
    // Keep holes in the old generation out of the free lists. Clear
    // them even for large buffers so stale data cannot root young objects.
    if rt.g_gc_base >= 0 {
        w_local_get(b, ptr); w_global_get(b, rt.g_gc_base); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            gc_add(b, ptr, 4); w_i32_const(b, 0); gc_add(b, size, -4); w_memory_fill(b);
            w_local_get(b, ptr); w_local_get(b, small); w_i32_store(b, 8);
        w_else(b);
    }
    gc_link_free(b, rt, ptr, size, bin, small);
    if rt.g_gc_base >= 0 { w_end(b); }
    w_local_get(b, ptr); w_local_get(b, size); w_i32_const(b, GC_FREE); w_i32_or(b); w_i32_store(b, 0);
    if rt.gc_idx > 0 { w_gc_idx_range(b, rt, ptr, size, 3, 4); }
}

fn gc_link_free(b: u8[>..]&, rt: const RtPlan&, ptr: i64, size: i64, bin: i64, small: i64) {
    if rt.gc_idx > 0 {
        // Runs of any size form one list in address order. Allocation fills
        // the lowest ones first, so the top of the heap drains and the heap
        // shrinks. They are cleared as they are used (marker 2). No block
        // has eight bytes, so that bin's word holds the end of the list.
        w_local_get(b, size); w_i32_const(b, GC_BIN_MAX); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, ptr); w_i32_const(b, 2); w_i32_store(b, 8);
            w_local_get(b, ptr); w_i32_const(b, 0); w_i32_store(b, 4);
            w_i32_const(b, rt.gc_bins); w_i32_load(b, 4); w_local_tee(b, bin);
            w_i32_const(b, rt.gc_bins - 4); w_local_get(b, bin); w_select(b);
            w_local_get(b, ptr); w_i32_store(b, 4);
            w_i32_const(b, rt.gc_bins); w_local_get(b, ptr); w_i32_store(b, 4);
        w_else(b);
            gc_add(b, ptr, 8); w_i32_const(b, 0); gc_add(b, size, -8); w_memory_fill(b);
            w_local_get(b, size); w_i32_const(b, 1); w_i32_shr_u(b); w_i32_const(b, rt.gc_bins); w_i32_add(b); w_local_set(b, bin);
            w_local_get(b, ptr); w_local_get(b, bin); w_i32_load(b, 0); w_i32_store(b, 4);
            w_local_get(b, bin); w_local_get(b, ptr); w_i32_store(b, 0);
        w_end(b);
        return;
    }
    w_local_get(b, size); w_i32_const(b, GC_BIN_MAX); w_i32_ge_u(b);
    w_local_get(b, small); w_i32_and(b);
    w_if(b, WT_I32);
        gc_add(b, ptr, 8); w_i32_const(b, 0); gc_add(b, size, -8); w_memory_fill(b);
        w_local_get(b, ptr); w_i32_const(b, 1); w_i32_store(b, 8);
        w_i32_const(b, rt.gc_bins);
    w_else(b);
        w_local_get(b, small);
        w_if(b, WT_VOID);
            gc_add(b, ptr, 8); w_i32_const(b, 0); gc_add(b, size, -8); w_memory_fill(b);
        w_else(b);
            w_local_get(b, ptr); w_i32_const(b, 0); w_i32_store(b, 8);
        w_end(b);
        gc_bin(b, rt, size);
    w_end(b); w_local_set(b, bin);
    w_local_get(b, ptr); w_local_get(b, bin); w_i32_load(b, 0); w_i32_store(b, 4);
    w_local_get(b, bin); w_local_get(b, ptr); w_i32_store(b, 0);
}

// Split one reservation into ordinary GC blocks before either object
// can be observed. zero_mode: 0 = zero all payload, 1 = record pair (headers written
// for first, second header+fields zeroed if dirty), 2 = batch pair (both headers written immediately).
fn w_alloc_pair(b: u8[>..]&, rt: const RtPlan&, first: i64, second: i64, ptr: i64, tmp1: i64, tmp2: i64, zero_mode: i64) {
    let b1 = first + 8;
    let b2 = second + 8;
    let total = b1 + b2;
    if rt.gc_idx > 0 && total <= GC_BIN_MAX {
        w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, ptr); w_i32_sub(b);
        w_i32_const(b, total); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, ptr); w_i32_const(b, total); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
            w_local_get(b, ptr); w_i64_const(b, b1); w_i64_store(b, 0);
            w_local_get(b, ptr); w_i64_const(b, b2); w_i64_store(b, b1);
            if total <= 256 {
                // Single-check boundary skip: if neither block crosses a 256B bucket, skip both gc_idx updates!
                w_local_get(b, ptr); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 255); w_i32_and(b);
                w_i32_const(b, total); w_i32_add(b); w_i32_const(b, 256); w_i32_ge_u(b);
                w_if(b, WT_VOID);
                    w_gc_idx_const(b, rt, ptr, b1, tmp1);
                    w_local_get(b, ptr); w_i32_const(b, b1); w_i32_add(b); w_local_set(b, tmp1);
                    w_gc_idx_const(b, rt, tmp1, b2, tmp2);
                w_end(b);
            } else {
                w_gc_idx_const(b, rt, ptr, b1, tmp1);
                w_local_get(b, ptr); w_i32_const(b, b1); w_i32_add(b); w_local_set(b, tmp1);
                w_gc_idx_const(b, rt, tmp1, b2, tmp2);
            }
            w_local_get(b, ptr); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, ptr);
            if zero_mode != 3 {
                w_global_get(b, rt.g_run_dirty);
                w_if(b, WT_VOID);
                    if zero_mode == 0 {
                        w_local_get(b, ptr); w_i32_const(b, 0); w_i32_const(b, first); w_memory_fill(b);
                        w_local_get(b, ptr); w_i32_const(b, b1); w_i32_add(b); w_i32_const(b, 0); w_i32_const(b, second); w_memory_fill(b);
                    } else if zero_mode == 4 {
                        // Pure pair with spare slots: only zero the trailing spare slot of each record!
                        if first > RECORD_VALUE_OFFSET {
                            w_local_get(b, ptr); w_i64_const(b, 0); w_i64_store(b, first - 8);
                        }
                        if second > RECORD_VALUE_OFFSET {
                            w_local_get(b, ptr); w_i64_const(b, 0); w_i64_store(b, b1 + second - 8);
                        }
                    } else {
                        // Parent header (0..48) is written by cg_init_record immediately. Zero its field slots.
                        var off = RECORD_VALUE_OFFSET;
                        while off < first {
                            w_local_get(b, ptr); w_i64_const(b, 0); w_i64_store(b, off);
                            off += 8;
                        }
                        // For batch pairs, child header is also written immediately; otherwise zero child header+fields.
                        var off2 = if zero_mode == 2 { RECORD_VALUE_OFFSET } else { 0 };
                        while off2 < second {
                            w_local_get(b, ptr); w_i64_const(b, 0); w_i64_store(b, b1 + off2);
                            off2 += 8;
                        }
                    }
                w_end(b);
            }
        w_else(b);
    }
    w_i32_const(b, first+8+second); w_call(b, rt.fn_alloc); w_local_set(b, ptr);
    w_local_get(b, ptr); w_i32_const(b, 8); w_i32_sub(b); w_i32_load(b, 0);
    w_i32_const(b, b1); w_i32_sub(b); w_local_set(b, tmp2);
    w_local_get(b, ptr); w_local_get(b, tmp2); w_i64_extend_i32_u(b); w_i64_store(b, first);
    w_local_get(b, ptr); w_i32_const(b, 8); w_i32_sub(b);
    w_i32_const(b, b1); w_i32_store(b, 0);
    if rt.gc_idx > 0 {
        // Update gc_idx for the split second block [ptr + first .. ptr + first + tmp2).
        w_local_get(b, ptr); w_i32_const(b, first + 255); w_i32_add(b); w_i32_const(b, 8); w_i32_shr_u(b); w_local_tee(b, tmp1);
        w_local_get(b, ptr); w_i32_const(b, first - 1); w_i32_add(b); w_local_get(b, tmp2); w_i32_add(b);
        w_i32_const(b, 8); w_i32_shr_u(b); w_local_tee(b, tmp2);
        w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, tmp1); w_i32_const(b, GC_IDX_BUCKETS); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, tmp2); w_i32_const(b, GC_IDX_BUCKETS - 1); w_i32_gt_u(b);
                w_if(b, WT_VOID); w_i32_const(b, GC_IDX_BUCKETS - 1); w_local_set(b, tmp2); w_end(b);
                w_loop(b, WT_VOID);
                    w_local_get(b, tmp1); w_i32_const(b, 2); w_i32_shl(b);
                    w_local_get(b, ptr); w_i32_const(b, first); w_i32_add(b); w_i32_store(b, rt.gc_idx);
                    w_local_get(b, tmp1); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, tmp1);
                    w_local_get(b, tmp2); w_i32_le_u(b); w_br_if(b, 0);
                w_end(b);
            w_end(b);
        w_end(b);
    }
    if rt.gc_idx > 0 && total <= GC_BIN_MAX { w_end(b); }
}

fn gc_if_small(b: u8[>..]&) {
    w_local_get(b, 0); w_i32_const(b, GC_BIN_MAX); w_i32_le_u(b);
    w_if(b, WT_VOID);
}

// Free runs to look at before a large block goes to the end of the heap.
const GC_LARGE_PROBES: i64 = 32;

// Cut a large block from the end of the first free run that holds it. The
// rest of the run keeps its header, its index entries and its place in the
// list. Local 0 is the size, and local 2 becomes the block. 1 is the run
// before (its link is at +4), 3 the size of the run, 4 and 5 are scratch.
fn gc_alloc_large(b: u8[>..]&, rt: const RtPlan&) {
    w_i32_const(b, rt.gc_bins - 4); w_local_set(b, 1);
    w_i32_const(b, GC_LARGE_PROBES); w_local_set(b, 4);
    w_block(b, WT_VOID);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 1); w_i32_load(b, 4); w_local_tee(b, 2); w_i32_eqz(b); w_br_if(b, 1);
            gc_size(b, 2); w_local_tee(b, 3); w_local_get(b, 0); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_load(b, 8); w_i32_const(b, 2); w_i32_eq(b); w_local_set(b, 5);
                w_local_get(b, 3); w_local_get(b, 0); w_i32_sub(b); w_local_tee(b, 4);
                w_i32_const(b, GC_BIN_MAX); w_i32_ge_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 2); w_local_get(b, 4); w_i32_const(b, GC_FREE); w_i32_or(b); w_i32_store(b, 0);
                    w_local_get(b, 2); w_local_get(b, 4); w_i32_add(b); w_local_set(b, 2);
                w_else(b);
                    w_local_get(b, 1); w_local_get(b, 2); w_i32_load(b, 4); w_i32_store(b, 4);
                    w_local_get(b, 3); w_local_set(b, 0);
                w_end(b);
                w_local_get(b, 5);
                w_if(b, WT_VOID); gc_add(b, 2, 8); w_i32_const(b, 0); gc_add(b, 0, -8); w_memory_fill(b);
                w_else(b); w_local_get(b, 2); w_i32_const(b, 0); w_i32_store(b, 8); w_end(b);
                w_global_get(b, rt.g_gc_reused); w_local_get(b, 0); w_i32_add(b); w_global_set(b, rt.g_gc_reused);
                w_gc_update_trip(b, rt, 4, 5);
                w_br(b, 3);
            w_end(b);
            w_local_get(b, 2); w_local_set(b, 1);
            w_local_get(b, 4); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 4); w_br_if(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 0); w_call(b, rt.fn_alloc_raw); w_local_set(b, 2);
    w_end(b);
}

fn emit_gc_alloc(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 bytes, 1 bin/tmp, 2 header, 3 rem/size, 4 scratch, 5 scratch2. Reserve at least one word for empty buffers.
    w_local_get(b, 0); w_i32_const(b, -16); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_unreachable(b); w_end(b);
    w_local_get(b, 0); w_i32_eqz(b); w_local_get(b, 0); w_i32_add(b);
    w_i32_const(b, 15); w_i32_add(b); w_i32_const(b, -8); w_i32_and(b); w_local_set(b, 0);
    // Allocations carve from a cached run/TLAB in globals before touching free lists.
    if rt.gc_idx == 0 { gc_if_small(b); }
        // Active run leaves at least 16 bytes when size <= g_run_limit - g_run_ptr.
        w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, 2); w_i32_sub(b);
        w_local_get(b, 0); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 0); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
            w_local_get(b, 2); w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_store(b, 0);
            if rt.g_run_dirty >= 0 {
                w_global_get(b, rt.g_run_dirty);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_i32_const(b, 128); w_i32_le_u(b);
                    w_if(b, WT_VOID);
                        // Inline qword zeroing for small blocks <= 128B avoids microcoded `rep stosb` startup latency!
                        gc_add(b, 2, 8); w_local_set(b, 4);
                        w_local_get(b, 2); w_local_get(b, 0); w_i32_add(b); w_local_set(b, 5);
                        w_loop(b, WT_VOID);
                            w_local_get(b, 4); w_i64_const(b, 0); w_i64_store(b, 0);
                            gc_add(b, 4, 8); w_local_tee(b, 4); w_local_get(b, 5); w_i32_lt_u(b); w_br_if(b, 0);
                        w_end(b);
                    w_else(b);
                        gc_add(b, 2, 8); w_i32_const(b, 0); gc_add(b, 0, -8); w_memory_fill(b);
                    w_end(b);
                w_end(b);
            }
            if rt.gc_idx > 0 { w_gc_idx_range(b, rt, 2, 0, 4, 5); }
            gc_add(b, 2, 8); w_return(b);
        w_end(b);
        if rt.gc_idx > 0 { gc_if_small(b); }
        // Exhaust or retire the current active run if present.
        w_local_get(b, 2);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_run_limit); w_i32_const(b, 16); w_i32_add(b);
            w_local_get(b, 2); w_i32_sub(b); w_local_set(b, 3);
            w_local_get(b, 0); w_local_get(b, 3); w_i32_le_u(b);
            w_if(b, WT_VOID);
                // Absorb the final 0 or 8 extra bytes into this block.
                if rt.g_run_raw >= 0 {
                    w_global_get(b, rt.g_run_raw); w_i32_eqz(b);
                    w_if(b, WT_VOID);
                }
                w_global_get(b, rt.g_gc_reused);
                w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_global_get(b, rt.g_run_base); w_i32_sub(b);
                w_i32_add(b); w_global_set(b, rt.g_gc_reused);
                if rt.g_run_raw >= 0 { w_end(b); }
                if rt.g_run_dirty >= 0 {
                    w_global_get(b, rt.g_run_dirty);
                    w_if(b, WT_VOID);
                        gc_add(b, 2, 8); w_i32_const(b, 0); gc_add(b, 3, -8); w_memory_fill(b);
                    w_end(b);
                    w_i32_const(b, 0); w_global_set(b, rt.g_run_dirty);
                }
                if rt.g_run_raw >= 0 { w_i32_const(b, 0); w_global_set(b, rt.g_run_raw); }
                w_i32_const(b, 0); w_global_set(b, rt.g_run_ptr);
                w_i32_const(b, 0); w_global_set(b, rt.g_run_limit);
                w_i32_const(b, 0); w_global_set(b, rt.g_run_base);
                w_local_get(b, 2); w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_store(b, 0);
                if rt.gc_idx > 0 { w_gc_idx_range(b, rt, 2, 3, 4, 5); }
                w_gc_update_trip(b, rt, 4, 5);
                gc_add(b, 2, 8); w_return(b);
            w_end(b);
            // Otherwise 16 <= rem < size <= GC_BIN_MAX.
            // Raw TLAB tails are left unlinked (valid GC_FREE) so w_heap_rewind never leaves dangling bin entries.
            if rt.g_run_raw >= 0 {
                w_global_get(b, rt.g_run_raw);
                w_if(b, WT_VOID);
                    w_local_get(b, 2); w_local_get(b, 3); w_i32_const(b, GC_FREE); w_i32_or(b);
                    w_i64_extend_i32_u(b); w_i64_store(b, 0);
                    w_local_get(b, 2); w_i32_const(b, 0); w_i32_store(b, 8);
                    w_gc_idx_range(b, rt, 2, 3, 4, 5);
                w_else(b);
            }
            if rt.g_run_dirty >= 0 {
                w_global_get(b, rt.g_run_dirty);
                w_if(b, WT_VOID);
                    gc_add(b, 2, 8); w_i32_const(b, 0); gc_add(b, 3, -8); w_memory_fill(b);
                w_end(b);
            }
            w_local_get(b, 2); w_local_get(b, 3); w_i32_const(b, GC_FREE); w_i32_or(b); w_i32_store(b, 0);
            if rt.gc_idx > 0 { w_gc_idx_range(b, rt, 2, 3, 4, 5); }
            w_local_get(b, 3); w_i32_const(b, 1); w_i32_shr_u(b); w_i32_const(b, rt.gc_bins); w_i32_add(b); w_local_set(b, 1);
            w_local_get(b, 2); w_local_get(b, 1); w_i32_load(b, 0); w_i32_store(b, 4);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_store(b, 0);
            w_global_get(b, rt.g_gc_reused);
            w_local_get(b, 2); w_global_get(b, rt.g_run_base); w_i32_sub(b);
            w_i32_add(b); w_global_set(b, rt.g_gc_reused);
            if rt.g_run_raw >= 0 { w_end(b); w_i32_const(b, 0); w_global_set(b, rt.g_run_raw); }
            if rt.g_run_dirty >= 0 { w_i32_const(b, 0); w_global_set(b, rt.g_run_dirty); }
            w_i32_const(b, 0); w_global_set(b, rt.g_run_ptr);
            w_i32_const(b, 0); w_global_set(b, rt.g_run_limit);
            w_i32_const(b, 0); w_global_set(b, rt.g_run_base);
        w_end(b);
        // Pop the next coalesced run from bin zero.
        w_i32_const(b, rt.gc_bins); w_i32_load(b, 0); w_local_tee(b, 2);
        w_if(b, WT_VOID);
            w_i32_const(b, rt.gc_bins); w_local_get(b, 2); w_i32_load(b, 4); w_i32_store(b, 0);
            gc_size(b, 2); w_local_set(b, 3);
            if rt.g_run_dirty >= 0 {
                // Marker 2 means unzeroed run; marker 1 means already zeroed.
                w_local_get(b, 2); w_i32_load(b, 8); w_i32_const(b, 2); w_i32_eq(b); w_local_set(b, 4);
            }
            w_local_get(b, 3); w_local_get(b, 0); w_i32_sub(b); w_i32_const(b, 16); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_store(b, 0);
                if rt.g_run_dirty >= 0 {
                    w_local_get(b, 4);
                    w_if(b, WT_VOID);
                        gc_add(b, 2, 8); w_i32_const(b, 0); gc_add(b, 3, -8); w_memory_fill(b);
                    w_else(b);
                        w_local_get(b, 2); w_i32_const(b, 0); w_i32_store(b, 8);
                    w_end(b);
                } else {
                    w_local_get(b, 2); w_i32_const(b, 0); w_i32_store(b, 8);
                }
                w_global_get(b, rt.g_gc_reused); w_local_get(b, 3); w_i32_add(b); w_global_set(b, rt.g_gc_reused);
                w_gc_update_trip(b, rt, 4, 5);
                gc_add(b, 2, 8); w_return(b);
            w_end(b);
            w_local_get(b, 2); w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_store(b, 0);
            if rt.g_run_dirty >= 0 {
                w_local_get(b, 4);
                w_if(b, WT_VOID);
                    gc_add(b, 2, 8); w_i32_const(b, 0); gc_add(b, 0, -8); w_memory_fill(b);
                w_else(b);
                    w_local_get(b, 2); w_i32_const(b, 0); w_i32_store(b, 8);
                w_end(b);
                w_local_get(b, 4); w_global_set(b, rt.g_run_dirty);
            } else {
                w_local_get(b, 2); w_i32_const(b, 0); w_i32_store(b, 8);
            }
            if rt.g_run_raw >= 0 { w_i32_const(b, 0); w_global_set(b, rt.g_run_raw); }
            w_local_get(b, 2); w_global_set(b, rt.g_run_base);
            w_local_get(b, 2); w_local_get(b, 0); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
            w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_i32_const(b, 16); w_i32_sub(b); w_global_set(b, rt.g_run_limit);
            if rt.gc_idx > 0 { w_gc_idx_range(b, rt, 2, 0, 4, 5); }
            w_gc_update_trip(b, rt, 4, 5);
            gc_add(b, 2, 8); w_return(b);
        w_end(b);
        // Check exact small bin.
        w_local_get(b, 0); w_i32_const(b, 1); w_i32_shr_u(b); w_i32_const(b, rt.gc_bins); w_i32_add(b); w_local_set(b, 1);
        w_local_get(b, 1); w_i32_load(b, 0); w_local_tee(b, 2);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_load(b, 4); w_i32_store(b, 0);
            w_global_get(b, rt.g_gc_reused); w_local_get(b, 0); w_i32_add(b); w_global_set(b, rt.g_gc_reused);
            w_local_get(b, 2); w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_store(b, 0);
            w_gc_update_trip(b, rt, 4, 5);
            gc_add(b, 2, 8); w_return(b);
        w_end(b);
        // Carve a 32 KiB TLAB from g_heap_ptr when it fits in already-committed memory.
        if rt.gc_idx > 0 {
            w_global_get(b, rt.g_heap_ptr); w_local_tee(b, 2);
            w_i32_const(b, TLAB_BYTES); w_i32_add(b); w_local_tee(b, 3);
            w_local_get(b, 2); w_i32_gt_u(b);
            w_local_get(b, 3); w_memory_size(b); w_i32_const(b, 16); w_i32_shl(b); w_i32_le_u(b);
            w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_global_set(b, rt.g_heap_ptr);
                w_local_get(b, 2); w_global_get(b, rt.g_heap_high); w_i32_lt_u(b); w_local_tee(b, 4);
                w_global_set(b, rt.g_run_dirty);
                w_local_get(b, 3); w_global_get(b, rt.g_heap_high); w_i32_gt_u(b);
                w_if(b, WT_VOID); w_local_get(b, 3); w_global_set(b, rt.g_heap_high); w_end(b);
                w_i32_const(b, 1); w_global_set(b, rt.g_run_raw);
                w_local_get(b, 2); w_global_set(b, rt.g_run_base);
                w_local_get(b, 2); w_local_get(b, 0); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
                w_local_get(b, 3); w_i32_const(b, 16); w_i32_sub(b); w_global_set(b, rt.g_run_limit);
                w_local_get(b, 2); w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_store(b, 0);
                w_local_get(b, 4);
                w_if(b, WT_VOID);
                    gc_add(b, 2, 8); w_i32_const(b, 0); gc_add(b, 0, -8); w_memory_fill(b);
                w_end(b);
                w_gc_idx_range(b, rt, 2, 0, 4, 5);
                w_gc_update_trip(b, rt, 4, 5);
                gc_add(b, 2, 8); w_return(b);
            w_end(b);
        }
        w_local_get(b, 0); w_call(b, rt.fn_alloc_raw); w_local_tee(b, 2);
        w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_store(b, 0);
        if rt.gc_idx > 0 { w_gc_idx_range(b, rt, 2, 0, 4, 5); }
        gc_add(b, 2, 8); w_return(b);
    w_end(b);
    if rt.gc_idx > 0 { gc_alloc_large(b, rt); }
    else {
        // Round large requests up to the class boundary, limiting padding to 1/64.
        // Backtrack frames left by a throwing RegExp use raw, unrounded sizes.
        // They enter the class below their size and also fit.
        w_i32_const(b, 1); w_i32_const(b, 31 - GC_BIN_BITS); w_local_get(b, 0); w_i32_clz(b);
        w_i32_sub(b); w_i32_shl(b); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 3);
        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b);
        w_local_get(b, 3); w_i32_const(b, -1); w_i32_xor(b); w_i32_and(b); w_local_tee(b, 0);
        w_i32_eqz(b); w_if(b, WT_VOID); w_unreachable(b); w_end(b);
        gc_bin(b, rt, 0); w_local_set(b, 1);
        w_local_get(b, 1); w_i32_load(b, 0); w_local_tee(b, 2);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_load(b, 4); w_i32_store(b, 0);
            gc_size(b, 2); w_local_set(b, 0);
            w_local_get(b, 2); w_i32_const(b, 0); w_local_get(b, 0); w_memory_fill(b);
            w_global_get(b, rt.g_gc_reused); w_local_get(b, 0); w_i32_add(b); w_global_set(b, rt.g_gc_reused);
            w_gc_update_trip(b, rt, 4, 5);
        w_else(b);
            w_local_get(b, 0); w_call(b, rt.fn_alloc_raw); w_local_set(b, 2);
        w_end(b);
    }
    w_local_get(b, 2); w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_store(b, 0);
    w_gc_idx_range(b, rt, 2, 0, 4, 5);
    gc_add(b, 2, 8);
    if rt.fn_alloc_slow < 0 { wm_set_func_body(wm, rt.fn_alloc, 5, 0, 0, b[..]); return; }
    wm_set_func_body(wm, rt.fn_alloc_slow, 5, 0, 0, b[..]);
    b.clear();
    // 0 size, 1 block, 2 tmp, 3 end. Small blocks come from the current run;
    // empty ones and the rest take the long way.
    w_local_get(b, 0); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, GC_BIN_MAX - 16); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_const(b, 15); w_i32_add(b); w_i32_const(b, -8); w_i32_and(b); w_local_set(b, 3);
        w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, 1); w_i32_sub(b);
        w_local_get(b, 3); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_store(b, 0);
            w_local_get(b, 3); w_local_set(b, 0);
            w_local_get(b, 1); w_local_get(b, 3); w_i32_add(b); w_local_tee(b, 3); w_global_set(b, rt.g_run_ptr);
            w_gc_idx_range(b, rt, 1, 0, 2, 4);
            w_local_get(b, 1); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 1);
            w_global_get(b, rt.g_run_dirty);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_i32_const(b, 256); w_i32_gt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 1); w_i32_const(b, 0); w_local_get(b, 3); w_local_get(b, 1); w_i32_sub(b); w_memory_fill(b);
                w_else(b);
                    // 16 bytes at a time, and the last 8 of an odd size.
                    w_local_get(b, 1); w_local_set(b, 2);
                    w_local_get(b, 3); w_i32_const(b, 16); w_i32_sub(b); w_local_set(b, 4);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, 2); w_local_get(b, 4); w_i32_gt_u(b); w_br_if(b, 1);
                        w_local_get(b, 2); w_simd(b, 12); for i in 16 { b.push(0); } w_simd(b, 11); wb_u32(b, 3); wb_u32(b, 0);
                        w_local_get(b, 2); w_i32_const(b, 16); w_i32_add(b); w_local_set(b, 2); w_br(b, 0);
                    w_end(b); w_end(b);
                    w_local_get(b, 3); w_i32_const(b, 8); w_i32_sub(b); w_i64_const(b, 0); w_i64_store(b, 0);
                w_end(b);
            w_end(b);
            w_local_get(b, 1); w_return(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 0); w_return_call(b, rt.fn_alloc_slow);
    wm_set_func_body(wm, rt.fn_alloc, 4, 0, 0, b[..]);
}

// Materialize the unused tail of the active nursery run as a valid GC_FREE block
// (or rewind g_heap_ptr when an active TLAB sits at the heap end) before indexing/sweeping.
fn gc_flush_run(b: u8[>..]&, rt: const RtPlan&) {
    w_global_get(b, rt.g_run_ptr); w_local_tee(b, 0);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_run_limit); w_i32_const(b, 16); w_i32_add(b); w_local_set(b, 2);
        if rt.g_run_raw >= 0 {
            w_global_get(b, rt.g_run_raw);
            w_local_get(b, 2); w_global_get(b, rt.g_heap_ptr); w_i32_eq(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_global_set(b, rt.g_heap_ptr);
            w_else(b);
        }
        w_local_get(b, 2); w_local_get(b, 0); w_i32_sub(b); w_local_set(b, 1);
        w_local_get(b, 0); w_local_get(b, 1); w_i32_const(b, GC_FREE); w_i32_or(b);
        w_i64_extend_i32_u(b); w_i64_store(b, 0);
        w_local_get(b, 1); w_i32_const(b, GC_BIN_MAX); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0);
            if rt.g_run_dirty >= 0 {
                w_i32_const(b, 2); w_i32_const(b, 1); w_global_get(b, rt.g_run_dirty); w_select(b);
            } else {
                w_i32_const(b, 1);
            }
            w_i32_store(b, 8);
        w_end(b);
        if rt.gc_idx > 0 { w_gc_idx_range(b, rt, 0, 1, 2, 3); }
        if rt.g_run_raw >= 0 {
            w_global_get(b, rt.g_run_raw); w_i32_eqz(b);
            w_if(b, WT_VOID);
        }
        w_global_get(b, rt.g_gc_reused);
        w_local_get(b, 0); w_global_get(b, rt.g_run_base); w_i32_sub(b);
        w_i32_add(b); w_global_set(b, rt.g_gc_reused);
        if rt.g_run_raw >= 0 {
            w_end(b);
            w_end(b);
            w_i32_const(b, 0); w_global_set(b, rt.g_run_raw);
        }
        if rt.g_run_dirty >= 0 { w_i32_const(b, 0); w_global_set(b, rt.g_run_dirty); }
        w_i32_const(b, 0); w_global_set(b, rt.g_run_ptr);
        w_i32_const(b, 0); w_global_set(b, rt.g_run_limit);
        w_i32_const(b, 0); w_global_set(b, rt.g_run_base);
    w_end(b);
}

// Bytes between the heap walk and the loads that prepare it.
const GC_AHEAD: i64 = 1536;
// Smallest standalone heap with an old generation, a size that matters even
// in small long-lived instances and collections between full traces.
const GC_OLD_LIMIT: i64 = GC_JOB_MAX / 4;
const GC_OLD_SLACK: i64 = GC_JOB_MAX / 16;
const GC_MINOR_LIMIT: i64 = 15;

// The index and sweep cover the same suffix of the heap.
fn gc_base(b: u8[>..]&, rt: const RtPlan&) {
    if rt.g_gc_base >= 0 { w_global_get(b, rt.g_gc_base); }
    else { w_i32_const(b, rt.heap_start); }
}

// Address candidates may point inside a property table, environment
// or backing buffer. A temporary index gives the first allocation
// intersecting each 256-byte region, bounding the local search.
fn emit_gc_mark(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // Local 2 holds the heap offset, then the end of the current block.
    w_local_get(b, 0); gc_base(b, rt); w_i32_sub(b); w_local_tee(b, 2);
    w_global_get(b, rt.g_gc_end); gc_base(b, rt); w_i32_sub(b); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_return(b); w_end(b);
    if rt.gc_idx > 0 {
        w_global_get(b, rt.g_gc_fast_idx);
        w_if(b, WT_I32);
            w_local_get(b, 0); w_i32_const(b, 8); w_i32_shr_u(b); w_i32_const(b, 2); w_i32_shl(b);
            w_i32_load(b, rt.gc_idx);
        w_else(b);
            w_global_get(b, rt.g_gc_end);
            w_local_get(b, 2); w_i32_const(b, 8); w_i32_shr_u(b); w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b);
            w_i32_load(b, 0); w_i32_const(b, -8); w_i32_and(b);
        w_end(b); w_local_set(b, 1);
    } else {
        w_global_get(b, rt.g_gc_end);
        w_local_get(b, 2); w_i32_const(b, 8); w_i32_shr_u(b); w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b);
        w_i32_load(b, 0); w_i32_const(b, -8); w_i32_and(b); w_local_set(b, 1);
    }
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 1); w_local_get(b, 1); w_i32_load(b, 0); w_local_tee(b, 3);
        w_i32_const(b, -8); w_i32_and(b); w_i32_add(b); w_local_tee(b, 2);
        w_local_get(b, 0); w_i32_gt_u(b); w_br_if(b, 1);
        w_local_get(b, 2); w_local_set(b, 1); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 1); w_i32_load(b, 4);
    w_local_get(b, 3); w_i32_const(b, 7); w_i32_and(b); w_i32_const(b, GC_FREE); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID); w_return(b); w_end(b);
    w_local_get(b, 1); w_global_get(b, rt.g_gc_work); w_i32_store(b, 4);
    w_local_get(b, 1); w_global_set(b, rt.g_gc_work);
    wm_set_func_body(wm, rt.fn_gc_mark, 3, 0, 0, b[..]);
}

// Large frames can have hundreds of roots at each loop. Share their
// stores across checkpoints. This helper must never allocate or collect.
const GC_SPILL_WIDTH: i64 = 8;

fn emit_gc_spill(wm: WasmModule&, rt: RtPlan&) {
    var params: u8[>..] = [];
    params.resize(GC_SPILL_WIDTH + 1, WT_I64);
    params[0] = WT_I32;
    var empty: u8[0] = [];
    rt.fn_gc_spill = wm_reserve_func(wm, wm_add_type(wm, params[..], empty[..]));
    var b: u8[>..] = [];
    for i in GC_SPILL_WIDTH {
        w_local_get(b, 0); w_local_get(b, 1 + i);
        w_i32_wrap_i64(b); w_i32_store(b, i * 4);
    }
    wm_set_func_body(wm, rt.fn_gc_spill, 0, 0, 0, b[..]);
}

// Only the current frame can have live locals newer than its entry
// watermark. Spill their address words and the (possibly boxed) receiver.
// No JavaScript runs during this collection, including cleanup callbacks.
fn w_gc_checkpoint(b: u8[>..]&, rt: const RtPlan&, floor: i64, base: i64, count: i64, frame: i64) {
    let all: i64[0] = [];
    w_gc_checkpoint_slots(b, rt, floor, base, count, frame, all[..]);
}

fn gc_root_slot(base: i64, slots: const i64[:], index: i64) -> i64 {
    if index == 0 { return 1; } // receiver
    if slots.len > 0 { return slots[index-1]; }
    return base + index - 1;
}

// An empty selection uses the first count contiguous slots.
fn w_gc_checkpoint_slots(b: u8[>..]&, rt: const RtPlan&, floor: i64, base: i64, count: i64, frame: i64, slots: const i64[:]) {
    // Fast 1-compare gate: g_gc_trip holds the exact g_run_ptr threshold where
    // w_gc_charge reaches g_gc_limit.
    if rt.g_gc_trip >= 0 {
        w_global_get(b, rt.g_run_ptr); w_global_get(b, rt.g_gc_trip); w_i32_ge_u(b);
        w_if(b, WT_VOID);
    }
    // A partial collection may have to trace the entire caller heap.
    // Charge at least half the previous heap span between passes so
    // repeated calls on a growing heap cannot cause quadratic scanning.
    w_gc_charge(b, rt); w_global_get(b, rt.g_gc_limit); w_i32_ge_u(b);
    // A small helper cannot reclaim the caller's allocations. Defer to
    // an enclosing loop unless this frame grew the heap substantially.
    w_global_get(b, rt.g_heap_ptr); w_i64_extend_i32_u(b);
    w_local_get(b, floor); w_i64_extend_i32_u(b); w_i64_sub(b);
    w_global_get(b, rt.g_gc_limit); w_i64_extend_i32_u(b); w_i64_ge_s(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, floor); w_global_set(b, rt.g_gc_floor);
        var i: i64 = 0;
        while i + GC_SPILL_WIDTH <= count + 1 {
            w_i32_const(b, rt.gc_roots + i * 4);
            for j in GC_SPILL_WIDTH {
                w_local_get(b, gc_root_slot(base, slots, i + j));
            }
            w_call(b, rt.fn_gc_spill);
            i += GC_SPILL_WIDTH;
        }
        while i <= count {
            w_i32_const(b, rt.gc_roots);
            w_local_get(b, gc_root_slot(base, slots, i));
            w_i32_wrap_i64(b); w_i32_store(b, i * 4);
            i += 1;
        }
        var end = rt.gc_roots + (count + 1) * 4;
        if frame >= 0 {
            w_i32_const(b, end); w_local_get(b, frame); w_i32_store(b, 0);
            end += 4;
        }
        w_i32_const(b, end); w_global_set(b, rt.g_gc_roots_end);
        w_call(b, rt.fn_gc_collect);
        w_i32_const(b, 0); w_global_set(b, rt.g_gc_floor);
        w_i32_const(b, 0); w_global_set(b, rt.g_gc_roots_end);
    w_end(b);
    if rt.g_gc_trip >= 0 { w_end(b); }
}

// Steps of a body that matter for the life of its locals.
const LIFE_READ: u8 = 0;
const LIFE_WRITE: u8 = 1;
const LIFE_OPEN: u8 = 2;
const LIFE_ELSE: u8 = 3;
const LIFE_END: u8 = 4;
const LIFE_JUMP: u8 = 5;  // may continue behind a label
const LIFE_STOP: u8 = 6;  // doesn't continue with the next step
const LIFE_SAVE: u8 = 7;  // a checkpoint

struct LifeStep {
    kind: u8 = 0,
    arg: i64 = 0, // the local, the block or the checkpoint
}

struct LifeBlock {
    op: u8 = 0,
    handler: i64 = -1, // block that catches
    other: bool = false, // has an else
}

// The steps of a body. False if it has an instruction outside the subset.
fn life_steps(code: const u8[:], base: i64, count: i64, spills: const WasmSpan[:], steps: LifeStep[>..]&, blocks: LifeBlock[>..]&) -> bool {
    var open: i64[>..] = [];
    var pos: i64 = 0;
    var span: i64 = 0;
    while pos < code.len {
        if span < spills.len && pos == spills[span].start {
            steps.push(LifeStep { kind: LIFE_SAVE, arg: span });
            pos += spills[span].len;
            span += 1;
            continue;
        }
        let at = pos;
        let op = code[pos];
        let arg = wb_next(code, pos);
        if arg < 0 { return false; }
        if (op >= 2 && op <= 4) || op == 0x1f {
            var scope = LifeBlock { op: op };
            if op == 0x1f {
                if arg >= open.len { return false; }
                scope.handler = open[open.len - 1 - arg];
            }
            steps.push(LifeStep { kind: LIFE_OPEN, arg: blocks.len });
            open.push(blocks.len);
            blocks.push(scope);
        } else if op == 5 {
            if open.len == 0 { return false; }
            blocks[open[open.len - 1]].other = true;
            steps.push(LifeStep { kind: LIFE_ELSE, arg: open[open.len - 1] });
        } else if op == 11 {
            if open.len == 0 { continue; }
            steps.push(LifeStep { kind: LIFE_END, arg: open[open.len - 1] });
            open.pop();
        } else if op == 12 || op == 13 {
            if arg < open.len { steps.push(LifeStep { kind: LIFE_JUMP, arg: open[open.len - 1 - arg] }); }
            if op == 12 { steps.push(LifeStep { kind: LIFE_STOP }); }
        } else if op == 14 {
            var next = at + 1;
            let labels = wb_leb(code, next);
            for _ in labels + 1 {
                let label = wb_leb(code, next);
                if label < open.len { steps.push(LifeStep { kind: LIFE_JUMP, arg: open[open.len - 1 - label] }); }
            }
            steps.push(LifeStep { kind: LIFE_STOP });
        } else if op == 0 || op == 8 || op == 15 || op == 0x12 || op == 0x13 {
            steps.push(LifeStep { kind: LIFE_STOP });
        } else if op >= 0x20 && op <= 0x22 && arg >= base && arg < base + count {
            steps.push(LifeStep { kind: if op == 0x20 { LIFE_READ } else { LIFE_WRITE }, arg: arg - base });
        }
    }
    return open.len == 0 && span == spills.len;
}

// Which locals may still be read after each checkpoint, one bit per local
// and `words` words per checkpoint. Walks backwards until the starts of
// the loops don't change any more. Every step of a try may throw.
fn life_after(steps: const LifeStep[:], blocks: const LifeBlock[:], words: i64, saved: i64[>..]&) {
    var after: i64[>..] = [];  // at each block's label
    var arms: i64[>..] = [];   // at the start of each else
    after.resize(blocks.len * words, 0);
    arms.resize(blocks.len * words, 0);
    var live: i64[>..] = [];
    live.resize(words, 0);
    var caught: i64[>..] = []; // what handlers need, for each open try
    var changed = true;
    while changed {
        changed = false;
        for w in words { live[w] = 0; }
        caught.clear();
        caught.resize(words, 0);
        var at = steps.len;
        while at > 0 {
            at -= 1;
            let step = steps[at];
            let hand = caught.len - words;
            if step.kind == LIFE_READ {
                live[step.arg >> 6] |= 1 << (step.arg & 63);
            } else if step.kind == LIFE_WRITE {
                let w = step.arg >> 6;
                live[w] = (live[w] & ~(1 << (step.arg & 63))) | caught[hand + w];
            } else if step.kind == LIFE_JUMP {
                for w in words { live[w] |= after[step.arg * words + w]; }
            } else if step.kind == LIFE_STOP {
                for w in words { live[w] = caught[hand + w]; }
            } else if step.kind == LIFE_SAVE {
                for w in words { saved[step.arg * words + w] = live[w]; }
            } else if step.kind == LIFE_END {
                let scope = blocks[step.arg];
                if scope.op != 3 { for w in words { after[step.arg * words + w] = live[w]; } }
                if scope.op == 0x1f {
                    for w in words {
                        let need = caught[hand + w] | after[scope.handler * words + w];
                        caught.push(need);
                        live[w] |= need;
                    }
                }
            } else if step.kind == LIFE_ELSE {
                for w in words {
                    arms[step.arg * words + w] = live[w];
                    live[w] = after[step.arg * words + w];
                }
            } else {
                let scope = blocks[step.arg];
                if scope.op == 4 {
                    for w in words { live[w] |= if scope.other { arms[step.arg * words + w] } else { after[step.arg * words + w] }; }
                } else if scope.op == 3 {
                    for w in words {
                        if live[w] != after[step.arg * words + w] { after[step.arg * words + w] = live[w]; changed = true; }
                    }
                } else if scope.op == 0x1f {
                    caught.resize(hand, 0);
                }
            }
        }
    }
}

// Checkpoints save every local at first. Keep those that are read later
// and may hold an object by then. A branch can only go backwards to an
// enclosing loop, so a write anywhere in the outermost loop counts.
fn gc_trim_spills(code: u8[>..]&, rt: const RtPlan&, floor: i64, base: i64, count: i64, numbers: const bool[:], spills: WasmSpan[>..]&) {
    var first: i64[>..] = [];
    var loops: i64[>..] = [];
    first.resize(count, code.len);
    var pos: i64 = 0;
    var depth: i64 = 0;
    var outer: i64 = -1;
    var primitive = false;
    while pos < code.len {
        if loops.len < spills.len && pos == spills[loops.len].start {
            if outer < 0 { return; }
            pos += spills[loops.len].len;
            primitive = false;
            loops.push(outer);
            continue;
        }
        let at = pos;
        let op = code[pos];
        let arg = wb_next(code[..], pos);
        if arg < 0 { return; }
        if (op >= 2 && op <= 4) || op == 0x1f {
            if op == 3 && outer < 0 { outer = at; }
            if outer >= 0 { depth += 1; }
        } else if op == 11 && outer >= 0 {
            depth -= 1;
            if depth == 0 { outer = -1; }
        } else if (op == 0x21 || op == 0x22) && arg >= base && arg < base + count {
            if !primitive && first[arg - base] == code.len { first[arg - base] = if outer >= 0 { outer } else { at }; }
        }
        // A store directly from the immutable primitive globals (especially
        // undefined at function entry) cannot introduce a heap reference.
        primitive = op == 0x23 && arg >= rt.g_primitive_base && arg <= rt.g_primitive_base + (JS_TDZ - JS_UNDEF);
    }
    if loops.len != spills.len { return; }

    var steps: LifeStep[>..] = [];
    var blocks: LifeBlock[>..] = [];
    if !life_steps(code[..], base, count, spills[..], steps, blocks) { return; }
    let words = (count + 63) >> 6;
    var saved: i64[>..] = [];
    saved.resize(spills.len * words, 0);
    life_after(steps[..], blocks[..], words, saved);

    var body: u8[>..] = [];
    var live: i64[>..] = [];
    pos = 0;
    for i in spills.len {
        live.clear();
        for j in count {
            if numbers.len > j && numbers[j] { continue; }
            if first[j] <= loops[i] && (saved[i * words + (j >> 6)] >> (j & 63) & 1) != 0 { live.push(base+j); }
        }
        let span = spills[i];
        body.append(code[pos..span.start]);
        pos = span.start + span.len;
        spills[i].start = body.len;
        w_gc_checkpoint_slots(body, rt, floor, base, live.len, -1, live[..]);
        spills[i].len = body.len - spills[i].start;
    }
    body.append(code[pos..]);
    code.clear();
    code.append(body[..]);
}

// Collector locals that survive across blocks or phases. During indexing
// the limit is the absolute heap end, during tracing it is the heap span.
const GC_LIMIT: i64 = 9;
const GC_HAS_WEAK_SLOTS: i64 = 10;
const GC_BASE: i64 = 11;
const GC_MARK_BASE: i64 = 12;
const GC_WORD: i64 = 13;
// Tracing has finished with these locals when the sweep starts.
const GC_OLD_ROOM: i64 = 8;
const GC_OLD_END: i64 = GC_MARK_BASE;
const GC_WORD2: i64 = 14;

// Each group of 16 index entries spans 4 KiB relative to the trace base.
// The low bit of its first aligned pointer flags a group containing a live
// header or a large block that must keep its own free-list entry.
// The flag stays set until the next index build. Reuse the loaded
// pointer for the first store and leave an already pinned group alone.
fn gc_pin_region(b: u8[>..]&, rt: const RtPlan&, scratch: i64, entry: i64) {
    if rt.gc_idx > 0 {
        w_global_get(b, rt.g_gc_fast_idx);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_const(b, 12); w_i32_shr_u(b);
            w_i32_const(b, 1); w_i32_store8(b, rt.gc_live_pins);
        w_else(b);
    }
    w_global_get(b, rt.g_gc_end);
    w_local_get(b, 0); gc_base(b, rt); w_i32_sub(b);
    w_i32_const(b, 12); w_i32_shr_u(b); w_i32_const(b, 6); w_i32_shl(b);
    w_i32_add(b); w_local_tee(b, scratch); w_i32_load(b, 0); w_local_tee(b, entry);
    w_i32_const(b, 1); w_i32_and(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, scratch); w_local_get(b, entry); w_i32_const(b, 1); w_i32_or(b); w_i32_store(b, 0);
    w_end(b);
    if rt.gc_idx > 0 { w_end(b); }
}

// A block of this size gets its index entries at once.
const GC_WIDE_BLOCK: i64 = 4096;
const GC_WIDE_TEXT: i64 = 512;

fn gc_index(b: u8[>..]&, rt: const RtPlan&) {
    w_global_get(b, rt.g_heap_ptr); w_local_tee(b, 3); w_global_set(b, rt.g_gc_end);
    // Use scratch space at the heap end until sweeping. Nothing allocates
    // during indexing or tracing and each entry is written before use.
    // Track these bytes so a later WASI allocation will clear them.
    w_local_get(b, 3); gc_base(b, rt); w_i32_sub(b); w_i32_const(b, 255); w_i32_add(b);
    w_i32_const(b, 8); w_i32_shr_u(b); w_i32_const(b, 2); w_i32_shl(b);
    w_local_get(b, 3); w_i32_add(b); w_local_tee(b, 1);
    w_local_get(b, 3); w_i32_lt_u(b); w_if(b, WT_VOID); w_unreachable(b); w_end(b);
    // Compare page counts so a full 4 GiB memory cannot wrap to zero. Leave
    // room for the loads that run ahead of the walk below.
    gc_add(b, 1, GC_AHEAD + 255); w_i32_const(b, 16); w_i32_shr_u(b);
    w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 2);
    w_memory_size(b); w_i32_gt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_memory_size(b); w_i32_sub(b); w_memory_grow(b);
        w_i32_const(b, -1); w_i32_eq(b); w_if(b, WT_VOID); w_unreachable(b); w_end(b);
    w_end(b);
    if rt.g_heap_high >= 0 {
        w_local_get(b, 1); w_global_get(b, rt.g_heap_high); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_local_get(b, 1); w_global_set(b, rt.g_heap_high); w_end(b);
    }
    // Local 5 tracks the live end, including cached zone and locale data.
    w_local_get(b, 3); w_local_set(b, GC_LIMIT);
    gc_base(b, rt); w_local_tee(b, 5); w_local_tee(b, 0); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, GC_LIMIT); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 4);
        w_local_get(b, 0); w_local_get(b, 4); w_i32_const(b, -8); w_i32_and(b); w_i32_add(b); w_local_set(b, 1);
        // Most of a heap with little live data is a few large free blocks.
        // Their entries are all equal, and nothing behind them is needed soon.
        w_local_get(b, 4); w_i32_const(b, GC_WIDE_BLOCK); w_i32_ge_u(b);
        w_local_get(b, 2); w_local_get(b, 1); w_i32_lt_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 255); w_i32_add(b);
            w_i32_const(b, 8); w_i32_shr_u(b); w_i32_const(b, 2); w_i32_shl(b); w_local_tee(b, 7);
            w_i32_const(b, 6); w_i32_shl(b); w_local_get(b, 2); w_i32_add(b); w_local_set(b, 2);
            w_local_get(b, 3); w_local_get(b, 0); w_i32_store(b, 0);
            w_i32_const(b, 4); w_local_set(b, GC_BASE);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, GC_BASE); w_local_get(b, 7); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 3); w_local_get(b, GC_BASE); w_i32_add(b); w_local_get(b, 3);
                w_local_get(b, 7); w_local_get(b, GC_BASE); w_i32_sub(b); w_local_get(b, GC_BASE);
                w_local_get(b, 7); w_local_get(b, GC_BASE); w_i32_sub(b); w_local_get(b, GC_BASE); w_i32_lt_u(b); w_select(b);
                w_memory_copy(b);
                w_local_get(b, GC_BASE); w_i32_const(b, 1); w_i32_shl(b); w_local_set(b, GC_BASE); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 3); w_local_get(b, 7); w_i32_add(b); w_local_set(b, 3);
        w_end(b);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 3); w_local_get(b, 0); w_i32_store(b, 0);
            // The walk goes from header to header, so the processor cannot load
            // the next one early. Touch a later region to have it in cache.
            for i in 4 { w_local_get(b, 2); w_i32_load(b, GC_AHEAD + i * 64); w_drop(b); }
            gc_add(b, 3, 4); w_local_set(b, 3);
            gc_add(b, 2, 256); w_local_set(b, 2); w_br(b, 0);
        w_end(b); w_end(b);
        // A region's first index entry is now initialized. Keep the
        // common path for ordinary blocks below 512 bytes branch-light.
        // GC_BASE is scratch here until gc_trace saves the sweep base.
        w_i32_const(b, ~(GC_BIN_MAX - 8)); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i32_const(b, GC_BIN_MAX + 8); w_i32_ge_u(b);
            w_if(b, WT_VOID); gc_pin_region(b, rt, 7, GC_BASE); w_end(b);
            w_local_get(b, 4); w_i32_const(b, 7); w_i32_and(b); w_local_tee(b, 4);
            w_i32_const(b, GC_FREE); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 4);
            w_else(b);
                w_local_get(b, 4); w_i32_const(b, GC_CACHED); w_i32_eq(b);
                w_if(b, WT_VOID);
                    gc_pin_region(b, rt, 7, GC_BASE);
                    w_local_get(b, 0); w_i32_const(b, 1); w_i32_store(b, 4);
                    w_local_get(b, 1); w_local_set(b, 5);
                w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 1); w_local_set(b, 0); w_br(b, 0);
    w_end(b); w_end(b);
    w_i32_const(b, 1); w_global_set(b, rt.g_gc_work);
}

// Mark the cached blocks without tracing them, as the walk in gc_index does.
// Local 5 is the live end.
fn gc_keep_cached(b: u8[>..]&, rt: const RtPlan&) {
    w_i32_const(b, rt.gc_cached); w_i32_load(b, 0); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 2); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 2);
        w_i32_const(b, 2); w_i32_shl(b); w_i32_load(b, rt.gc_cached + 4); w_local_tee(b, 0);
        gc_base(b, rt); w_i32_lt_u(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_const(b, 1); w_i32_store(b, 4);
        gc_pin_region(b, rt, 1, 3);
        w_local_get(b, 0); gc_size(b, 0); w_i32_add(b); w_local_tee(b, 1);
        w_local_get(b, 5); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_local_get(b, 1); w_local_set(b, 5); w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
}

// A weak collection keeps its backing storage alive. A value becomes
// reachable only when its key has been marked independently. A value
// may itself reach more keys or collections, so repeat to a fixed point.
// Local 8 heads the list of reachable weak collections. Membership and
// iteration order are unobservable, so compact their entries in place.
fn gc_ephemerons(b: u8[>..]&, rt: const RtPlan&, compact: bool) {
    w_local_get(b, 8); w_local_set(b, 0);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 0); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 0); w_i32_load(b, 32); w_local_tee(b, 1); w_local_set(b, 3);
        w_local_get(b, 0); w_i32_load(b, 24); w_i32_const(b, 24); w_i32_mul(b);
        w_local_get(b, 1); w_i32_add(b); w_local_set(b, 2);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 1); w_i32_load(b, 16); w_if(b, WT_VOID);
                w_local_get(b, 1); w_i64_load(b, 0); w_local_set(b, GC_WORD);
                w_has_tag_local(b, GC_WORD, TAG_SYM); w_if(b, WT_I32); w_i32_const(b, 1);
                w_else(b);
                    w_local_get(b, GC_WORD); w_i32_wrap_i64(b); w_i32_const(b, 4); w_i32_sub(b); w_i32_load(b, 0);
                w_end(b);
                w_if(b, WT_VOID);
                    if compact {
                        w_local_get(b, 3); w_local_get(b, 1); w_i32_const(b, 24); w_memory_copy(b);
                        gc_add(b, 3, 24); w_local_set(b, 3);
                    } else {
                        w_local_get(b, 1); w_i32_load(b, 8); w_call(b, rt.fn_gc_mark);
                    }
                w_end(b);
            w_end(b);
            gc_add(b, 1, 24); w_local_set(b, 1); w_br(b, 0);
        w_end(b); w_end(b);
        if compact {
            w_local_get(b, 3); w_i32_const(b, 0); w_local_get(b, 2); w_local_get(b, 3); w_i32_sub(b); w_memory_fill(b);
            w_local_get(b, 3); w_local_get(b, 0); w_i32_load(b, 32); w_i32_sub(b);
            w_i32_const(b, 24); w_i32_div_u(b); w_local_set(b, 4);
            w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 44);
            for i in 2 { w_local_get(b, 0); w_local_get(b, 4); w_i32_store(b, 24+i*12); }
            w_local_get(b, 0); w_i32_load(b, 40); w_local_set(b, 4);
            w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 40);
            w_local_get(b, 4);
        } else { w_local_get(b, 0); w_i32_load(b, 40); }
        w_local_set(b, 0); w_br(b, 0);
    w_end(b); w_end(b);
}

// Whether the block at local 0, of the kind in local 3, is this weak object.
fn gc_is_weak(b: u8[>..]&, object: i64) {
    w_local_get(b, 3); w_i32_const(b, GC_WEAK); w_i32_eq(b);
    w_local_get(b, 0); w_i32_load(b, 8); w_i32_const(b, object); w_i32_eq(b); w_i32_and(b);
}

// Loop checkpoints keep weak edges strong until the end of the job.
// Minor collections defer WeakMap and WeakSet compaction until a full
// trace sees keys in both generations.
fn gc_trace_kind(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 0); w_i32_load(b, 0); w_i32_const(b, 7); w_i32_and(b);
    if rt.gc_roots != 0 {
        w_i32_const(b, 0); w_global_get(b, rt.g_gc_floor); w_i32_eqz(b); w_select(b);
    }
    if rt.g_gc_base >= 0 {
        w_i32_const(b, 0); gc_base(b, rt); w_i32_const(b, rt.heap_start); w_i32_eq(b); w_select(b);
    }
    w_local_set(b, 3);
}

// Reject non-pointers before the hot call. Roots and ephemerons call
// fn_gc_mark directly, so that function still checks its own inputs.
fn gc_mark_candidate(b: u8[>..]&, rt: const RtPlan&) {
    w_local_tee(b, 4); w_local_get(b, GC_MARK_BASE); w_i32_sub(b);
    w_local_get(b, GC_LIMIT); w_i32_lt_u(b);
    w_if(b, WT_VOID); w_local_get(b, 4); w_call(b, rt.fn_gc_mark); w_end(b);
}

// Compare the four words at local 2 plus `offset` with the marked range.
fn gc_in_range(b: u8[>..]&, offset: i64) {
    w_local_get(b, 2); w_simd(b, 0); wb_u32(b, 3); wb_u32(b, offset); // v128.load
    w_local_get(b, GC_MARK_BASE); w_simd(b, 17); // i32x4.splat
    w_simd(b, 177); // i32x4.sub
    w_local_get(b, GC_LIMIT); w_simd(b, 17);
    w_simd(b, 58); // i32x4.lt_u
}

// Advance local 2 to the next 32 bytes with a word in the marked range.
fn gc_skip_old(b: u8[>..]&) {
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_i32_const(b, 32); w_i32_add(b); w_local_get(b, 1); w_i32_gt_u(b); w_br_if(b, 1);
        for i in 2 { gc_in_range(b, i * 16); }
        w_simd(b, 80); // v128.or
        w_simd(b, 83); // v128.any_true
        w_br_if(b, 1);
        gc_add(b, 2, 32); w_local_set(b, 2); w_br(b, 0);
    w_end(b); w_end(b);
}

// Mark from the 16 bytes at local 2.
fn gc_scan_pair(b: u8[>..]&, rt: const RtPlan&) {
    gc_in_range(b, 0); w_simd(b, 83); // v128.any_true
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_i64_load(b, 0); w_local_set(b, GC_WORD);
        w_local_get(b, 2); w_i64_load(b, 8); w_local_set(b, GC_WORD2);
        w_local_get(b, GC_WORD); w_i32_wrap_i64(b); gc_mark_candidate(b, rt);
        w_local_get(b, GC_WORD); w_i64_const(b, 32); w_i64_shr_u(b); w_i32_wrap_i64(b); gc_mark_candidate(b, rt);
        w_local_get(b, GC_WORD2); w_i32_wrap_i64(b); gc_mark_candidate(b, rt);
        w_local_get(b, GC_WORD2); w_i64_const(b, 32); w_i64_shr_u(b); w_i32_wrap_i64(b); gc_mark_candidate(b, rt);
    w_end(b);
    gc_add(b, 2, 16); w_local_set(b, 2);
}

// Mark from [2,1) except its last bytes, 32 bytes at a time while none of
// them is an address in the marked range.
fn gc_scan_sparse(b: u8[>..]&, rt: const RtPlan&) {
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        gc_skip_old(b);
        w_local_get(b, 2); w_i32_const(b, 32); w_i32_add(b); w_local_get(b, 1); w_i32_gt_u(b); w_br_if(b, 1);
        gc_scan_pair(b, rt); w_br(b, 0);
    w_end(b); w_end(b);
}

// Trace the aligned payload in [2,1), leaving the end in local 2.
// Scan 16 bytes (4 half-words) per iteration with a single combined range check
// so non-pointer old-gen and string/number payloads execute zero branches.
fn gc_scan_words(b: u8[>..]&, rt: const RtPlan&) {
    if rt.gc_idx > 0 {
        // Long blocks are mostly text and numbers.
        w_local_get(b, 1); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 256); w_i32_ge_u(b);
        w_if(b, WT_VOID); gc_scan_sparse(b, rt); w_end(b);
    }
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_i32_const(b, 16); w_i32_add(b); w_local_get(b, 1); w_i32_gt_u(b); w_br_if(b, 1);
        gc_scan_pair(b, rt); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 2); w_local_get(b, 1); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_i64_load(b, 0); w_local_tee(b, GC_WORD);
        w_i32_wrap_i64(b); gc_mark_candidate(b, rt);
        w_local_get(b, GC_WORD); w_i64_const(b, 32); w_i64_shr_u(b); w_i32_wrap_i64(b); gc_mark_candidate(b, rt);
        gc_add(b, 2, 8); w_local_set(b, 2);
    w_end(b);
}

// A cached pattern stays compiled across collections unless it is larger.
const GC_KEEP_PATTERN: i64 = 65536;

// The tables of compiled patterns and of the shapes that JSON.parse has seen
// are small, and refilling them costs more than a collection. Their entries
// are roots. The other caches are weak and were cleared.
fn gc_keep_tables(b: u8[>..]&, rt: const RtPlan&) {
    if rt.rx_cache != 0 {
        w_i32_const(b, RX_CACHE_BYTES); w_local_set(b, 0);
        w_loop(b, WT_VOID);
            gc_add(b, 0, -RX_CACHE_ENTRY); w_local_tee(b, 0); w_i32_load(b, rt.rx_cache + 8); w_local_tee(b, 1);
            w_if(b, WT_VOID);
                gc_add(b, 1, -8); w_i32_load(b, 0); w_i32_const(b, GC_KEEP_PATTERN); w_i32_gt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, rt.rx_cache);
                    w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, rt.rx_cache + 8);
                w_else(b);
                    w_local_get(b, 1); w_call(b, rt.fn_gc_mark);
                    w_local_get(b, 0); w_i32_load(b, rt.rx_cache); w_call(b, rt.fn_gc_mark);
                w_end(b);
            w_end(b);
            w_local_get(b, 0); w_br_if(b, 0);
        w_end(b);
    }
    if rt.rx_literals.len > 0 {
        w_i32_const(b, RX_LITERAL_BYTES * rt.rx_literals.len); w_local_set(b, 0);
        w_loop(b, WT_VOID);
            gc_add(b, 0, -RX_LITERAL_BYTES); w_local_tee(b, 0); w_i32_load(b, rt.rx_programs); w_call(b, rt.fn_gc_mark);
            w_local_get(b, 0); w_br_if(b, 0);
        w_end(b);
    }
    if rt.json_shapes != 0 {
        w_i32_const(b, JSON_SHAPE_TOTAL); w_local_set(b, 0);
        w_loop(b, WT_VOID);
            gc_add(b, 0, -4); w_local_tee(b, 0); w_i32_load(b, rt.json_shapes); w_call(b, rt.fn_gc_mark);
            w_local_get(b, 0); w_br_if(b, 0);
        w_end(b);
    }
}

fn gc_trace(b: u8[>..]&, wm: const WasmModule&, rt: const RtPlan&) {
    if rt.gc_roots != 0 {
        w_global_get(b, rt.g_gc_floor); w_if(b, WT_VOID);
            // When g_gc_base == g_gc_floor, gc_scan_words scans [heap_start, g_gc_base)
            // directly and gc_sweep leaves everything below g_gc_base intact.
            if rt.g_gc_base >= 0 {
                w_global_get(b, rt.g_gc_base); w_global_get(b, rt.g_gc_floor); w_i32_lt_u(b);
                w_if(b, WT_VOID);
            }
            w_global_get(b, rt.g_gc_work); w_local_set(b, 2);
            w_global_get(b, rt.g_gc_floor); w_global_get(b, rt.g_gc_end);
            w_global_get(b, rt.g_gc_floor); w_global_get(b, rt.g_gc_end); w_i32_lt_u(b);
            w_select(b); w_local_set(b, 3);
            w_i32_const(b, rt.heap_start); w_local_set(b, 0);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
                // Only cached blocks are premarked at this point. Tags
                // GC_FREE and GC_CACHED differ in just the low bit.
                w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 1);
                w_i32_const(b, 6); w_i32_and(b); w_i32_const(b, GC_FREE); w_i32_ne(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_local_get(b, 2); w_i32_store(b, 4);
                    w_local_get(b, 0); w_local_set(b, 2);
                w_end(b);
                w_local_get(b, 0); w_local_get(b, 1); w_i32_const(b, -8); w_i32_and(b);
                w_i32_add(b); w_local_set(b, 0); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 2); w_global_set(b, rt.g_gc_work);
            if rt.g_gc_base >= 0 { w_end(b); }
            w_i32_const(b, rt.gc_roots); w_local_set(b, 0);
            w_loop(b, WT_VOID);
                w_local_get(b, 0); w_i32_load(b, 0); w_call(b, rt.fn_gc_mark);
                gc_add(b, 0, 4); w_local_tee(b, 0); w_global_get(b, rt.g_gc_roots_end); w_i32_lt_u(b); w_br_if(b, 0);
            w_end(b);
        w_end(b);
    }
    // All realm pointers, pending jobs and cached template objects are
    // Wasm globals. Do not retain obsolete stack frames or argument slots.
    for i in wm.globals.len {
        if i >= rt.g_global_obj || i == rt.g_realm || i == rt.g_module_active {
            w_global_get(b, i);
            if wm.globals[i].valtype == WT_I64 { w_i32_wrap_i64(b); }
            w_call(b, rt.fn_gc_mark);
        }
    }
    gc_keep_tables(b, rt);
    gc_base(b, rt); w_local_tee(b, GC_BASE); w_local_set(b, GC_MARK_BASE);
    if rt.gc_roots != 0 {
        w_global_get(b, rt.g_gc_floor);
        w_if(b, WT_VOID);
            // Every non-free block intersecting [heap_start, min(g_gc_floor, g_gc_end))
            // was already marked above; skip redundant fn_gc_mark calls below it.
            w_global_get(b, rt.g_gc_floor); w_global_get(b, rt.g_gc_end);
            w_global_get(b, rt.g_gc_floor); w_global_get(b, rt.g_gc_end); w_i32_lt_u(b);
            w_select(b); w_local_tee(b, 4);
            w_local_get(b, GC_MARK_BASE); w_i32_gt_u(b);
            w_if(b, WT_VOID); w_local_get(b, 4); w_local_set(b, GC_MARK_BASE); w_end(b);
        w_end(b);
    }
    w_global_get(b, rt.g_gc_end); w_local_get(b, GC_MARK_BASE); w_i32_sub(b); w_local_set(b, GC_LIMIT);
    if rt.g_gc_base >= 0 {
        // Old objects are roots for a minor collection. Scan their words
        // in address order, following only edges into the young suffix.
        w_i32_const(b, rt.heap_start); w_local_tee(b, 0); w_local_set(b, 2);
        w_loop(b, WT_VOID);
            gc_base(b, rt); w_local_set(b, 1);
            // Leave out texts: find the next one, up to which to scan.
            w_global_get(b, rt.g_gc_texts);
            w_if(b, WT_VOID);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 0); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 3); w_i32_const(b, 7); w_i32_and(b);
                    w_i32_const(b, GC_TEXT); w_i32_eq(b);
                    w_if(b, WT_VOID); w_local_get(b, 0); w_local_set(b, 1); w_br(b, 2); w_end(b);
                    w_local_get(b, 0); w_local_get(b, 3); w_i32_const(b, -8); w_i32_and(b); w_i32_add(b); w_local_set(b, 0);
                    w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
            // Most words of old objects are numbers or lead to other old
            // objects. Skip 32 bytes at a time while nothing is young.
            gc_scan_sparse(b, rt);
            gc_scan_words(b, rt);
            w_local_get(b, 1); gc_base(b, rt); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 0); w_i32_load(b, 0); w_i32_const(b, -8); w_i32_and(b); w_i32_add(b);
                w_local_tee(b, 0); w_local_set(b, 2);
                w_local_get(b, 0); gc_base(b, rt); w_i32_lt_u(b); w_br_if(b, 1);
            w_end(b);
        w_end(b);
    }
    if rt.tmp_arena > 0 {
        // Any live scratch-arena frames can hold GC-heap string/shape pointers.
        w_i32_const(b, rt.tmp_arena); w_local_set(b, 2);
        w_global_get(b, rt.g_tmp_ptr); w_local_set(b, 1);
        gc_scan_words(b, rt);
    }
    w_loop(b, WT_VOID);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_global_get(b, rt.g_gc_work); w_local_tee(b, 0); w_i32_const(b, 1); w_i32_eq(b); w_br_if(b, 1);
        w_local_get(b, 0); w_i32_load(b, 4); w_global_set(b, rt.g_gc_work);
        w_local_get(b, 0); gc_size(b, 0); w_i32_add(b); w_local_set(b, 1);
        w_local_get(b, 1); w_local_get(b, 5); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_local_get(b, 1); w_local_set(b, 5); w_end(b);
        gc_pin_region(b, rt, 2, 3);
        w_local_get(b, 0); w_i32_load(b, 0); w_i32_const(b, 7); w_i32_and(b); w_i32_const(b, GC_TEXT); w_i32_eq(b); w_br_if(b, 0);
        gc_trace_kind(b, rt);
        w_local_get(b, 3); w_i32_const(b, GC_WEAK_TABLE); w_i32_eq(b); w_br_if(b, 0);
        w_local_get(b, 3);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_const(b, GC_WEAK_COLLECTION); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 8); w_i32_store(b, 48);
                gc_add(b, 0, 8); w_local_set(b, 8);
            w_else(b);
                // GC_WEAK and GC_CELL are contiguous. Keep this flag
                // across all rounds of ephemeron processing.
                w_local_get(b, 3); w_i32_const(b, GC_WEAK); w_i32_sub(b);
                w_i32_const(b, GC_CELL - GC_WEAK); w_i32_le_u(b);
                w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, GC_HAS_WEAK_SLOTS); w_end(b);
            w_end(b);
        w_end(b);
        gc_add(b, 0, 8); w_local_set(b, 2);
        gc_is_weak(b, OK_WEAK_REF);
        w_local_get(b, 3); w_i32_const(b, GC_CELL); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 2); w_local_get(b, 0); w_i32_sub(b); w_local_set(b, 4);
                w_local_get(b, 3); w_i32_const(b, GC_WEAK); w_i32_eq(b);
                w_local_get(b, 4); w_i32_const(b, 40); w_i32_eq(b); w_i32_and(b);
                w_local_get(b, 3); w_i32_const(b, GC_CELL); w_i32_eq(b);
                w_local_get(b, 4); w_i32_const(b, 16); w_i32_eq(b);
                w_local_get(b, 4); w_i32_const(b, 32); w_i32_eq(b); w_i32_or(b); w_i32_and(b); w_i32_or(b);
                w_if(b, WT_VOID); gc_add(b, 2, 8); w_local_set(b, 2); w_br(b, 1); w_end(b);
                w_local_get(b, 2); w_i32_load(b, 0); gc_mark_candidate(b, rt);
                gc_add(b, 2, 4); w_local_set(b, 2); w_br(b, 0);
            w_end(b); w_end(b);
        w_else(b);
            // Every payload is a multiple of eight bytes. Either half
            // can hold a pointer, including one into a backing buffer.
            gc_scan_words(b, rt);
        w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    gc_ephemerons(b, rt, false);
    w_global_get(b, rt.g_gc_work); w_i32_const(b, 1); w_i32_ne(b); w_br_if(b, 0);
    w_end(b);
    gc_ephemerons(b, rt, true);
}

// Weak slots contain tagged JS values. Object and function pointers
// point to allocation starts. Symbols remain live in the symbol tables.
fn gc_clear_slot(b: u8[>..]&, offset: i64) {
    w_local_get(b, 0); w_i64_load(b, offset); w_local_set(b, GC_WORD);
    w_is_objlike_local(b, GC_WORD); w_if(b, WT_VOID);
        w_local_get(b, GC_WORD); w_i32_wrap_i64(b); w_i32_const(b, 4); w_i32_sub(b); w_i32_load(b, 0); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_store(b, offset); w_end(b);
    w_end(b);
}

fn gc_process_weak(b: u8[>..]&, rt: const RtPlan&) {
    // All mark bits must remain readable until weak processing ends.
    // Local 5 is the live high-water mark, 6 the registry list.
    w_i32_const(b, rt.heap_start); w_local_tee(b, 5); w_local_set(b, 0);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 0); w_global_get(b, rt.g_gc_end); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 0); gc_size(b, 0); w_i32_add(b); w_local_set(b, 1);
        w_local_get(b, 0); w_i32_load(b, 4); w_i32_const(b, 0); w_i32_ne(b);
        w_local_get(b, 0); w_i32_load(b, 0); w_i32_const(b, 7); w_i32_and(b); w_i32_const(b, GC_FREE); w_i32_ne(b);
        w_i32_and(b); w_if(b, WT_VOID);
            w_local_get(b, 1); w_local_set(b, 5);
            gc_trace_kind(b, rt);
            gc_is_weak(b, OK_WEAK_REF);
            w_if(b, WT_VOID); gc_clear_slot(b, 40); w_end(b);
            w_local_get(b, 3); w_i32_const(b, GC_CELL); w_i32_eq(b);
            w_if(b, WT_VOID); gc_clear_slot(b, 16); gc_clear_slot(b, 32); w_end(b);
            gc_is_weak(b, OK_REGISTRY);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 6); w_i32_store(b, 48);
                gc_add(b, 0, 8); w_local_set(b, 6);
            w_end(b);
        w_end(b);
        w_local_get(b, 1); w_local_set(b, 0); w_br(b, 0);
    w_end(b); w_end(b);
}

// A leftover run is still available for small allocations after
// another collection. Only free runs carry a nonzero marker at payload offset 0.
// A header combines the mark/next word (high) and tagged size (low).
// Accept any dead small block or small/coalesced GC_FREE block (even if +4 holds a next link).
fn gc_small_block(b: u8[>..]&, rt: const RtPlan&, ptr: i64) {
    if rt.gc_idx > 0 {
        // Runs are shared by all sizes: join every neighbour that is free.
        w_local_get(b, GC_WORD); w_i64_const(b, 32); w_i64_shr_u(b); w_i64_eqz(b);
        w_local_get(b, GC_WORD); w_i32_wrap_i64(b); w_i32_const(b, 7); w_i32_and(b); w_i32_const(b, GC_FREE); w_i32_eq(b);
        w_i32_or(b);
        return;
    }
    w_local_get(b, GC_WORD); w_i64_const(b, GC_BIN_MAX + 8); w_i64_lt_u(b);
    w_if(b, WT_I32); w_i32_const(b, 1);
    w_else(b);
        w_local_get(b, GC_WORD); w_i32_wrap_i64(b); w_i32_const(b, 7); w_i32_and(b);
        w_i32_const(b, GC_FREE); w_i32_eq(b);
        w_if(b, WT_I32);
            w_local_get(b, GC_WORD); w_i32_wrap_i64(b); w_i32_const(b, GC_BIN_MAX + 8); w_i32_lt_u(b);
            w_local_get(b, ptr); w_i32_load(b, 8); w_i32_const(b, 0); w_i32_ne(b); w_i32_or(b);
        w_else(b); w_i32_const(b, 0); w_end(b);
    w_end(b);
}

// Local 3 is the next whole block in a dead small run. Seek the next
// pinned region via the existing index. Resume at the block intersecting
// its boundary so a crossing block is still processed in full. The last
// live block pins its own group and bounds this scan.
fn gc_skip_regions(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 3); w_local_get(b, GC_LIMIT); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        if rt.gc_idx > 0 {
            w_global_get(b, rt.g_gc_fast_idx);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_i32_const(b, 12); w_i32_shr_u(b); w_local_set(b, 4);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 4); w_i32_load8_u(b, rt.gc_live_pins); w_br_if(b, 1);
                    gc_add(b, 4, 1); w_local_set(b, 4); w_br(b, 0);
                w_end(b); w_end(b);
                gc_add(b, 4, 1); w_i32_const(b, 12); w_i32_shl(b); w_local_set(b, GC_LIMIT);
                w_local_get(b, 4); w_i32_const(b, 6); w_i32_shl(b); w_i32_load(b, rt.gc_idx); w_local_tee(b, 2);
                w_local_get(b, 3); w_i32_gt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 2); w_local_tee(b, 3); w_local_get(b, 0); w_i32_sub(b); w_local_set(b, 1);
                w_end(b);
            w_else(b);
        }
        w_local_get(b, 3); w_local_get(b, GC_BASE); w_i32_sub(b);
        w_i32_const(b, 12); w_i32_shr_u(b); w_local_set(b, 4);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_global_get(b, rt.g_gc_end); w_local_get(b, 4); w_i32_const(b, 6); w_i32_shl(b); w_i32_add(b);
            w_i32_load(b, 0); w_local_tee(b, 2); w_i32_const(b, 1); w_i32_and(b); w_br_if(b, 1);
            gc_add(b, 4, 1); w_local_set(b, 4); w_br(b, 0);
        w_end(b); w_end(b);
        gc_add(b, 4, 1); w_i32_const(b, 12); w_i32_shl(b); w_local_get(b, GC_BASE); w_i32_add(b); w_local_set(b, GC_LIMIT);
        w_local_get(b, 2); w_i32_const(b, -8); w_i32_and(b); w_local_tee(b, 2);
        w_local_get(b, 3); w_i32_gt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_local_tee(b, 3); w_local_get(b, 0); w_i32_sub(b); w_local_set(b, 1);
        w_end(b);
        if rt.gc_idx > 0 { w_end(b); }
    w_end(b);
}

// Keep the dense prefix of the heap for the next few collections, at loop
// checkpoints too. Its remaining holes stay on the free lists: whatever moves
// in counts as old. Standalone programs extend the prefix past the survivors
// of these collections.
fn gc_keep_prefix(b: u8[>..]&, rt: const RtPlan&) {
    w_block(b, WT_VOID);
        w_global_get(b, rt.g_gc_minors);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_gc_minors); w_i32_const(b, 1); w_i32_sub(b); w_global_set(b, rt.g_gc_minors);
            if rt.gc_idx == 0 {
                // A buffer in use between two jobs may be garbage soon. Only
                // a full trace adds to the generation of a long-lived
                // instance. It is due once live data has grown by half.
                w_local_get(b, 5); w_i32_const(b, rt.heap_start); w_i32_sub(b);
                w_global_get(b, rt.g_gc_limit); w_i32_sub(b); w_i32_const(b, 1); w_i32_shr_u(b);
                w_global_get(b, rt.g_gc_full); w_i32_const(b, 1); w_i32_shr_u(b);
                w_global_get(b, rt.g_gc_full); w_i32_const(b, 2); w_i32_shr_u(b); w_i32_add(b);
                w_i32_const(b, GC_OLD_SLACK / 2); w_i32_add(b);
                w_i32_gt_u(b);
                w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_gc_minors); w_end(b);
                w_br(b, 1);
            }
        w_else(b);
            w_local_get(b, GC_HAS_WEAK_SLOTS); w_br_if(b, 1);
            if rt.gc_idx > 0 {
                // Tracing a small heap is cheaper than hiding its garbage.
                w_local_get(b, 5); w_i32_const(b, rt.heap_start + GC_OLD_LIMIT); w_i32_lt_u(b); w_br_if(b, 1);
            }
            // The sweep has added up the free bytes below the live end.
            w_local_get(b, 5); w_i32_const(b, rt.heap_start); w_i32_sub(b);
            w_global_get(b, rt.g_gc_limit); w_i32_sub(b); w_global_set(b, rt.g_gc_full);
            // A small prefix saves little work. A dead object in it could
            // still hold on to large buffers.
            w_local_get(b, GC_OLD_END);
            w_if(b, WT_VOID);
                w_local_get(b, GC_OLD_END); w_i32_const(b, rt.heap_start); w_i32_sub(b);
                w_global_get(b, rt.g_gc_full); w_i32_const(b, 1); w_i32_shr_u(b); w_i32_lt_u(b); w_br_if(b, 2);
            w_end(b);
            w_i32_const(b, GC_MINOR_LIMIT); w_global_set(b, rt.g_gc_minors);
        w_end(b);
        w_local_get(b, GC_OLD_END); w_local_get(b, 5); w_local_get(b, GC_OLD_END); w_select(b);
        w_global_set(b, rt.g_gc_base);
    w_end(b);
}

fn gc_sweep(b: u8[>..]&, rt: const RtPlan&) {
    // Return the unused suffix to the bump allocator. Rebuild the bins
    // from scratch, keeping large buffer allocations reusable.
    w_i32_const(b, rt.gc_bins); w_i32_const(b, 0); w_i32_const(b, GC_BIN_BYTES); w_memory_fill(b);
    w_i32_const(b, 0); w_global_set(b, rt.g_gc_limit);
    w_local_get(b, GC_BASE); w_local_set(b, 0);
    w_local_get(b, GC_BASE); w_local_set(b, GC_LIMIT);
    w_i32_const(b, 0); w_local_set(b, GC_OLD_END);
    w_local_get(b, 5); w_local_get(b, GC_BASE); w_i32_sub(b); w_i32_const(b, 3); w_i32_shr_u(b); w_local_set(b, GC_OLD_ROOM);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_i64_load(b, 0); w_local_tee(b, GC_WORD);
        w_i32_wrap_i64(b); w_i32_const(b, -8); w_i32_and(b); w_local_set(b, 1);
        w_local_get(b, GC_WORD); w_i64_const(b, 32); w_i64_shr_u(b); w_i64_eqz(b);
        w_local_get(b, GC_WORD); w_i32_wrap_i64(b); w_i32_const(b, 7); w_i32_and(b); w_i32_const(b, GC_FREE); w_i32_eq(b);
        w_i32_or(b);
        w_if(b, WT_VOID);
            gc_small_block(b, rt, 0); w_local_tee(b, 7);
            w_if(b, WT_VOID);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 0); w_local_get(b, 1); w_i32_add(b); w_local_tee(b, 3);
                    w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 1);
                    gc_skip_regions(b, rt);
                    w_local_get(b, 3); w_i64_load(b, 0); w_local_set(b, GC_WORD);
                    gc_small_block(b, rt, 3); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, GC_WORD); w_i32_wrap_i64(b); w_i32_const(b, -8); w_i32_and(b); w_local_set(b, 4);
                    w_local_get(b, 1); w_local_get(b, 4); w_i32_add(b); w_local_set(b, 1); w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
            w_global_get(b, rt.g_gc_limit); w_local_get(b, 1); w_i32_add(b); w_global_set(b, rt.g_gc_limit);
            // The first hole that exceeds the room ends the dense prefix.
            w_local_get(b, GC_OLD_END); w_i32_eqz(b);
            w_local_get(b, GC_OLD_ROOM); w_local_get(b, 1); w_i32_lt_u(b); w_i32_and(b);
            w_if(b, WT_VOID); w_local_get(b, 0); w_local_set(b, GC_OLD_END); w_end(b);
            w_local_get(b, GC_OLD_ROOM); w_local_get(b, 1); w_i32_sub(b); w_local_set(b, GC_OLD_ROOM);
            gc_release(b, rt, 0, 1, 2, 7);
        w_else(b);
            w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 4);
            // A single block with much of the heap is often a buffer in
            // use for a moment. It ends the prefix too.
            w_local_get(b, 1); w_i32_const(b, GC_OLD_SLACK); w_i32_gt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, GC_OLD_END); w_i32_eqz(b);
                w_local_get(b, 5); w_local_get(b, GC_BASE); w_i32_sub(b); w_i32_const(b, 3); w_i32_shr_u(b);
                w_local_get(b, 1); w_i32_lt_u(b); w_i32_and(b);
                w_if(b, WT_VOID); w_local_get(b, 0); w_local_set(b, GC_OLD_END); w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 0); w_local_get(b, 1); w_i32_add(b); w_local_set(b, 0); w_br(b, 0);
    w_end(b); w_end(b);
    gc_keep_prefix(b, rt);
    w_local_get(b, 5); w_global_set(b, rt.g_heap_ptr);
    w_local_get(b, 5); w_global_set(b, rt.g_gc_end);
    if rt.gc_idx == 0 && rt.g_heap_high >= 0 {
        w_global_get(b, rt.g_heap_high); w_local_get(b, 5); w_i32_gt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_i32_const(b, 0);
            w_global_get(b, rt.g_heap_high); w_local_get(b, 5); w_i32_sub(b);
            w_memory_fill(b);
            w_local_get(b, 5); w_global_set(b, rt.g_heap_high);
        w_end(b);
    }
}

fn gc_cleanup(b: u8[>..]&, rt: const RtPlan&) {
    // Detach one cell before each call. The cleanup function may remove
    // other registrations, so re-read the list after every callback.
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 6); w_i32_eqz(b); w_br_if(b, 1);
        gc_add(b, 6, 24); w_local_set(b, 0);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 1); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 1); w_i64_load(b, 8); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID); w_local_get(b, 1); w_local_set(b, 0); w_br(b, 1); w_end(b);
            w_local_get(b, 0); w_local_get(b, 1); w_i32_load(b, 0); w_i32_store(b, 0);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 7); w_local_get(b, 1); w_i64_load(b, 16); w_i64_store(b, 0);
            gc_add(b, 7, 8); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 6); w_i64_load(b, 32); w_i64_const(b, JS_UNDEF); w_local_get(b, 7);
            w_i32_const(b, 1); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call); w_drop(b);
            w_local_get(b, 7); w_global_set(b, rt.g_arg_sp); w_br(b, 2);
        w_end(b); w_end(b);
        w_local_get(b, 6); w_i32_load(b, 40); w_local_set(b, 0);
        w_local_get(b, 6); w_i32_const(b, 0); w_i32_store(b, 40);
        w_local_get(b, 0); w_local_set(b, 6); w_br(b, 0);
    w_end(b); w_end(b);
}

fn emit_gc_cleanup(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // param 0 = registry list head; i32 locals 1..7 so gc_cleanup uses 0, 1, 6, 7 identically.
    w_local_get(b, 0); w_local_set(b, 6);
    w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        gc_cleanup(b, rt);
        w_return(b);
    w_end(b); w_unreachable(b); w_end(b);
    w_i32_const(b, 0); w_global_set(b, rt.g_gc_running); w_throw(b, rt.tag_js_exn);
    wm_set_func_body(wm, rt.fn_gc_cleanup, 7, 0, 0, b[..]);
}

fn emit_gc(wm: WasmModule&, rt: const RtPlan&) {
    emit_gc_alloc(wm, rt);
    // Short blocks are not worth a second write of their header.
    var text: u8[>..] = [];
    w_local_get(text, 0); w_i32_const(text, GC_WIDE_TEXT); w_i32_lt_u(text);
    w_if(text, WT_VOID); w_local_get(text, 0); w_return_call(text, rt.fn_alloc); w_end(text);
    w_local_get(text, 0); w_call(text, rt.fn_alloc); w_local_set(text, 0);
    w_i32_const(text, 1); w_global_set(text, rt.g_gc_texts);
    w_gc_kind(text, 0, GC_TEXT); w_local_get(text, 0);
    wm_set_func_body(wm, rt.fn_alloc_text, 0, 0, 0, text[..]);
    emit_gc_mark(wm, rt);
    if rt.fn_gc_cleanup >= 0 { emit_gc_cleanup(wm, rt); }
    var b: u8[>..] = [];
    w_global_get(b, rt.g_trace_depth); w_i32_const(b, 0); w_i32_ne(b);
    w_global_get(b, rt.g_gc_floor); w_i32_eqz(b); w_i32_and(b);
    w_global_get(b, rt.g_gc_running); w_i32_or(b);
    w_if(b, WT_VOID); w_return(b); w_end(b);
    // A worker turn saves the host job queue and realm in Wasm locals.
    // Wait for the next host checkpoint before tracing.
    if rt.g_agent >= 0 { w_global_get(b, rt.g_agent); w_if(b, WT_VOID); w_return(b); w_end(b); }
    w_i32_const(b, 1); w_global_set(b, rt.g_gc_running);
    if rt.g_gc_count >= 0 {
        // Both partial and full collections restart the allocation budget.
        w_i32_const(b, -1); w_global_set(b, rt.g_gc_call_start);
        w_global_get(b, rt.g_gc_count); w_i64_const(b, 1); w_i64_add(b); w_global_set(b, rt.g_gc_count);
    }
    // Local 10 is still free here. Requests count only between jobs.
    w_global_get(b, rt.g_gc_requested); w_global_get(b, rt.g_gc_floor); w_i32_eqz(b); w_i32_and(b);
    w_local_set(b, GC_HAS_WEAK_SLOTS);
    // A partial collection never satisfies a full collection request.
    w_global_get(b, rt.g_gc_floor); w_i32_const(b, 0); w_i32_ne(b); w_global_set(b, rt.g_gc_requested);
    w_i32_const(b, 0); w_global_set(b, rt.g_utf16_string);
    w_i32_const(b, 0); w_global_set(b, rt.g_rx_text); w_i32_const(b, 0); w_global_set(b, rt.g_rx_view);
    // Clear weak descriptor and JSON key pointers before any allocation can be recycled.
    w_i32_const(b, rt.prop_cache); w_i32_const(b, 0); w_i32_const(b, PROP_CACHE_BYTES); w_memory_fill(b);
    w_i32_const(b, rt.read_cache); w_i32_const(b, 0); w_i32_const(b, ACCESS_CACHE_BYTES); w_memory_fill(b);
    if rt.fn_json_string >= 0 {
        w_i32_const(b, rt.json_keys); w_i32_const(b, 0); w_i32_const(b, JSON_KEY_CACHE_BYTES); w_memory_fill(b);
    }
    if rt.json_results != 0 {
        w_i32_const(b, rt.json_results); w_i32_const(b, 0); w_i32_const(b, JSON_RESULT_SLOTS * JSON_RESULT_SIZE); w_memory_fill(b);
    }
    if rt.json_shapes != 0 { w_i32_const(b, MEM_JSON_CURSOR); w_i32_const(b, 0); w_i32_store(b, 12); }
    if rt.ic_bytes > 0 {
        w_i32_const(b, rt.ic_base); w_i32_const(b, 0); w_i32_const(b, rt.ic_bytes); w_memory_fill(b);
    }
    if rt.push_site != 0 { w_i32_const(b, rt.push_site); w_i64_const(b, 0); w_i64_store(b, 0); }
    // Discard the weak cache before tracing or recycling heap addresses.
    w_cancel_batch(b, rt);
    w_publish_argument(b, rt);
    for cache in [rt.g_spare_record, rt.g_spare_arrow] {
        if cache >= 0 { w_i32_const(b, 0); w_global_set(b, cache); }
    }
    gc_flush_run(b, rt);
    if rt.gc_idx > 0 {
        w_global_get(b, rt.g_gc_idx_dirty); w_i32_eqz(b);
        w_global_get(b, rt.g_heap_ptr); w_i32_const(b, GC_IDX_SPAN); w_i32_le_u(b);
        w_i32_and(b); w_global_set(b, rt.g_gc_fast_idx);
    }
    // Reuse the old generation while a standalone heap spans less than twice
    // the bytes alive at the last full trace. This bounds hidden garbage. A
    // loop checkpoint needs everything below its floor to be old.
    w_global_get(b, rt.g_gc_minors); w_i32_const(b, 0); w_i32_ne(b);
    if rt.gc_idx > 0 {
        w_global_get(b, rt.g_heap_ptr); w_i32_const(b, rt.heap_start); w_i32_sub(b); w_i32_const(b, 1); w_i32_shr_u(b);
        w_global_get(b, rt.g_gc_full);
        w_i32_lt_u(b); w_i32_and(b);
    }
    w_global_get(b, rt.g_gc_base); w_global_get(b, rt.g_gc_floor); w_i32_ge_u(b); w_i32_and(b);
    w_local_get(b, GC_HAS_WEAK_SLOTS); w_i32_eqz(b); w_i32_and(b);
    w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 0); w_global_set(b, rt.g_gc_minors);
        w_i32_const(b, rt.heap_start); w_global_set(b, rt.g_gc_base);
        if rt.gc_idx > 0 {
            // Standalone loop checkpoints can treat [heap_start .. g_gc_floor) as a fixed old generation
            // once verified as an exact block boundary via rt.gc_idx.
            w_global_get(b, rt.g_gc_fast_idx);
            w_global_get(b, rt.g_gc_floor); w_i32_const(b, rt.heap_start); w_i32_gt_u(b); w_i32_and(b);
            w_global_get(b, rt.g_gc_floor); w_global_get(b, rt.g_heap_ptr); w_i32_lt_u(b); w_i32_and(b);
            w_global_get(b, rt.g_gc_floor); w_i32_const(b, rt.heap_start + GC_OLD_LIMIT); w_i32_le_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_gc_floor); w_local_tee(b, 1);
                w_i32_const(b, 8); w_i32_shr_u(b); w_i32_const(b, 2); w_i32_shl(b);
                w_i32_load(b, rt.gc_idx); w_local_set(b, 0);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 0); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 0); gc_size(b, 0); w_i32_add(b); w_local_set(b, 0); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 0); w_local_get(b, 1); w_i32_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 1); w_global_set(b, rt.g_gc_base); w_end(b);
            w_end(b);
        }
    w_end(b);
    w_i32_const(b, 0); w_local_set(b, GC_HAS_WEAK_SLOTS);
    if rt.gc_idx > 0 {
        w_global_get(b, rt.g_gc_fast_idx);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_heap_ptr); w_local_tee(b, 3); w_global_set(b, rt.g_gc_end);
            gc_base(b, rt); w_local_set(b, 5);
            // Zero only the live-region pin bytes spanning [g_gc_base .. g_gc_end).
            w_local_get(b, 5); w_i32_const(b, 12); w_i32_shr_u(b); w_local_set(b, 0);
            w_local_get(b, 3); w_i32_const(b, 4095); w_i32_add(b); w_i32_const(b, 12); w_i32_shr_u(b); w_local_set(b, 1);
            w_local_get(b, 1); w_local_get(b, 0); w_i32_gt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_i32_const(b, rt.gc_live_pins); w_i32_add(b);
                w_i32_const(b, 0);
                w_local_get(b, 1); w_local_get(b, 0); w_i32_sub(b);
                w_memory_fill(b);
            w_end(b);
            w_i32_const(b, 1); w_global_set(b, rt.g_gc_work);
            gc_keep_cached(b, rt);
        w_else(b);
            gc_index(b, rt);
        w_end(b);
    } else {
        gc_index(b, rt);
    }
    gc_trace(b, wm, rt);
    // Loop checkpoints already traced weak edges strongly. Skip the
    // heap walk if no reachable block needs clearing or finalization.
    w_global_get(b, rt.g_gc_floor); w_i32_eqz(b); w_local_get(b, GC_HAS_WEAK_SLOTS); w_i32_and(b);
    w_if(b, WT_VOID); gc_process_weak(b, rt); w_end(b);
    gc_sweep(b, rt);
    w_i32_const(b, 0); w_global_set(b, rt.g_gc_reused);
    if rt.g_gc_live >= 0 {
        // The sweep left the free bytes below the heap end in the limit.
        w_global_get(b, rt.g_gc_end); w_i32_const(b, rt.heap_start); w_i32_sub(b); w_global_get(b, rt.g_gc_limit); w_i32_sub(b);
        w_global_set(b, rt.g_gc_live);
    }
    w_gc_update_limit(b, rt, 0, 1);
    if rt.g_gc_trip >= 0 { w_i32_const(b, -1); w_global_set(b, rt.g_gc_trip); }
    // Keep fn_gc_collect free of try_table so x64 AOT keeps full virtual-stack register allocation.
    if rt.fn_gc_cleanup >= 0 {
        w_local_get(b, 6);
        w_if(b, WT_VOID);
            w_local_get(b, 6); w_call(b, rt.fn_gc_cleanup);
        w_end(b);
        w_i32_const(b, 0); w_global_set(b, rt.g_gc_running);
    } else {
        w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
            gc_cleanup(b, rt);
            w_i32_const(b, 0); w_global_set(b, rt.g_gc_running);
            w_return(b);
        w_end(b); w_unreachable(b); w_end(b);
        w_i32_const(b, 0); w_global_set(b, rt.g_gc_running); w_throw(b, rt.tag_js_exn);
    }
    wm_set_func_body(wm, rt.fn_gc_collect, GC_WORD, 2, 0, b[..]);
}
