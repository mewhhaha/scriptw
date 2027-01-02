// Shared NaN-boxed JSVal ABI, heap object layout, builtin IDs, and Wasm runtime index plan.
import std;
import model;
import ir;
import wasm_enc;

// NaN-boxed 64-bit JSVal constants (IEEE 754 f64 when unsigned < TAG_PRIM).
const CANON_NAN: i64 = 9221120237041090560;     // 0x7FF8_0000_0000_0000
const TAG_MASK: i64 = -281474976710656;         // 0xFFFF_0000_0000_0000
const TAG_PRIM: i64 = -2251799813685248;        // 0xFFF8_0000_0000_0000
const JS_UNDEF: i64 = -2251799813685248;        // TAG_PRIM | 0
const JS_NULL: i64 = -2251799813685247;         // TAG_PRIM | 1
const JS_FALSE: i64 = -2251799813685246;        // TAG_PRIM | 2
const JS_TRUE: i64 = -2251799813685245;         // TAG_PRIM | 3
const JS_TDZ: i64 = -2251799813685244;          // TAG_PRIM | 4
const JS_HOLE: i64 = -2251799813685243;         // TAG_PRIM | 5
const TAG_STR: i64 = -1970324836974592;         // 0xFFF9_0000_0000_0000
const TAG_OBJ: i64 = -1688849860263936;         // 0xFFFA_0000_0000_0000
const TAG_ARR: i64 = -1407374883553280;         // 0xFFFB_0000_0000_0000
const TAG_FN: i64 = -1125899906842624;          // 0xFFFC_0000_0000_0000
const TAG_SYM: i64 = -844424930131968;          // 0xFFFD_0000_0000_0000
const TAG_BIG: i64 = -562949953421312;          // 0xFFFE_0000_0000_0000
const TAG_ROW: i64 = -281474976710656;          // 0xFFFF_0000_0000_0000 (internal 2D static const-table row pointer)

// Object kinds stored at header offset 0.
const OK_ORD: i64 = 0;
const OK_ARR: i64 = 1;
const OK_FN: i64 = 2;
const OK_ERR: i64 = 3;
const OK_MAP: i64 = 4;
const OK_SET: i64 = 5;
const OK_REGEXP: i64 = 6;
const OK_ZONED: i64 = 30;
const OK_DURATION: i64 = 31;
const OK_PLAIN_DATE: i64 = 32;
const OK_PLAIN_DATETIME: i64 = 33;
const OK_PLAIN_TIME: i64 = 34;
const OK_MONTH_DAY: i64 = 35;
const OK_YEAR_MONTH: i64 = 36;
const OK_INSTANT: i64 = 29;
const OK_DATE: i64 = 7;
const OK_PROMISE: i64 = 8;
const OK_ABUF: i64 = 9;
const OK_TARR: i64 = 10;
const OK_PRIM_WRAP: i64 = 11;
const OK_ARGS: i64 = 12;
const OK_PROXY: i64 = 13;
// Generators use the ordinary object header. At +24 state, +28 frame,
// +32 resume kind (next=0, return=1, throw=2), +40 incoming JS value.
// Frame: +0 continuation, +4 function pointer, +8 this, +16 argc,
// +20 copied argv, +24 saved locals followed by pending operand values.
const OK_GENERATOR: i64 = 17;
const OK_MAP_ITER: i64 = 18;
const OK_SET_ITER: i64 = 19;
const OK_STRING_ITER: i64 = 20;
const OK_WEAK_MAP: i64 = 21;
const OK_WEAK_SET: i64 = 22;
const OK_ASYNC_GENERATOR: i64 = 23;
const OK_ASYNC_TASK: i64 = 24;
const OK_ASYNC_FROM_SYNC: i64 = 25;
const OK_ITER_WRAP: i64 = 27;
const OK_ITER_HELPER: i64 = 28;
const GC_WEAK: i64 = 1; // WeakRef, or a registry to clean up
const GC_CELL: i64 = 2;
const GC_TEXT: i64 = 3; // bytes without addresses, never traced
const GC_FREE: i64 = 4;
const GC_CACHED: i64 = 5;
const GC_WEAK_TABLE: i64 = 6;
const GC_WEAK_COLLECTION: i64 = 7;
// Bytes that loops may allocate between collections: twice the live bytes
// within these bounds, so a small program keeps to a small part of memory,
// and at least half the span of a larger heap. Jobs wait for twice as many
// bytes, up to GC_JOB_MAX.
const GC_LOOP_MIN: i64 = 1048576;
const GC_LOOP_MAX: i64 = 4194304;
const GC_JOB_MAX: i64 = 8388608;
// String header word at +4 holds compile-time / verified property flags (0 = unknown).
// Marks above the pointer of a string that only its cell refers to, so `+=`
// may write behind it. They never leave the cell.
const STR_OWNED: i64 = 1 << 32;
const STR_LENT: i64 = 2 << 32;
// `new Array(n)` sets up to this many holes. Longer arrays start out empty
// and only know their length.
const DENSE_LENGTH_MAX: i64 = 4194304;
const STR_FLAG_ASCII: i64 = 1;
const STR_FLAG_JSON_CLEAN: i64 = 2;
const STR_FLAG_UTF16_LEN: i64 = 4; // bits 3..31 pack exact unsigned UTF-16 length (< 2^29)

const GC_BIN_MAX: i64 = 1024;
const GC_IDX_SPAN: i64 = 33554432;
const GC_IDX_BUCKETS: i64 = GC_IDX_SPAN >> 8;
const GC_PIN_BYTES: i64 = GC_IDX_SPAN >> 12;
const TLAB_BYTES: i64 = 32768;
// Cached blocks beyond this number make every later collection walk the heap.
const GC_CACHED_MAX: i64 = 255;
// Exact sizes through 1024 bytes, then 64 classes per binary magnitude.
const GC_LARGE_BASE: i64 = GC_BIN_MAX / 2 + 4;
const GC_BIN_BITS: i64 = 6;
const GC_BIN_BYTES: i64 = GC_LARGE_BASE + 22 * (4 << GC_BIN_BITS);
const PROP_CACHE_BITS: i64 = 8;
const PROP_CACHE_SLOT: i64 = 24;
const PROP_CACHE_BYTES: i64 = (1 << PROP_CACHE_BITS) * PROP_CACHE_SLOT;
// Whole named reads: {layout i64 @0, prototype @8, name @12, epoch @16,
// kind @20, result @24}. See w_read_cache.
const READ_CACHE_BITS: i64 = 9;
const READ_CACHE_SLOT: i64 = 32;
const READ_CACHE_BYTES: i64 = (1 << READ_CACHE_BITS) * READ_CACHE_SLOT;
// Writes that missed at their site: the site's entry, then the name @24.
// Follows the read cache, and is cleared with it. See emit_set_cache.
const SET_CACHE_BITS: i64 = 8;
const SET_CACHE_SLOT: i64 = 32;
const SET_CACHE_BYTES: i64 = (1 << SET_CACHE_BITS) * SET_CACHE_SLOT;
// Follows the two caches: {epoch @0, property entries @4 and @8, their
// functions i64 @16 and @24} while arrays iterate as usual. See fn_array_source.
const ARRAY_PROTOCOL: i64 = READ_CACHE_BYTES + SET_CACHE_BYTES;
// Shape @0, prototype @4 and its entry count @8, see emit_assign_record.
const ASSIGN_CACHE: i64 = ARRAY_PROTOCOL + 32;
const ACCESS_CACHE_BYTES: i64 = ASSIGN_CACHE + 16;
const RX_LITERAL_BYTES: i64 = 8;
const RX_OBJECT_BYTES: i64 = 56;
const RX_CACHE_ENTRY: i64 = 12;  // source pointer, flags, compiled program
const RX_CACHE_SLOTS: i64 = 256; // in pairs that share a hash
const RX_CACHE_BYTES: i64 = RX_CACHE_SLOTS * RX_CACHE_ENTRY;
// Weak JSON entries contain the shape hint address, result pointer and
// two raw JS values. A direct-mapped table needs a power of two slots.
const JSON_RESULT_BITS: i64 = 5;
const JSON_RESULT_SLOTS: i64 = 1 << JSON_RESULT_BITS;
const JSON_RESULT_SIZE: i64 = 24;
const JSON_SHAPE_BUCKETS: i64 = 32;
const JSON_SHAPE_BYTES: i64 = JSON_SHAPE_BUCKETS * 16;
const JSON_SHAPE_MRU_TOP: i64 = JSON_SHAPE_BYTES;
const JSON_SHAPE_MRU_ELEM: i64 = JSON_SHAPE_BYTES + 4;
const JSON_SHAPE_TOTAL: i64 = JSON_SHAPE_BYTES + 8;
const IC_ENTRY_SIZE: i64 = 16;
const JSON_SCRATCH_BYTES: i64 = 16384;
const STR_SCRATCH_BYTES: i64 = 32768;
const TMP_ARENA_BYTES: i64 = 65536;
const JOIN_STACK_MAX: i64 = 768;
const OK_SHADOW_REALM: i64 = 55;
const OK_REGISTRY: i64 = 54;
const OK_WEAK_REF: i64 = 26;
// An ordinary record carries a key snapshot at +24 while this bit is
// set. Literals share a static snapshot. A first extension can replace
// it with a private heap snapshot. Both use the same field order.
// A cached lookup passed through this object. See rt_shape.goose.
const OF_PASS: i64 = 1048576; // a constructor that only hands its arguments to the parent class
const OF_VIEW_PROTO: i64 = 524288; // Int8Array.prototype and the like
const LAZY_FN_BIT: i64 = 18;
const OF_LAZY_FN: i64 = 1 << LAZY_FN_BIT;
const OF_CHAIN: i64 = 131072;
const OF_INTRINSIC: i64 = 65536;
const OF_RECORD: i64 = 32768;
const OF_EVAL_ENV: i64 = 16384;
const OF_DERIVED: i64 = 8192;
const OF_GENERATOR: i64 = 2048;
const GEN_START: i64 = 0;
const GEN_EXECUTING: i64 = 1;
const GEN_SUSPENDED: i64 = 2;
const GEN_COMPLETED: i64 = 3;
const GEN_FORWARD: i64 = 4;
const GEN_AWAIT: i64 = 5;
const BI_GEN_NEXT: i64 = 328;
const BI_GEN_RETURN: i64 = 329;
const BI_GEN_THROW: i64 = 330;
const BI_THROW_TYPE_ERROR: i64 = 331;
const BI_MAP_ITER_NEXT: i64 = 332;
const BI_SET_ITER_NEXT: i64 = 333;
const BI_STR_ITER: i64 = 334;
const BI_STR_ITER_NEXT: i64 = 335;
const BI_SET_ENTRIES: i64 = 336;
const BI_WEAK_MAP_CTOR: i64 = 337;
const BI_WEAK_SET_CTOR: i64 = 338;
const BI_WEAK_MAP_GET: i64 = 339;
const BI_WEAK_MAP_SET: i64 = 340;
const BI_WEAK_MAP_HAS: i64 = 341;
const BI_WEAK_MAP_DELETE: i64 = 342;
const BI_WEAK_SET_ADD: i64 = 343;
const BI_WEAK_SET_HAS: i64 = 344;
const BI_WEAK_SET_DELETE: i64 = 345;
const BI_MAP_SIZE: i64 = 346;
const BI_SET_SIZE: i64 = 347;
const BI_MAP_INSERT: i64 = 348;
const BI_MAP_COMPUTE: i64 = 349;
const BI_WEAK_MAP_INSERT: i64 = 350;
const BI_WEAK_MAP_COMPUTE: i64 = 351;
const BI_SET_UNION: i64 = 352;
const BI_SET_DIFFERENCE: i64 = 353;
const BI_SET_SYMMETRIC: i64 = 354;
const BI_SET_INTERSECTION: i64 = 355;
const BI_SET_SUBSET: i64 = 356;
const BI_SET_SUPERSET: i64 = 357;
const BI_SET_DISJOINT: i64 = 358;
const BI_OBJ_GROUP: i64 = 359;
const BI_MAP_GROUP: i64 = 360;
const BI_ASYNC_GEN_NEXT: i64 = 361;
const BI_ASYNC_GEN_RETURN: i64 = 362;
const BI_ASYNC_GEN_THROW: i64 = 363;
const BI_ASYNC_GEN_RESUME: i64 = 364;
const BI_ASYNC_START: i64 = 365;
const BI_PROMISE_THENABLE: i64 = 366;
const BI_SYNC_NEXT: i64 = 367;
const BI_SYNC_RETURN: i64 = 368;
const BI_SYNC_THROW: i64 = 369;
const BI_ASYNC_VALUE: i64 = 370;
const BI_ASYNC_DONE: i64 = 371;
const BI_ASYNC_CLOSE: i64 = 372;
const OK_ARRAY_ITER: i64 = 16;
// A private batch uses a sentinel with count at +24 and tail at +28.
// The sentinel and each ordinary literal have a free word at +40.
// This link is traced by the collector and never stores a JS property.
const OK_BATCH: i64 = 56;
const BATCH_LINK: i64 = 40;
const OK_DVIEW: i64 = 15;
const OK_RAW_JSON: i64 = 14;

// Object flags stored at header offset 20.
const OF_SHARED: i64 = 512;
const OF_IMMUTABLE: i64 = 1024;
const OF_DETACHED: i64 = 128;
const OF_RESIZABLE: i64 = 256;
const OF_LENGTH_LOCKED: i64 = 4096;
const OF_FROZEN: i64 = 1;
const OF_SEALED: i64 = 2;
const OF_NO_EXT: i64 = 4;
const OF_BOUND: i64 = 16;
const OF_NO_CTOR: i64 = 32;
const OF_PROXY_REVOKED: i64 = 64;

// A property entry is 24 bytes: key +0, value or getter +8, flags +16.
// The word at +20 is the setter of an accessor (zero when absent), or the
// parameter cell of a mapped argument property (PDF_MAPPED). The mapping
// lasts until deletion, accessor conversion or loss of writability.
const PROP_FLAGS: i64 = 16;
const PROP_SETTER: i64 = 20;
const PROP_ARG_CELL: i64 = 20;
// At 32 slots, append an open-addressed index after the ordered entries.
// Two four-byte buckets per slot keep the load factor at or below 1/2.
const PROP_INDEX_MIN: i64 = 16;
const PROP_ENTRY_SIZE: i64 = 24;
// OF_RECORD points at a key snapshot via +24. Literals share static
// snapshots. Parsed objects store theirs after the inline values in
// the same allocation. The count at +12 tracks initialized fields.
// Full descriptors replace the values when the property table is needed.
const RECORD_VALUE_OFFSET: i64 = 48;
const PDF_WRITABLE: i64 = 1;
const PDF_ENUM: i64 = 2;
const PDF_CONFIG: i64 = 4;
const PDF_ACCESSOR: i64 = 8;
const PDF_PRIVATE_METHOD: i64 = 32;
// Part of the key of a private method, next to PRIVATE_KEY.
const PRIVATE_METHOD: i64 = 1 << 33;
const PDF_DELETED: i64 = 16;
const PDF_CALLER: i64 = 64;
const PDF_ARGUMENTS: i64 = 128;
const PDF_INTRINSIC: i64 = 256;
// The value holds a method record and its realm until the first lookup.
const PDF_LAZY: i64 = 512;
// The entry shares the cell at PROP_ARG_CELL with a variable.
const PDF_MAPPED: i64 = 1024;
const ACTIVE_FRAME_SIZE: i64 = 48;
const PDF_DEFAULT: i64 = 7; // writable | enumerable | configurable

// TypedArray element kinds (aux1).
const TAK_I8: i64 = 1;
const TAK_U8: i64 = 2;
const TAK_U8C: i64 = 3;
const TAK_I16: i64 = 4;
const TAK_U16: i64 = 5;
const TAK_I32: i64 = 6;
const TAK_U32: i64 = 7;
const TAK_F32: i64 = 8;
const TAK_F64: i64 = 9;
const TAK_BIG_I64: i64 = 10;
const TAK_BIG_U64: i64 = 11;
const TAK_F16: i64 = 12;
const TAK_COUNT: i64 = 12;

// Fixed linear memory scratch layout (0..1024).
const MEM_IOV_PTR: i64 = 0;         // iovec { ptr: i32, len: i32 }
const MEM_IOV_LEN: i64 = 4;
const MEM_NWRITTEN: i64 = 8;
const MEM_CLOCK_OUT: i64 = 16;      // u64 nanoseconds
const MEM_NUM_BUF: i64 = 64;        // 128-byte dtoa/formatting scratch
const MEM_TMP_BUF: i64 = 256;       // 256-byte general scratch
const MEM_JSON_CURSOR: i64 = 512;   // 24-byte JSON.parse / JSON.rawJSON cursor
const MEM_JSON_TABLE: i64 = 536;    // size of the last dictionary in a JSON text
const MEM_DATA_START: i64 = 1024;   // start of static string data

// Weak pointers to immutable JSON keys. Records with the same keys, or
// tables indexed by the same names, then share their strings.
const JSON_KEY_CACHE_BITS: i64 = 10;
const JSON_KEY_CACHE_BYTES: i64 = 4 << JSON_KEY_CACHE_BITS;

// Well-known symbol IDs.
const SYM_HAS_INSTANCE: i64 = 5;
const SYM_CONCAT_SPREAD: i64 = 6;
const SYM_UNSCOPABLES: i64 = 13;
const SYM_SPECIES: i64 = 11;
const SYM_ITERATOR: i64 = 1;
const SYM_ASYNC_ITERATOR: i64 = 4;
const SYM_TO_PRIMITIVE: i64 = 2;
const SYM_TO_STRING_TAG: i64 = 3;

// Builtin function IDs dispatched by rt_call_builtin.
const BI_PRINT: i64 = 1;
const BI_PARSE_INT: i64 = 2;
const BI_PARSE_FLOAT: i64 = 3;
const BI_IS_NAN: i64 = 4;
const BI_IS_FINITE: i64 = 5;
const BI_STR_LOCALE_LOWER: i64 = 948;
const BI_STR_LOCALE_UPPER: i64 = 949;
const BI_ERR_IS_ERROR: i64 = 952;
const BI_ERR_STACK_GET: i64 = 953;
const BI_ERR_STACK_SET: i64 = 954;
const BI_SUPPRESSED_ERROR: i64 = 955;
const BI_STR_NORMALIZE: i64 = 950;
const BI_STR_LOCALE_COMPARE: i64 = 951;
const BI_STR_RAW: i64 = 945;
const BI_STR_IS_WELL: i64 = 946;
const BI_STR_TO_WELL: i64 = 947;
const BI_STR_SUBSTR: i64 = 930;
const BI_STR_HTML: i64 = 931; // 13 Annex B methods
const BI_ENCODE_URI: i64 = 926;
const BI_DECODE_URI: i64 = 927;
const BI_ESCAPE: i64 = 928;
const BI_UNESCAPE: i64 = 929;
const BI_ENCODE_URI_COMP: i64 = 6;
const BI_DECODE_URI_COMP: i64 = 7;
const BI_EVAL: i64 = 1121;
const BI_DECORATE: i64 = 1122;
const BI_RUN_EXTRAS: i64 = 1123;
const BI_RUN_TRANSFORMS: i64 = 1124;
const BI_ADD_INITIALIZER: i64 = 1125;
const BI_ACCESS_HAS: i64 = 1126;
const BI_ACCESS_GET: i64 = 1127;
const BI_ACCESS_SET: i64 = 1128;
const BI_UNSUPPORTED_EVAL: i64 = 8;
const BI_SOURCE_FUNCTION: i64 = 1135;
const BI_SOURCE_ASYNC: i64 = 1136;
const BI_SOURCE_GENERATOR: i64 = 1137;
const BI_SOURCE_ASYNC_GENERATOR: i64 = 1138;
// Object
const BI_OBJ_CTOR: i64 = 10;
const BI_OBJ_KEYS: i64 = 11;
const BI_OBJ_VALUES: i64 = 12;
const BI_OBJ_ENTRIES: i64 = 13;
const BI_OBJ_ASSIGN: i64 = 14;
const BI_OBJ_CREATE: i64 = 15;
const BI_OBJ_DEFINE_PROP: i64 = 16;
const BI_OBJ_GET_OWN_DESC: i64 = 17;
const BI_OBJ_GET_OWN_NAMES: i64 = 18;
const BI_OBJ_GET_PROTO: i64 = 19;
const BI_OBJ_SET_PROTO: i64 = 20;
const BI_OBJ_HAS_OWN: i64 = 21;
const BI_OBJ_FREEZE: i64 = 22;
const BI_OBJ_IS: i64 = 23;
const BI_OBJ_FROM_ENTRIES: i64 = 24;
const BI_OBJ_PROTO_HAS_OWN: i64 = 25;
const BI_OBJ_PROTO_TO_STRING: i64 = 26;
const BI_OBJ_PROTO_VALUE_OF: i64 = 27;
const BI_OBJ_DEFINE_PROPS: i64 = 28;
const BI_OBJ_GET_OWN_DESCS: i64 = 29;
const BI_OBJ_GET_OWN_SYMS: i64 = 61;
const BI_OBJ_SEAL: i64 = 62;
const BI_OBJ_IS_SEALED: i64 = 63;
const BI_OBJ_IS_FROZEN: i64 = 64;
const BI_OBJ_PREVENT_EXT: i64 = 65;
const BI_OBJ_IS_EXTENSIBLE: i64 = 66;
const BI_OBJ_PROTO_IS_PROTO_OF: i64 = 67;
const BI_OBJ_PROTO_PROP_ENUM: i64 = 68;
// Array
const BI_ARR_CTOR: i64 = 30;
const BI_ARR_IS_ARRAY: i64 = 31;
const BI_ARR_FROM: i64 = 32;
const BI_ARR_OF: i64 = 33;
const BI_ARR_PUSH: i64 = 34;
const BI_ARR_POP: i64 = 35;
const BI_ARR_SHIFT: i64 = 36;
const BI_ARR_UNSHIFT: i64 = 37;
const BI_ARR_SLICE: i64 = 38;
const BI_ARR_SPLICE: i64 = 39;
const BI_ARR_CONCAT: i64 = 40;
const BI_ARR_JOIN: i64 = 41;
const BI_ARR_INDEX_OF: i64 = 42;
const BI_ARR_LAST_INDEX_OF: i64 = 43;
const BI_ARR_INCLUDES: i64 = 44;
const BI_ARR_REVERSE: i64 = 45;
const BI_ARR_SORT: i64 = 46;
const BI_ARR_FILL: i64 = 47;
const BI_ARR_MAP: i64 = 48;
const BI_ARR_FILTER: i64 = 49;
const BI_ARR_REDUCE: i64 = 50;
const BI_ARR_REDUCE_RIGHT: i64 = 51;
const BI_ARR_FOR_EACH: i64 = 52;
const BI_ARR_FIND: i64 = 53;
const BI_ARR_FIND_INDEX: i64 = 54;
const BI_ARR_SOME: i64 = 55;
const BI_ARR_EVERY: i64 = 56;
const BI_ARR_FLAT: i64 = 57;
const BI_ARR_FLAT_MAP: i64 = 58;
const BI_ARR_AT: i64 = 59;
const BI_ARR_FIND_LAST: i64 = 428;
const BI_ARR_FIND_LAST_INDEX: i64 = 429;
const BI_ARR_COPY_WITHIN: i64 = 430;
const BI_ARR_WITH: i64 = 431;
const BI_ARR_TO_REVERSED: i64 = 432;
const BI_ARR_TO_SPLICED: i64 = 433;
const BI_ARR_TO_SORTED: i64 = 434;
const BI_ARR_TO_STRING: i64 = 60;
// String
const BI_STR_CTOR: i64 = 70;
const BI_STR_FROM_CHAR_CODE: i64 = 71;
const BI_STR_FROM_CODE_POINT: i64 = 72;
const BI_STR_CODE_POINT_AT: i64 = 248;
const BI_STR_CHAR_AT: i64 = 73;
const BI_STR_CHAR_CODE_AT: i64 = 74;
const BI_STR_SLICE: i64 = 75;
const BI_STR_SUBSTRING: i64 = 76;
const BI_STR_INDEX_OF: i64 = 77;
const BI_STR_LAST_INDEX_OF: i64 = 78;
const BI_STR_INCLUDES: i64 = 79;
const BI_STR_STARTS_WITH: i64 = 80;
const BI_STR_ENDS_WITH: i64 = 81;
const BI_STR_SPLIT: i64 = 82;
const BI_STR_TRIM: i64 = 83;
const BI_STR_TRIM_START: i64 = 84;
const BI_STR_TRIM_END: i64 = 85;
const BI_STR_TO_LOWER: i64 = 86;
const BI_STR_TO_UPPER: i64 = 87;
const BI_STR_REPEAT: i64 = 88;
const BI_STR_PAD_START: i64 = 89;
const BI_STR_PAD_END: i64 = 90;
const BI_STR_REPLACE: i64 = 91;
const BI_STR_REPLACE_ALL: i64 = 92;
const BI_STR_MATCH: i64 = 93;
const BI_STR_SEARCH: i64 = 94;
const BI_STR_AT: i64 = 95;
const BI_STR_CONCAT: i64 = 96;
// Number & Boolean & Function & Error
const BI_NUM_CTOR: i64 = 100;
const BI_NUM_IS_NAN: i64 = 101;
const BI_NUM_IS_FINITE: i64 = 102;
const BI_NUM_IS_INTEGER: i64 = 103;
const BI_NUM_IS_SAFE_INT: i64 = 104;
const BI_NUM_TO_STRING: i64 = 105;
const BI_NUM_TO_FIXED: i64 = 106;
const BI_NUM_TO_PRECISION: i64 = 107;
const BI_NUM_TO_EXPONENTIAL: i64 = 109;
const BI_BOOL_VALUE: i64 = 257;
const BI_BOOL_STRING: i64 = 258;
const BI_NUM_VALUE: i64 = 259;
const BI_BOOL_CTOR: i64 = 108;
const BI_FN_CALL: i64 = 110;
const BI_FN_APPLY: i64 = 111;
const BI_FN_BIND: i64 = 112;
const BI_FN_PROTO: i64 = 925;
const BI_FN_TO_STRING: i64 = 113;
const BI_ERR_CTOR: i64 = 115;
const BI_TYPE_ERR_CTOR: i64 = 116;
const BI_REF_ERR_CTOR: i64 = 117;
const BI_RANGE_ERR_CTOR: i64 = 118;
const BI_SYNTAX_ERR_CTOR: i64 = 119;
const BI_URI_ERR_CTOR: i64 = 120;
const BI_EVAL_ERR_CTOR: i64 = 121;
const BI_ERR_TO_STRING: i64 = 122;
// Math
const BI_MATH_ABS: i64 = 130;
const BI_MATH_FLOOR: i64 = 131;
const BI_MATH_CEIL: i64 = 132;
const BI_MATH_ROUND: i64 = 133;
const BI_MATH_TRUNC: i64 = 134;
const BI_MATH_SQRT: i64 = 135;
const BI_MATH_POW: i64 = 136;
const BI_MATH_MIN: i64 = 137;
const BI_MATH_MAX: i64 = 138;
const BI_MATH_SIGN: i64 = 139;
const BI_MATH_CLZ32: i64 = 140;
const BI_MATH_IMUL: i64 = 141;
const BI_MATH_FROUND: i64 = 142;
const BI_MATH_SIN: i64 = 143;
const BI_MATH_COS: i64 = 144;
const BI_MATH_TAN: i64 = 145;
const BI_MATH_EXP: i64 = 146;
const BI_MATH_LOG: i64 = 147;
const BI_MATH_LOG2: i64 = 148;
const BI_MATH_LOG10: i64 = 149;
const BI_MATH_ATAN: i64 = 150;
const BI_MATH_ATAN2: i64 = 151;
const BI_MATH_ASIN: i64 = 152;
const BI_MATH_ACOS: i64 = 153;
const BI_MATH_CBRT: i64 = 154;
const BI_MATH_HYPOT: i64 = 155;
const BI_MATH_RANDOM: i64 = 156;
// JSON, Map, Set, Symbol, BigInt, RegExp, Promise, Date, TypedArray
const BI_JSON_STRINGIFY: i64 = 160;
const BI_JSON_PARSE: i64 = 161;
const BI_JSON_RAW: i64 = 162;
const BI_JSON_IS_RAW: i64 = 163;
const BI_MAP_CTOR: i64 = 165;
const BI_MAP_GET: i64 = 166;
const BI_MAP_SET: i64 = 167;
const BI_MAP_HAS: i64 = 168;
const BI_MAP_DELETE: i64 = 169;
const BI_MAP_CLEAR: i64 = 170;
const BI_MAP_FOR_EACH: i64 = 171;
const BI_MAP_ENTRIES: i64 = 172;
const BI_MAP_KEYS: i64 = 173;
const BI_MAP_VALUES: i64 = 174;
const BI_SET_CTOR: i64 = 175;
const BI_SET_ADD: i64 = 176;
const BI_SET_HAS: i64 = 177;
const BI_SET_DELETE: i64 = 178;
const BI_SET_CLEAR: i64 = 179;
const BI_SET_FOR_EACH: i64 = 180;
const BI_SET_VALUES: i64 = 181;
const BI_SPECIES: i64 = 264;
const BI_SYM_KEY_FOR: i64 = 260;
const BI_SYM_VALUE: i64 = 261;
const BI_SYM_STRING: i64 = 262;
const BI_SYM_DESC: i64 = 263;
const BI_SYM_CTOR: i64 = 185;
const BI_SYM_FOR: i64 = 186;
const BI_BIGINT_AS_INT: i64 = 250;
const BI_BIGINT_AS_UINT: i64 = 251;
const BI_BIGINT_VALUE: i64 = 252;
const BI_BIGINT_STR: i64 = 253;
const BI_BIGINT_LOCALE: i64 = 254;
const BI_STR_TO_STRING: i64 = 255;
const BI_HTML_DDA: i64 = 944;
const BI_CREATE_REALM: i64 = 256;
const BI_BIGINT_CTOR: i64 = 188;
const BI_REGEX_FLAGS: i64 = 890;
const BI_REGEX_SOURCE: i64 = 891;
const BI_REGEX_ESCAPE: i64 = 892;
const BI_REGEX_FLAG: i64 = 893; // eight flag getters in canonical order
const BI_REGEX_MATCH: i64 = 901;
const BI_REGEX_SEARCH: i64 = 902;
const BI_REGEX_SPLIT: i64 = 903;
const BI_REGEX_MATCH_ALL: i64 = 904;
const BI_REGEX_NEXT: i64 = 905;
const BI_STR_MATCH_ALL: i64 = 906;
const BI_UTF8_RANGE: i64 = 4092;
const BI_UTF8_STRICT: i64 = 4093;
const BI_UTF8_ENCODE: i64 = 4094;
const BI_UTF8_DECODE: i64 = 4095;
const BI_HOST: i64 = 4096;
const BI_HOST_DONE: i64 = BI_HOST + 256;
const BI_ATOMIC_ADD: i64 = 910;
const BI_ATOMIC_SUB: i64 = 911;
const BI_ATOMIC_AND: i64 = 912;
const BI_ATOMIC_OR: i64 = 913;
const BI_ATOMIC_XOR: i64 = 914;
const BI_ATOMIC_EXCHANGE: i64 = 915;
const BI_ATOMIC_CAS: i64 = 916;
const BI_ATOMIC_LOAD: i64 = 917;
const BI_ATOMIC_STORE: i64 = 918;
const BI_ATOMIC_LOCK_FREE: i64 = 919;
const BI_ATOMIC_PAUSE: i64 = 920;
const BI_ATOMIC_NOTIFY: i64 = 921;
const BI_ATOMIC_WAIT: i64 = 922;
const BI_ATOMIC_WAIT_ASYNC: i64 = 923;
const BI_ATOMIC_TICK: i64 = 924; // Internal delivery of expired waiters after Promise jobs

const BI_REGEX_REPLACE: i64 = 907;
const OK_MODULE: i64 = 40;
const OK_MODULE_SOURCE: i64 = 41;
const OK_LF: i64 = 46;
const OK_PR: i64 = 47;
const OK_RTF: i64 = 48;
const OK_DF: i64 = 49;
const OK_DN: i64 = 50;
const OK_SEGMENTS: i64 = 52;
const OK_SEG_ITER: i64 = 53;
const OK_SEG: i64 = 51;
const OK_DATE_FORMAT: i64 = 45;
const OK_NUMBER_FORMAT: i64 = 44;
const OK_COLLATOR: i64 = 43;
const OK_LOCALE: i64 = 42;
const BI_MODULE_JOB: i64 = 980;
const BI_MODULE_NS: i64 = 981;
const BI_MODULE_ABSTRACT: i64 = 982;
const BI_MODULE_TAG: i64 = 983;
const BI_ARR_FROM_ASYNC: i64 = 984;
const BI_FROM_NEXT: i64 = 985;
const BI_FROM_ITEM: i64 = 986;
const BI_FROM_MAPPED: i64 = 987;
const BI_FROM_REJECT: i64 = 988;
const BI_FROM_MAP_ERROR: i64 = 989;
const BI_FROM_CLOSED: i64 = 990;
const BI_FROM_HEX: i64 = 991;
const BI_FROM_BASE64: i64 = 992;
const BI_SET_HEX: i64 = 993;
const BI_SET_BASE64: i64 = 994;
const BI_TO_HEX: i64 = 995;
const BI_TO_BASE64: i64 = 996;
const BI_INTL_VALUES: i64 = 997;
const BI_INTL_CANON: i64 = 998;
const BI_LOCALE_CTOR: i64 = 999;
const BI_LOCALE_STRING: i64 = 1000;
const BI_LOCALE_BASE: i64 = 1001;
const BI_LOCALE_MAX: i64 = 1013;
const BI_LOCALE_MIN: i64 = 1014;
const BI_LOCALE_CALENDARS: i64 = 1015;
const BI_LOCALE_COLLATIONS: i64 = 1016;
const BI_LOCALE_CYCLES: i64 = 1017;
const BI_LOCALE_NUMBERS: i64 = 1018;
const BI_LOCALE_TIMEZONES: i64 = 1019;
const BI_LOCALE_TEXT: i64 = 1020;
const BI_LOCALE_WEEK: i64 = 1021;
const BI_COLLATOR_CTOR: i64 = 1022;
const BI_COLLATOR_SUPPORTED: i64 = 1023;
const BI_COLLATOR_RESOLVED: i64 = 1024;
const BI_COLLATOR_COMPARE: i64 = 1025;
const BI_COLLATOR_BOUND: i64 = 1026;
const BI_NF_CTOR: i64 = 1027;
const BI_NF_SUPPORTED: i64 = 1028;
const BI_NF_RESOLVED: i64 = 1029;
const BI_NF_FORMAT: i64 = 1030;
const BI_NF_BOUND: i64 = 1031;
const BI_NF_PARTS: i64 = 1032;
const BI_NF_RANGE: i64 = 1033;
const BI_NF_RANGE_PARTS: i64 = 1034;
const BI_LF_CTOR: i64 = 1043;
const BI_LF_SUPPORTED: i64 = 1044;
const BI_LF_RESOLVED: i64 = 1045;
const BI_LF_FORMAT: i64 = 1046;
const BI_LF_PARTS: i64 = 1047;
const BI_PR_CTOR: i64 = 1048;
const BI_PR_SUPPORTED: i64 = 1049;
const BI_PR_RESOLVED: i64 = 1050;
const BI_PR_SELECT: i64 = 1051;
const BI_PR_RANGE: i64 = 1052;
const BI_RTF_CTOR: i64 = 1053;
const BI_RTF_SUPPORTED: i64 = 1054;
const BI_RTF_RESOLVED: i64 = 1055;
const BI_RTF_FORMAT: i64 = 1056;
const BI_RTF_PARTS: i64 = 1057;
const BI_DF_CTOR: i64 = 1058;
const BI_DF_SUPPORTED: i64 = 1059;
const BI_DF_RESOLVED: i64 = 1060;
const BI_DF_FORMAT: i64 = 1061;
const BI_DF_PARTS: i64 = 1062;
const BI_DN_CTOR: i64 = 1063;
const BI_DN_SUPPORTED: i64 = 1064;
const BI_DN_RESOLVED: i64 = 1065;
const BI_DN_OF: i64 = 1066;
const BI_HAS_INSTANCE: i64 = 1090;
const BI_REGEX_COMPILE: i64 = 1091;
const BI_REGEX_STAT: i64 = 1092; // input, match, captures 1..9, lastParen, contexts, input setter
const BI_PROTO_GET: i64 = 1084;
const BI_PROTO_SET: i64 = 1085;
const BI_LEGACY_ACCESSOR: i64 = 1086; // define getter/setter, lookup getter/setter
const BI_MATH_SUM: i64 = 1074;
const BI_MATH_EXPM1: i64 = 1075;
const BI_MATH_LOG1P: i64 = 1076;
const BI_MATH_F16ROUND: i64 = 1077;
const BI_MATH_SINH: i64 = 1078;
const BI_MATH_COSH: i64 = 1079;
const BI_MATH_TANH: i64 = 1080;
const BI_MATH_ASINH: i64 = 1081;
const BI_MATH_ACOSH: i64 = 1082;
const BI_MATH_ATANH: i64 = 1083;
const BI_SEG_CONTAIN: i64 = 1071;
const BI_SEG_ITER: i64 = 1072;
const BI_SEG_NEXT: i64 = 1073;
const BI_SEG_CTOR: i64 = 1067;
const BI_SEG_SUPPORTED: i64 = 1068;
const BI_SEG_RESOLVED: i64 = 1069;
const BI_SEG_SEGMENT: i64 = 1070;
const BI_DTF_CTOR: i64 = 1035;
const BI_DTF_SUPPORTED: i64 = 1036;
const BI_DTF_RESOLVED: i64 = 1037;
const BI_DTF_FORMAT: i64 = 1038;
const BI_DTF_BOUND: i64 = 1039;
const BI_DTF_PARTS: i64 = 1040;
const BI_DTF_RANGE: i64 = 1041;
const BI_DTF_RANGE_PARTS: i64 = 1042;
const BI_LOCALE_LAST: i64 = BI_LOCALE_WEEK;
const MODULE_SIZE: i64 = 72;
const OK_STACK: i64 = 38;
const OK_ASYNC_STACK: i64 = 39;
const SYM_DISPOSE: i64 = 14;
const SYM_ASYNC_DISPOSE: i64 = 15;

// Async stack methods have the same ordering at a fixed offset.
const STACK_ASYNC: i64 = 7;
const BI_STACK_CTOR: i64 = 956;
const BI_STACK_DISPOSED: i64 = 957;
const BI_STACK_USE: i64 = 958;
const BI_STACK_ADOPT: i64 = 959;
const BI_STACK_DEFER: i64 = 960;
const BI_STACK_MOVE: i64 = 961;
const BI_STACK_DISPOSE: i64 = 962;
const BI_DISPOSE_RESUME: i64 = 970;
const BI_DISPOSE_REJECT: i64 = 971;
const BI_ASYNC_ITER_DISPOSE: i64 = 972;
const BI_DISPOSE_IGNORE: i64 = 973;
const BI_RESOURCE_BEGIN: i64 = 974;
const BI_RESOURCE_USE: i64 = 975;
const BI_RESOURCE_USE_ASYNC: i64 = 976;
const BI_RESOURCE_END: i64 = 977;

const OK_REGEX_ITER: i64 = 37;
const SYM_MATCH_ALL: i64 = 8;
const SYM_REPLACE: i64 = 9;
const SYM_SPLIT: i64 = 12;
const SYM_MATCH: i64 = 7;
const SYM_SEARCH: i64 = 10;
const BI_REGEX_CTOR: i64 = 190;
const BI_REGEX_TEST: i64 = 191;
const BI_REGEX_EXEC: i64 = 192;
const BI_PROMISE_CTOR: i64 = 195;
const BI_PROMISE_RESOLVE: i64 = 196;
const BI_PROMISE_REJECT: i64 = 197;
const BI_PROMISE_THEN: i64 = 198;
const BI_PROMISE_CATCH: i64 = 199;
const BI_PROMISE_FINALLY: i64 = 200;
const BI_PROMISE_ALL: i64 = 201;
const BI_PROMISE_RACE: i64 = 202;
const BI_PROMISE_ALL_SETTLED: i64 = 203;
const BI_PROMISE_ANY: i64 = 870;
const BI_PROMISE_ALL_KEYED: i64 = 871;
const BI_PROMISE_SETTLED_KEYED: i64 = 872;
const BI_PROMISE_TRY: i64 = 873;
const BI_PROMISE_WITH_RESOLVERS: i64 = 874;
const BI_AGGREGATE_ERROR: i64 = 875;
const BI_CAPABILITY_EXECUTOR: i64 = 876;
const BI_ELEMENT_FULFILLED: i64 = 877;
const BI_ELEMENT_REJECTED: i64 = 878;
const BI_FINALLY_FULFILLED: i64 = 879;
const BI_FINALLY_REJECTED: i64 = 880;
const BI_FINALLY_VALUE: i64 = 881;
const BI_FINALLY_THROW: i64 = 882;
const BI_DATE_CTOR: i64 = 205;
const BI_DATE_NOW: i64 = 206;
const BI_DATE_GET_TIME: i64 = 207;
const BI_DATE_GET_YEAR: i64 = 480;
const BI_DATE_GET_MONTH: i64 = 481;
const BI_DATE_GET_DATE: i64 = 482;
const BI_DATE_GET_HOUR: i64 = 483;
const BI_DATE_GET_MINUTE: i64 = 484;
const BI_DATE_GET_SECOND: i64 = 485;
const BI_DATE_GET_MS: i64 = 486;
const BI_DATE_GET_DAY: i64 = 487;
const BI_DATE_SET_YEAR: i64 = 490;
const BI_DATE_SET_MONTH: i64 = 491;
const BI_DATE_SET_DATE: i64 = 492;
const BI_DATE_SET_HOUR: i64 = 493;
const BI_DATE_SET_MINUTE: i64 = 494;
const BI_DATE_SET_SECOND: i64 = 495;
const BI_DATE_SET_MS: i64 = 496;
const BI_DATE_UTC: i64 = 500;
const BI_DATE_PARSE: i64 = 501;
const BI_DATE_OFFSET: i64 = 502;
const BI_DATE_SET_TIME: i64 = 503;
const BI_DATE_GET_LEGACY: i64 = 504;
const BI_DATE_SET_LEGACY: i64 = 505;
const BI_DATE_PRIMITIVE: i64 = 506;
const BI_DATE_JSON: i64 = 507;
const BI_DATE_ISO: i64 = 508;
const BI_DATE_STRING: i64 = 509;
const BI_DATE_TIME_STR: i64 = 510;
const BI_DATE_DATE_STR: i64 = 511;
const BI_DATE_UTC_STR: i64 = 512;
const BI_DATE_LOCALE: i64 = 513;
const BI_DATE_LOCALE_DATE: i64 = 514;
const BI_DATE_LOCALE_TIME: i64 = 515;
const BI_INSTANT_DATE: i64 = 520;
const BI_INSTANT_CTOR: i64 = 521;
const BI_INSTANT_FROM_MS: i64 = 522;
const BI_INSTANT_FROM_NS: i64 = 523;
const BI_INSTANT_VALUE: i64 = 524;
const BI_INSTANT_MS: i64 = 525;
const BI_INSTANT_NS: i64 = 526;
const BI_INSTANT_FROM: i64 = 527;
const BI_INSTANT_COMPARE: i64 = 528;
const BI_INSTANT_EQUALS: i64 = 529;
const BI_INSTANT_JSON: i64 = 530;
const BI_INSTANT_STRING: i64 = 531;
const BI_INSTANT_LOCALE: i64 = 532;
const BI_INSTANT_ROUND: i64 = 533;
const BI_INSTANT_ADD: i64 = 534;
const BI_INSTANT_SUBTRACT: i64 = 535;
const BI_INSTANT_SINCE: i64 = 536;
const BI_INSTANT_UNTIL: i64 = 537;
const BI_INSTANT_ZONED: i64 = 538;
const BI_ZONE_CTOR: i64 = 540;
const BI_ZONE_INSTANT: i64 = 541;
const BI_ZONE_STRING: i64 = 542;
const BI_ZONE_JSON: i64 = 543;
const BI_ZONE_LOCALE: i64 = 544;
const BI_ZONE_VALUE: i64 = 545;
const BI_ZONE_YEAR: i64 = 546;
const BI_ZONE_MONTH: i64 = 547;
const BI_ZONE_DAY: i64 = 548;
const BI_ZONE_HOUR: i64 = 549;
const BI_ZONE_MINUTE: i64 = 550;
const BI_ZONE_SECOND: i64 = 551;
const BI_ZONE_MILLISECOND: i64 = 552;
const BI_ZONE_MICROSECOND: i64 = 553;
const BI_ZONE_NANOSECOND: i64 = 554;
const BI_ZONE_MONTHCODE: i64 = 555;
const BI_ZONE_DAYOFWEEK: i64 = 556;
const BI_ZONE_DAYOFYEAR: i64 = 557;
const BI_ZONE_WEEKOFYEAR: i64 = 558;
const BI_ZONE_YEAROFWEEK: i64 = 559;
const BI_ZONE_INLEAPYEAR: i64 = 560;
const BI_ZONE_DAYSINMONTH: i64 = 561;
const BI_ZONE_MONTHSINYEAR: i64 = 562;
const BI_ZONE_DAYSINWEEK: i64 = 563;
const BI_ZONE_DAYSINYEAR: i64 = 564;
const BI_ZONE_HOURSINDAY: i64 = 565;
const BI_ZONE_ERA: i64 = 566;
const BI_ZONE_ERAYEAR: i64 = 567;
const BI_ZONE_CALENDARID: i64 = 568;
const BI_ZONE_TIMEZONEID: i64 = 569;
const BI_ZONE_OFFSET: i64 = 570;
const BI_ZONE_OFFSETNANOSECONDS: i64 = 571;
const BI_ZONE_EPOCHNANOSECONDS: i64 = 572;
const BI_ZONE_EPOCHMILLISECONDS: i64 = 573;
const BI_ZONE_FROM: i64 = 574;
const BI_ZONE_SINCE: i64 = 575;
const BI_ZONE_UNTIL: i64 = 576;
const BI_DURATION_CTOR: i64 = 580;
const BI_DURATION_FROM: i64 = 581;
const BI_DURATION_VALUE: i64 = 582;
const BI_DURATION_ABS: i64 = 583;
const BI_DURATION_NEGATED: i64 = 584;
const BI_DURATION_WITH: i64 = 585;
const BI_DURATION_YEARS: i64 = 586;
const BI_DURATION_MONTHS: i64 = 587;
const BI_DURATION_WEEKS: i64 = 588;
const BI_DURATION_DAYS: i64 = 589;
const BI_DURATION_HOURS: i64 = 590;
const BI_DURATION_MINUTES: i64 = 591;
const BI_DURATION_SECONDS: i64 = 592;
const BI_DURATION_MILLISECONDS: i64 = 593;
const BI_DURATION_MICROSECONDS: i64 = 594;
const BI_DURATION_NANOSECONDS: i64 = 595;
const BI_DURATION_SIGN: i64 = 596;
const BI_DURATION_BLANK: i64 = 597;
const BI_DURATION_ADD: i64 = 598;
const BI_DURATION_SUBTRACT: i64 = 599;
const BI_DURATION_JSON: i64 = 600;
const BI_DURATION_LOCALE: i64 = 601;
const BI_DURATION_STRING: i64 = 602;
const BI_DURATION_COMPARE: i64 = 603;
const BI_DURATION_TOTAL: i64 = 604;
const BI_DURATION_ROUND: i64 = 605;

// PlainDate, PlainDateTime and PlainTime share method offsets. The
// runtime normalizes each range before dispatching to the civil helpers.
const PLAIN_STRIDE: i64 = 48;
const BI_PLAIN_CTOR: i64 = 610;
const BI_PLAIN_FROM: i64 = 611;
const BI_PLAIN_COMPARE: i64 = 612;
const BI_PLAIN_EQUALS: i64 = 613;
const BI_PLAIN_JSON: i64 = 614;
const BI_PLAIN_STRING: i64 = 615;
const BI_PLAIN_LOCALE: i64 = 616;
const BI_PLAIN_VALUE: i64 = 617;
const BI_PLAIN_ZONE: i64 = 618;
const BI_PLAIN_DATE: i64 = 619;
const BI_PLAIN_TIME: i64 = 620;
const BI_PLAIN_DATETIME: i64 = 621;
const BI_PLAIN_ROUND: i64 = 622;
const BI_PLAIN_YEAR: i64 = 623;
const BI_PLAIN_ADD: i64 = 646;
const BI_PLAIN_SUBTRACT: i64 = 647;
const BI_PLAIN_SINCE: i64 = 648;
const BI_PLAIN_UNTIL: i64 = 649;
const BI_PLAIN_TO_MD: i64 = 650;
const BI_PLAIN_TO_YM: i64 = 651;
const BI_PLAIN_WITH: i64 = 652;
const BI_PLAIN_CAL: i64 = 653;
const BI_PLAIN_CLOCK: i64 = 654;
const BI_PLAIN_REFERENCE: i64 = 655; // internal conversion for Duration options
const BI_PLAIN_ZONED_BAG: i64 = 656; // internal conversion for ZonedDateTime.from
const BI_PLAIN_ZONED_WITH: i64 = 657;
const BI_NOW_DATE: i64 = 850;
const BI_NOW_DATETIME: i64 = 851;
const BI_NOW_TIME: i64 = 852;
const BI_NOW_INSTANT: i64 = 853;
const BI_NOW_ZONED: i64 = 854;
const BI_NOW_ZONE_ID: i64 = 855;
const BI_ZONE_COMPARE: i64 = 856;
const BI_ZONE_EQUALS: i64 = 857;
const BI_ZONE_DATE: i64 = 858;
const BI_ZONE_TIME: i64 = 859;
const BI_ZONE_DATETIME: i64 = 860;
const BI_ZONE_WITH_ZONE: i64 = 861;
const BI_ZONE_TRANSITION: i64 = 862;
const BI_ZONE_ADD: i64 = 863;
const BI_ZONE_SUBTRACT: i64 = 864;
const BI_ZONE_ROUND: i64 = 865;
const BI_ZONE_WITH: i64 = 866;
const BI_ZONE_WITH_CAL: i64 = 867;
const BI_ZONE_WITH_TIME: i64 = 868;
const BI_ZONE_START: i64 = 869;
const BI_PERF_NOW: i64 = 208;
const BI_ABUF_IS_VIEW: i64 = 270;
const BI_DETACH_BUFFER: i64 = 271;
const BI_ABUF_LENGTH: i64 = 272;
const BI_ABUF_MAX: i64 = 273;
const BI_ABUF_DETACHED: i64 = 274;
const BI_ABUF_RESIZABLE: i64 = 275;
const BI_ABUF_RESIZE: i64 = 276;
const BI_DV_CTOR: i64 = 277;
const BI_DV_BUFFER: i64 = 278;
const BI_DV_OFFSET: i64 = 279;
const BI_DV_LENGTH: i64 = 280;
const BI_DV_GET: i64 = 281; // 11 element formats
const BI_DV_SET: i64 = 292;
const BI_SAB_CTOR: i64 = 303;
const BI_SAB_LENGTH: i64 = 304;
const BI_SAB_MAX: i64 = 305;
const BI_SAB_GROWABLE: i64 = 306;
const BI_SAB_GROW: i64 = 307;
const BI_ABUF_IMMUTABLE: i64 = 308;
const BI_ABUF_TRANSFER: i64 = 309;
const BI_ABUF_FIXED: i64 = 310;
const BI_ABUF_TO_IMMUTABLE: i64 = 311;
const BI_TARR_LENGTH: i64 = 312;
const BI_TARR_BYTES: i64 = 313;
const BI_TARR_OFFSET: i64 = 314;
const BI_TARR_BUFFER: i64 = 315;
const BI_ABUF_SLICE: i64 = 316;
const BI_SAB_SLICE: i64 = 317;
const BI_ABUF_SLICE_IMMUTABLE: i64 = 318;
const BI_ARR_VALUES: i64 = 319;
const BI_ARR_KEYS: i64 = 320;
const BI_ARR_ENTRIES: i64 = 321;
const BI_ARR_ITER_NEXT: i64 = 322;
const BI_REGEX_TO_STR: i64 = 327;
const BI_IT_CTOR: i64 = 440;
const BI_IT_GET_CTOR: i64 = 441;
const BI_IT_SET_CTOR: i64 = 442;
const BI_IT_GET_TAG: i64 = 443;
const BI_IT_SET_TAG: i64 = 444;
const BI_IT_DISPOSE: i64 = 445;
const BI_IT_FROM: i64 = 446;
const BI_IT_WRAP_NEXT: i64 = 447;
const BI_IT_WRAP_RETURN: i64 = 448;
const BI_IT_EVERY: i64 = 449;
const BI_IT_SOME: i64 = 450;
const BI_IT_FIND: i64 = 451;
const BI_IT_EACH: i64 = 452;
const BI_IT_REDUCE: i64 = 453;
const BI_IT_ARRAY: i64 = 454;
const BI_IT_INCLUDES: i64 = 455;
const BI_IT_JOIN: i64 = 456;
const BI_IT_MAP: i64 = 457;
const BI_IT_FILTER: i64 = 458;
const BI_IT_FLAT_MAP: i64 = 459;
const BI_IT_TAKE: i64 = 460;
const BI_IT_DROP: i64 = 461;
const BI_IT_CHUNKS: i64 = 462;
const BI_IT_WINDOWS: i64 = 463;
const BI_IT_CONCAT: i64 = 464;
const BI_IT_NEXT: i64 = 465;
const BI_IT_RETURN: i64 = 466;
const BI_IT_ZIP: i64 = 467;
const BI_IT_ZIP_KEYED: i64 = 468;
const BI_ITER_SELF: i64 = 323;
const BI_TARR_VALUES: i64 = 324;
const BI_TARR_KEYS: i64 = 325;
const BI_TARR_ENTRIES: i64 = 326;
const BI_ABUF_CTOR: i64 = 210;
const BI_TARR_CTOR_BASE: i64 = 380;
const BI_TARR_ABSTRACT: i64 = 392;
const BI_TARR_TAG: i64 = 393;
const BI_FINALIZATION_REGISTRY: i64 = 1107;
const BI_REGISTER: i64 = 1108;
const BI_UNREGISTER: i64 = 1109;
const BI_GC: i64 = 1110;
const BI_AGENT_NOW: i64 = 1111;
const BI_AGENT_SLEEP: i64 = 1112;
const BI_AGENT_REPORT: i64 = 1113;
const BI_AGENT_START: i64 = 1114;
const BI_AGENT_LINKED: i64 = 1129;
const BI_AGENT_RECEIVE: i64 = 1130;
const BI_AGENT_BROADCAST: i64 = 1131;
const BI_AGENT_SEND: i64 = 1132;
const BI_AGENT_LEAVE: i64 = 1133;
const BI_AGENT_PUMP: i64 = 1134;
const BI_SHADOW_CTOR: i64 = 1115;
const BI_SHADOW_EVAL: i64 = 1116;
const BI_SHADOW_IMPORT: i64 = 1117;
const BI_SHADOW_EXPORT: i64 = 1118;
const BI_SHADOW_REJECT: i64 = 1119;
const BI_SHADOW_WRAP: i64 = 1120;
const BI_WEAK_REF: i64 = 394;
const BI_DEREF: i64 = 395;
const BI_TARR_SUBARRAY: i64 = 396;
const BI_TARR_MAP: i64 = 400;
const BI_TARR_FILTER: i64 = 401;
const BI_TARR_FOR_EACH: i64 = 402;
const BI_TARR_SOME: i64 = 403;
const BI_TARR_EVERY: i64 = 404;
const BI_TARR_FIND: i64 = 405;
const BI_TARR_FIND_INDEX: i64 = 406;
const BI_TARR_FIND_LAST: i64 = 407;
const BI_TARR_FIND_LAST_INDEX: i64 = 408;
const BI_TARR_REDUCE: i64 = 409;
const BI_TARR_REDUCE_RIGHT: i64 = 410;
const BI_TARR_AT: i64 = 411;
const BI_TARR_INCLUDES: i64 = 412;
const BI_TARR_INDEX_OF: i64 = 413;
const BI_TARR_LAST_INDEX_OF: i64 = 414;
const BI_TARR_COPY_WITHIN: i64 = 415;
const BI_TARR_REVERSE: i64 = 416;
const BI_TARR_JOIN: i64 = 417;
const BI_TARR_LOCALE: i64 = 418;
const BI_ARR_LOCALE: i64 = 419;
const BI_OBJ_LOCALE: i64 = 420;
const BI_NUM_LOCALE: i64 = 421;
const BI_TARR_FROM: i64 = 422;
const BI_TARR_OF: i64 = 423;
const BI_TARR_WITH: i64 = 424;
const BI_TARR_TO_REVERSED: i64 = 425;
const BI_TARR_SORT: i64 = 426;
const BI_TARR_TO_SORTED: i64 = 427;
const BI_TARR_SLICE: i64 = 221;
const BI_TARR_FILL: i64 = 222;
const BI_TARR_SET: i64 = 223;
const BI_PROMISE_RESOLVE_CB: i64 = 225;
const BI_PROMISE_REJECT_CB: i64 = 226;
const PROXY_GET: i64 = 0;
const PROXY_SET: i64 = 1;
const PROXY_HIDE: i64 = 2;

// Proxy & Reflect
const BI_PROXY_CTOR: i64 = 230;
const BI_PROXY_REVOCABLE: i64 = 231;
const BI_PROXY_REVOKE_CB: i64 = 232;
const BI_REFLECT_GET: i64 = 235;
const BI_REFLECT_SET: i64 = 236;
const BI_REFLECT_HAS: i64 = 237;
const BI_REFLECT_DEL: i64 = 238;
const BI_REFLECT_OWN_KEYS: i64 = 239;
const BI_REFLECT_GET_DESC: i64 = 240;
const BI_REFLECT_DEF_PROP: i64 = 241;
const BI_REFLECT_GET_PROTO: i64 = 242;
const BI_REFLECT_SET_PROTO: i64 = 243;
const BI_REFLECT_IS_EXT: i64 = 244;
const BI_REFLECT_PREV_EXT: i64 = 245;
const BI_REFLECT_APPLY: i64 = 246;
const BI_REFLECT_CONSTRUCT: i64 = 247;

// One RegExp literal and the function that matches it, see rx_native.goose.
struct RxLiteral {
    pattern: i64,
    flags: i64,
    fidx: i64 = -1,
}

struct RealmMethod {
    position: i64,
    owner: i64,
    name: i64,
    builtin: i64,
    arity: i64,
}

struct GlobalSlot {
    reads: i64 = 0,
    declared: bool = false,
    cache: i64 = -1,
    reader: i64 = -1,
}

// Made by codegen.goose for the calls of one name with one length.
struct NamedAdapter {
    atom: i64,
    argc: i64,
    id: i64,
}

struct GuardedCall {
    argc: i64 = 0,
    mode: i64 = 0,
    count: i64 = 0,
    id: i64 = -1,
}

struct OutlinedArm {
    fid: i64,
    offset: i64,
    index: i64,
}

root struct RtPlan {
    outlines: OutlinedArm[>..] = [],
    guards: GuardedCall[>..] = [],
    realm_methods: RealmMethod[>..] = [],
    rx_literals: RxLiteral[>..] = [],
    rx_programs: i64 = 0, // the compiled pattern and flag bits of each literal
    rx_stack: i64 = 0,
    // Imports.
    imp_fd_write: i64 = -1,
    imp_proc_exit: i64 = -1,
    imp_clock_time_get: i64 = -1,

    // Types.
    ty_void_void: i64 = -1,
    ty_js_fn: i64 = -1,       // (i32, i64, i32, i32, i64) -> i64
    ty_exn_tag: i64 = -1,     // (i64) -> ()
    ty_i32_i32: i64 = -1,
    ty_i32_i32_void: i64 = -1,
    ty_i64_i64: i64 = -1,
    ty_i64_i32: i64 = -1,
    ty_i64_f64: i64 = -1,
    ty_f64_i64: i64 = -1,
    ty_f64_f64: i64 = -1,
    ty_f64_f64_f64: i64 = -1,
    ty_i64_i64_i64: i64 = -1,
    ty_i64_i64_i32: i64 = -1,
    ty_i32_i32_i32: i64 = -1,
    ty_i32_i64_i32: i64 = -1,
    ty_i32_i64_i64: i64 = -1,
    ty_i32_i64_i64_i32_i64: i64 = -1,
    ty_i64_i64_i64_i32_i64: i64 = -1,
    ty_call: i64 = -1,        // (i64, i64, i32, i32, i64) -> i64
    ty_builtin: i64 = -1,     // (i32, i64, i32, i32, i64) -> i64
    ty_new_fn: i64 = -1,      // (i32, i32, i32, i32) -> i64
    ty_str_slice: i64 = -1,   // (i32, i32, i32) -> i64
    ty_i32_i32_i32_i32: i64 = -1,
    ty_i32_i64_i64_i64_i32_void: i64 = -1,

    // Tag.
    tag_js_exn: i64 = -1,

    // Globals.
    gc_bins: i64 = 0,
    gc_idx: i64 = 0,
    gc_live_pins: i64 = 0,
    prop_cache: i64 = 0,
    read_cache: i64 = 0,
    rx_cache: i64 = 0,
    json_results: i64 = 0,
    json_keys: i64 = 0,
    json_shapes: i64 = 0,
    json_scratch: i64 = 0,
    str_scratch: i64 = 0,
    tmp_arena: i64 = 0,
    small_int_strs: i64 = 0,
    null_proto_obj: i64 = 0,
    ic_base: i64 = 0,
    ic_bytes: i64 = 0,
    ic_next: i64 = 0,
    shape_state: i64 = 0,
    shape_arena: i64 = 0,
    // One root per compiled function, indexed by table slot.
    shape_roots: i64 = 0,
    shape_root_slot: i64 = 0,
    shape_root_count: i64 = 0,
    fn_new_shaped: i64 = -1,
    fn_copy_record: i64 = -1,
    fn_assign_record: i64 = -1,
    fn_shape_append: i64 = -1,
    fn_chain_lookup: i64 = -1,
    fn_has_cached: i64 = -1,
    fn_set_cached: i64 = -1,
    fn_set_miss: i64 = -1,
    fn_text_slot: i64 = -1,   // (object, static name) -> address of a plain field, or 0
    fn_text_raw: i64 = -1,    // read a field for cg_text_read, with its mark
    fn_text_read: i64 = -1,   // (object, name, marked value, lend) -> value
    fn_text_append: i64 = -1, // (object, name, old text, rhs, strict): object[name] = old + rhs
    fn_method_get: i64 = -1,
    fn_method_miss: i64 = -1,
    gc_roots: i64 = 0,
    cyclic_scratch: i64 = 0,
    outline_spill: i64 = 0,
    join_stack: i64 = 0,
    g_gc_roots_end: i64 = -1,
    g_gc_floor: i64 = -1,
    g_gc_running: i64 = -1,
    fn_gc_mark: i64 = -1,
    fn_gc_collect: i64 = -1,
    fn_gc_cleanup: i64 = -1,
    fn_gc_spill: i64 = -1,
    fn_alloc_raw: i64 = -1,
    fn_lazy_table: i64 = -1,
    g_gc_end: i64 = -1,
    g_borrowed: i64 = -1,
    g_spare_arrow: i64 = -1,
    g_batch_owner: i64 = -1,
    g_batch_spare: i64 = -1,
    fn_batch_iterator: i64 = -1,
    fn_batch_append: i64 = -1,
    fn_batch_publish: i64 = -1,
    g_spare_record: i64 = -1,
    g_gc_reused: i64 = -1,
    g_gc_texts: i64 = -1, // not zero once a block is a GC_TEXT
    g_run_ptr: i64 = -1,
    g_run_limit: i64 = -1,
    g_run_base: i64 = -1,
    g_run_raw: i64 = -1,
    g_run_dirty: i64 = -1,
    g_gc_idx_dirty: i64 = -1,
    gc_cached: i64 = 0,
    g_gc_fast_idx: i64 = -1,
    g_gc_trip: i64 = -1,
    g_gc_limit: i64 = -1,
    g_tmp_ptr: i64 = -1,
    g_tmp_arena_on: i64 = -1,
    g_detached: i64 = -1,   // buffers detached so far
    no_object: i64 = 0,     // 16 zero bytes
    view_kinds: i64 = 0,    // kinds of typed arrays that the program names
    g_intrinsic_dirty: i64 = -1,
    g_catch_silent: i64 = -1,
    g_sb_busy: i64 = -1,
    g_realm_inited: i64 = -1,
    g_gc_work: i64 = -1,
    g_gc_requested: i64 = -1,
    g_gc_call_start: i64 = -1,
    g_gc_count: i64 = -1,
    g_gc_base: i64 = -1,
    g_gc_minors: i64 = -1,
    g_gc_full: i64 = -1,
    // Bytes in use after the last collection, for hosts that start one.
    g_gc_live: i64 = -1,
    g_heap_ptr: i64 = -1,
    g_utf16_string: i64 = -1, // the highest text with marks (src/rt_text.goose), 0 drops them all
    g_text_last: i64 = -1,
    g_text_units: i64 = -1,
    g_heap_high: i64 = -1,
    g_arg_sp: i64 = -1,
    g_join_sp: i64 = -1,
    decorators: bool = false,
    test_host: bool = false,
    regex: bool = true,
    generators: bool = false,
    promises: bool = false,
    locale_methods: bool = false,
    extended_globals: bool = true,
    collections: bool = true,
    utf8: bool = false,
    iterator_factories: bool = true,
    math_global: bool = true,
    date_now: bool = false,
    dates: bool = false,
    intl_globals: bool = true,
    g_shadow_proto: i64 = -1,
    fn_shadow_value: i64 = -1,
    fn_shadow_call: i64 = -1,
    // The realm-local globals are contiguous from g_global_obj through g_tarr_proto.
    g_split_offset: i64 = -1,
    g_join_offset: i64 = -1,
    g_array_keys: i64 = -1,
    g_arr_ctor_offset: i64 = -1,
    g_arr_species_offset: i64 = -1,
    g_object_keys: i64 = -1,
    g_realm: i64 = -1,
    fn_enter_realm: i64 = -1,
    g_global_obj: i64 = -1,
    g_obj_proto: i64 = -1,
    g_arr_proto: i64 = -1,
    g_eval_callbacks: i64 = -1,
    g_script_scope: i64 = -1,
    g_intl_fallback: i64 = -1,
    g_intrinsic_script: i64 = -1,
    g_intrinsic_evaluate: i64 = -1,
    g_intrinsic_call: i64 = -1,
    g_intrinsic_construct: i64 = -1,
    g_intrinsic_reflect_apply: i64 = -1,
    g_intrinsic_apply: i64 = -1,
    g_intrinsic_eval: i64 = -1,
    g_intrinsic_function: i64 = -1,
    g_intrinsic_async: i64 = -1,
    g_intrinsic_gen: i64 = -1,
    g_intrinsic_async_gen: i64 = -1,
    g_fn_proto: i64 = -1,
    g_str_proto: i64 = -1,
    g_sym_proto: i64 = -1,
    g_big_proto: i64 = -1,
    g_num_proto: i64 = -1,
    g_bool_proto: i64 = -1,
    g_aggregate_proto: i64 = -1,
    g_stack_proto: i64 = -1,
    g_async_stack_proto: i64 = -1,
    has_defer: bool = false,
    g_module_active: i64 = -1,
    g_modules: i64 = -1,
    module_bytes: i64 = 0,
    entry_unit: i64 = 0,
    module_cells: i64 = 0,
    fn_module_job: i64 = -1,
    fn_module_load: i64 = -1,
    fn_dynamic_import: i64 = -1,
    fn_from: i64 = -1,
    fn_stack: i64 = -1,
    g_suppressed_proto: i64 = -1,
    g_trace_depth: i64 = -1,
    fn_trace_enter: i64 = -1,
    g_primitive_base: i64 = -1,
    g_function_tag: i64 = -1,
    call_adapters: i64[>..] = [],
    fn_call_slow: i64 = -1, // fn_call for everything but ordinary functions
    fn_is_builtin: i64 = -1, // (value, id) -> whether it is this builtin
    fn_arg_append: i64 = -1, // (array, argv, count) -> array
    fn_dense_apply: i64 = -1, // (function, receiver, array) -> result, or a hole if only the builtin can do it
    fn_tail_call: i64 = -1, // fn_call in tail position, leaves the caller's trace frame
    bi_class: i64 = 0, // one byte per builtin, see builtin_classes
    frames_base: i64 = 0,
    fn_active_function: i64 = -1,
    trace_base: i64 = 0,
    g_err_proto: i64 = -1,
    g_type_err_proto: i64 = -1,
    g_ref_err_proto: i64 = -1,
    g_range_err_proto: i64 = -1,
    g_syntax_err_proto: i64 = -1,
    g_uri_err_proto: i64 = -1,
    g_eval_err_proto: i64 = -1,
    g_map_proto: i64 = -1,
    g_weak_map_proto: i64 = -1,
    g_set_proto: i64 = -1,
    g_weak_set_proto: i64 = -1,
    g_regex_state: i64 = -1,
    g_rx_text: i64 = -1,  // string whose decoded view was made last, weak
    g_rx_mode: i64 = -1,  // whether that view joins surrogate pairs
    g_rx_view: i64 = -1,
    g_regex_ctor: i64 = -1,
    g_regex_iter_proto: i64 = -1,
    g_regex_proto: i64 = -1,
    g_promise_proto: i64 = -1,
    g_promise_ctor: i64 = -1,
    g_temporal: i64 = -1,
    g_zoned_proto: i64 = -1,
    g_duration_proto: i64 = -1,
    g_plain_date: i64 = -1,
    g_plain_datetime: i64 = -1,
    g_plain_time: i64 = -1,
    g_month_day: i64 = -1,
    g_year_month: i64 = -1,
    g_instant_proto: i64 = -1,
    g_date_proto: i64 = -1,
    g_dv_proto: i64 = -1,
    g_sab_proto: i64 = -1,
    g_module_source_proto: i64 = -1,
    g_binary_proto: i64 = -1,
    g_abuf_proto: i64 = -1,
    g_array_values: i64 = -1,
    g_throw_type_error: i64 = -1,
    g_gen_proto: i64 = -1,
    g_async_gen_proto: i64 = -1,
    g_async_from_sync_proto: i64 = -1,
    g_gen_fn_proto: i64 = -1,
    g_async_gen_fn_proto: i64 = -1,
    g_async_fn_proto: i64 = -1,
    g_map_iter_proto: i64 = -1,
    g_set_iter_proto: i64 = -1,
    g_string_iter_proto: i64 = -1,
    g_iterator_ctor: i64 = -1,
    g_iterator_proto: i64 = -1,
    g_wrap_iter_proto: i64 = -1,
    g_helper_proto: i64 = -1,
    g_array_iter_proto: i64 = -1,
    g_registry_proto: i64 = -1,
    g_weak_ref_proto: i64 = -1,
    g_tarr_first: i64 = -1,
    g_tarr_proto: i64 = -1,
    // Agent-wide identities and descriptions are shared by all realms.
    g_sym_registry: i64 = -1,
    g_sym_desc: i64 = -1,
    g_next_sym_id: i64 = -1,
    g_rng_state: i64 = -1,
    g_try_exn: i64 = -1,
    can_block: bool = true,
    g_agent: i64 = -1,
    g_agents: i64 = -1,
    g_agent_tail: i64 = -1,
    g_reports: i64 = -1,
    g_report_tail: i64 = -1,
    host_imports: i64[>..] = [],
    host_async: bool = false,
    g_host_head: i64 = -1,
    g_host_tail: i64 = -1,
    g_wait_head: i64 = -1,
    g_wait_tail: i64 = -1,
    g_microtasks: i64 = -1,   // pointer to Array of pending promise microtask closures

    // Core runtime function indices.
    fn_start: i64 = -1,
    fn_arg_window: i64 = -1,
    fn_alloc: i64 = -1,
    fn_alloc_text: i64 = -1, // for bytes that hold no addresses
    fn_alloc_slow: i64 = -1, // fn_alloc once the current run is used up
    fn_write_bytes: i64 = -1,
    fn_write_stderr: i64 = -1,
    fn_box_f64: i64 = -1,
    fn_to_bool: i64 = -1,
    fn_to_prim: i64 = -1,
    fn_to_num: i64 = -1,
    fn_to_str: i64 = -1,
    fn_num_to_str: i64 = -1,
    fn_short_decimal: i64 = -1,
    fn_num_format: i64 = -1,
    fn_num_to_radix: i64 = -1,
    fn_decimal_digits: i64 = -1,
    fn_decimal_double: i64 = -1,
    fn_space_width: i64 = -1,
    fn_str_to_num: i64 = -1,
    fn_print_val: i64 = -1,
    fn_typeof: i64 = -1,
    fn_add: i64 = -1,
    fn_sub: i64 = -1,
    fn_mul: i64 = -1,
    fn_div: i64 = -1,
    fn_mod: i64 = -1,
    fn_exp: i64 = -1,
    fn_pow_f64: i64 = -1,
    fn_fmod_f64: i64 = -1,
    fn_trig: i64 = -1,
    fn_expm1: i64 = -1,
    fn_log1p: i64 = -1,
    fn_exp_f64: i64 = -1,
    fn_log2: i64 = -1,
    fn_log10: i64 = -1,
    fn_log_f64: i64 = -1,
    fn_atan_f64: i64 = -1,
    fn_shl: i64 = -1,
    fn_sar: i64 = -1,
    fn_shr: i64 = -1,
    fn_band: i64 = -1,
    fn_bor: i64 = -1,
    fn_bxor: i64 = -1,
    fn_eq: i64 = -1,
    fn_collection_hash: i64 = -1,
    fn_collection_find: i64 = -1,
    fn_collection_insert: i64 = -1,
    fn_collection_call: i64 = -1,
    fn_collection_seek: i64 = -1,
    fn_seq: i64 = -1,
    fn_lt: i64 = -1,
    fn_le: i64 = -1,
    fn_gt: i64 = -1,
    fn_ge: i64 = -1,
    fn_in: i64 = -1,
    fn_ordinary_instanceof: i64 = -1,
    fn_instanceof: i64 = -1,
    fn_throw_err: i64 = -1,
    fn_throw_unsupported_eval: i64 = -1,
    fn_check_tdz: i64 = -1,

    // String helpers.
    calendar_table: i64 = 0,
    // Lazy case and normalization tables. The uc_ fields are offsets
    // into one of them.
    case_table: i64 = 0,
    normal_table: i64 = 0,
    uc_context: i64 = 0,
    uc_lower: i64 = 0,
    uc_upper: i64 = 0,
    uc_expansions: i64 = 0,
    fn_unicode_lookup: i64 = -1,
    fn_case_context: i64 = -1,
    uc_canonical: i64 = 0,
    uc_compatibility: i64 = 0,
    uc_sequences: i64 = 0,
    uc_pairs: i64 = 0,
    fn_uc_compose: i64 = -1,
    fn_normalize: i64 = -1,
    fn_uri: i64 = -1,
    fn_encode_buffer: i64 = -1,
    fn_utf8_encode: i64 = -1,
    fn_utf8_decode: i64 = -1,
    fn_utf8_strict: i64 = -1,
    fn_utf16_at: i64 = -1,
    fn_text_marks: i64 = -1,
    fn_text_seek: i64 = -1,
    fn_text_units: i64 = -1,
    fn_text_at: i64 = -1,
    text_marks: i64 = 0,
    hex_digits: i64 = 0,
    fn_encode_point: i64 = -1,
    fn_split_offsets: i64 = -1,
    fn_split_join_guard: i64 = -1,
    fn_replace_all_guard: i64 = -1,
    fn_replace_map: i64 = -1,
    fn_str_alloc: i64 = -1,
    fn_str_concat: i64 = -1,
    fn_str_append: i64 = -1,
    fn_str_eq: i64 = -1,
    fn_str_cmp: i64 = -1,
    fn_ascii: i64 = -1,
    fn_latin_case: i64 = -1,
    fn_ascii_chars: i64 = -1, // (text, first byte) -> array of characters, or 0
    fn_str_offset: i64 = -1,
    fn_str_slice: i64 = -1,
    fn_str_index_of: i64 = -1,
    fn_fast_str_trim: i64 = -1,
    fn_fast_decode_uri: i64 = -1,
    fn_decode_uri_range: i64 = -1,
    fn_trim_lower_range: i64 = -1,
    fn_sb_init: i64 = -1,
    fn_sb_grow: i64 = -1,
    fn_sb_push_bytes: i64 = -1,
    fn_sb_push_val: i64 = -1,
    fn_sb_push_replace: i64 = -1,
    fn_sb_finish: i64 = -1,
    const_lit_globals: i64[>..] = [],

    // Object, Array, Function, Class, Iteration helpers.
    fn_new_obj: i64 = -1,
    fn_borrow_arrow: i64 = -1,
    fn_borrow_literal: i64 = -1,
    fn_get_push: i64 = -1,
    push_site: i64 = 0,     // inline cache of fn_get_push for objects with their own method
    g_push_offset: i64 = -1,
    g_push_fn: i64 = -1,
    fn_checked_push: i64 = -1,
    fn_checked_stringify: i64 = -1,
    fn_new_literal: i64 = -1,
    fn_literal_field: i64 = -1,
    g_enum_at: i64 = -1,    // place of the last name that a for...in loop got, in bytes
    fn_record_slot: i64 = -1,
    fn_expand_record: i64 = -1,
    fn_new_record: i64 = -1,
    fn_record_field: i64 = -1,
    fn_callback_call: i64 = -1,
    fn_array_callbacks: i64 = -1,
    fn_array_bound: i64 = -1,
    fn_array_species: i64 = -1,
    fn_new_arr: i64 = -1,
    fn_arr_push: i64 = -1,
    fn_arr_get: i64 = -1,
    fn_arr_resize: i64 = -1,
    fn_arr_set: i64 = -1,
    fn_arr_room: i64 = -1,
    fn_arr_spread: i64 = -1,
    fn_arr_slice: i64 = -1,
    fn_typed_index: i64 = -1,
    fn_typed_length: i64 = -1,
    fn_prop_bucket: i64 = -1,
    fn_prop_scan: i64 = -1,
    fn_prop_find_own: i64 = -1,
    fn_byte_encode: i64 = -1,
    fn_byte_decode: i64 = -1,
    fn_create_data: i64 = -1,
    fn_prop_append: i64 = -1,
    fn_prop_def_raw: i64 = -1,
    fn_define_private: i64 = -1,
    fn_private_slot: i64 = -1, // (object, key, site or 0) -> address of the value, or 0
    fn_private_get: i64 = -1,  // (receiver, key, site or 0) -> value
    fn_private_set: i64 = -1,  // (receiver, key, value, site or 0) -> value
    private_names: i64 = 0,    // counts down the numbers of private names
    fn_index_key: i64 = -1,
    fn_order_keys: i64 = -1,
    fn_get_receiver: i64 = -1,
    fn_proxy_check: i64 = -1,
    fn_cached_get: i64 = -1,
    fn_named_get: i64 = -1, // property read by static name without a site
    fn_ic_get: i64 = -1,
    fn_length_get: i64 = -1,
    fn_byte_length_get: i64 = -1,
    g_u8_keys: i64 = -1,
    u8_set_key: i64 = 0,
    fn_prop_get: i64 = -1,
    fn_index_read: i64 = -1,
    fn_negate: i64 = -1,
    fn_complement: i64 = -1,
    fn_new_arguments: i64 = -1,
    fn_index_write: i64 = -1,
    fn_getter_call: i64 = -1,
    fn_prop_set: i64 = -1,
    fn_prop_del: i64 = -1,
    fn_copy_properties: i64 = -1,
    fn_own_attributes: i64 = -1,
    fn_enum_begin: i64 = -1,
    fn_enum_next: i64 = -1,
    fn_iter_guard: i64 = -1,
    fn_iter_value: i64 = -1,
    fn_gen_step: i64 = -1, // generator address -> next value, or JS_HOLE at the end
    fn_array_source: i64 = -1, // value -> address of an array whose iteration runs no JS, or 0
    fn_get_iterator: i64 = -1,
    fn_rest_arr: i64 = -1,     // (argv, argc, first) -> array of the arguments from first on
    fn_copy_dense: i64 = -1,   // array address -> new array, or 0 when it has holes
    fn_iter_step: i64 = -1,
    fn_collect_iter: i64 = -1,
    fn_iter_to_arr: i64 = -1,
    fn_new_method: i64 = -1,
    fn_new_ordinary: i64 = -1,
    fn_new_fn: i64 = -1,
    fn_install_methods: i64 = -1,
    fn_lazy_method: i64 = -1,
    fn_lazy_own: i64 = -1,
    fn_expand_function: i64 = -1,
    fn_install_method: i64 = -1,
    fn_named_intrinsic: i64 = -1,
    fn_call: i64 = -1,
    fn_call_spread: i64 = -1,
    fn_function_realm: i64 = -1,
    fn_prototype_get: i64 = -1, // the `prototype` property of a constructor
    fn_new: i64 = -1,
    fn_new_spread: i64 = -1,
    fn_class_init: i64 = -1,
    fn_super_call: i64 = -1,
    fn_global_get: i64 = -1,
    fn_global_set: i64 = -1,
    fn_global_decl: i64 = -1,
    fn_global_typeof: i64 = -1,

    // BigInt, JSON, RegExp, Promise, Realm, Builtins.
    fn_big_new: i64 = -1,
    fn_big_neg: i64 = -1,
    fn_big_cmp: i64 = -1,
    fn_big_sub: i64 = -1,
    fn_big_add: i64 = -1,
    fn_big_and: i64 = -1,
    fn_big_or: i64 = -1,
    fn_big_xor: i64 = -1,
    fn_big_mul: i64 = -1,
    fn_big_pow: i64 = -1,
    fn_big_norm: i64 = -1,
    fn_big_divmod: i64 = -1,
    fn_big_shift: i64 = -1,
    fn_big_narrow: i64 = -1,
    fn_big_number: i64 = -1,
    fn_big_double: i64 = -1,
    fn_big_convert: i64 = -1,
    fn_big_compare: i64 = -1,
    fn_bigint_from_str: i64 = -1,
    fn_bigint_from_i64: i64 = -1,
    fn_bigint_to_str: i64 = -1,
    fn_json_grow: i64 = -1,
    fn_json_write_str: i64 = -1,
    fn_json_check_record: i64 = -1,
    fn_json_append: i64 = -1,
    fn_json_plain: i64 = -1,
    fn_json_stream_val: i64 = -1,
    fn_sb_write_u32: i64 = -1,
    fn_json_str_utf16_len: i64 = -1,
    fn_json_trim_str_utf16_len: i64 = -1,
    fn_str_trim_utf16_len: i64 = -1,
    fn_json_keys: i64 = -1,
    fn_json_scalar: i64 = -1,
    fn_json_options: i64 = -1,
    fn_json_revive: i64 = -1,
    fn_json_prepare: i64 = -1,
    fn_json_stringify: i64 = -1,
    fn_json_string: i64 = -1,
    fn_json_parse_shape: i64 = -1,
    fn_json_parse_val_fast: i64 = -1,
    fn_json_parse_arr_fast: i64 = -1,
    fn_json_parse_try: i64 = -1,
    fn_json_save_shape: i64 = -1,
    fn_json_parse_inner: i64 = -1,
    fn_json_parse: i64 = -1,
    fn_regex_escape: i64 = -1,
    fn_regex_dispatch: i64 = -1,
    fn_rx_match: i64 = -1,
    fn_rx_split: i64 = -1,
    fn_rx_units: i64 = -1,
    fn_rx_slice: i64 = -1,
    fn_rx_compile: i64 = -1,
    fn_rx_case: i64 = -1,
    fn_rx_set: i64 = -1,
    fn_rx_atom: i64 = -1,
    fn_rx_members: i64 = -1,
    fn_rx_first: i64 = -1,
    fn_rx_run: i64 = -1,
    fn_rx_member: i64 = -1,
    fn_rx_find: i64 = -1,
    fn_rx_native: i64 = -1, // (pattern, text, start) -> like rx_run, or -1
    fn_regex_literal: i64 = -1,
    fn_rx_step: i64 = -1,
    fn_rx_record: i64 = -1,
    fn_rx_byte: i64 = -1,
    fn_rx_expand: i64 = -1,
    fn_rx_replace: i64 = -1,
    fn_rx_property: i64 = -1,
    fn_regex_replace: i64 = -1,
    fn_repl_template: i64 = -1,
    fn_join_fragments: i64 = -1,
    fn_regex_methods: i64 = -1,
    fn_regex_new: i64 = -1,
    fn_regex_exec: i64 = -1,
    fn_promise_static: i64 = -1,
    fn_promise_new: i64 = -1,
    fn_promise_react: i64 = -1,
    fn_promise_resolve_val: i64 = -1,
    fn_promise_reject_val: i64 = -1,
    fn_promise_then: i64 = -1,
    fn_promise_fulfill: i64 = -1,
    fn_promise_drain: i64 = -1,
    fn_await: i64 = -1,
    fn_init_realm: i64 = -1,
    fn_zoned_parse: i64 = -1,
    g_lf_proto: i64 = -1,
    g_pr_proto: i64 = -1,
    g_rtf_proto: i64 = -1,
    g_df_proto: i64 = -1,
    g_dn_proto: i64 = -1,
    g_segments_proto: i64 = -1,
    g_seg_iter_proto: i64 = -1,
    g_seg_proto: i64 = -1,
    g_dtf_proto: i64 = -1,
    fn_lf: i64 = -1,
    fn_pr: i64 = -1,
    fn_rtf: i64 = -1,
    fn_df_item: i64 = -1,
    fn_df: i64 = -1,
    fn_dn: i64 = -1,
    fn_seg_step: i64 = -1,
    fn_seg: i64 = -1,
    fn_dtf: i64 = -1,
    fn_dtf_zone: i64 = -1,
    fn_dtf_project: i64 = -1,
    fn_dtf_emit: i64 = -1,
    fn_dtf_value: i64 = -1,
    g_nf_proto: i64 = -1,
    fn_nf: i64 = -1,
    fn_nf_decimal: i64 = -1,
    fn_plural_category: i64 = -1,
    fn_nf_round: i64 = -1,
    fn_nf_emit: i64 = -1,
    fn_nf_render: i64 = -1,
    fn_loc_field: i64 = -1,
    g_collator_proto: i64 = -1,
    fn_collator: i64 = -1,
    fn_collator_key: i64 = -1,
    fn_collator_cmp: i64 = -1,
    g_locale_proto: i64 = -1,
    fn_loc_max: i64 = -1,
    fn_loc_info: i64 = -1,
    fn_loc_parts: i64 = -1,
    fn_loc_option: i64 = -1,
    fn_locale: i64 = -1,
    fn_loc_lookup: i64 = -1,
    fn_loc_alias: i64 = -1,
    fn_loc_join: i64 = -1,
    fn_loc_insert: i64 = -1,
    fn_loc_finish: i64 = -1,
    fn_loc_base: i64 = -1,
    fn_loc_canon: i64 = -1,
    fn_loc_list: i64 = -1,
    fn_zone_table: i64 = -1,
    fn_zone_lookup: i64 = -1,
    fn_zone_primary: i64 = -1,
    fn_zone_name: i64 = -1,
    fn_zone_query: i64 = -1,
    fn_zone_wall: i64 = -1,
    fn_zone_offset: i64 = -1,
    fn_offset_ns: i64 = -1,
    fn_instant_format: i64 = -1,
    fn_zoned: i64 = -1,
    fn_duration: i64 = -1,
    fn_plain: i64 = -1,
    fn_plain_parse: i64 = -1,
    fn_instant_parse: i64 = -1,
    fn_hebrew_elapsed: i64 = -1,
    fn_hebrew_start: i64 = -1,
    fn_cal_reference: i64 = -1,
    fn_pingqi: i64 = -1,
    fn_cal_info: i64 = -1,
    fn_cal_map: i64 = -1,
    fn_cal_start: i64 = -1,
    fn_cal_decode: i64 = -1,
    fn_date_parse: i64 = -1,
    fn_date: i64 = -1,
    fn_call_builtin: i64 = -1,
    builtin_symbols: u8[>..] = [],

    // Compiled JS function Wasm indices & table slots (indexed by IrFunc ID).
    js_wasm_funcs: i64[>..] = [],
    function_sources: i64 = 0,
    // Source text sits in the passive segment, except in split builds,
    // whose chunks install their own text.
    passive_sources: bool = false,
    empty_constructors: i64 = -1,
    js_table_slots: i64[>..] = [],
    // Byte offsets by upvalue and total capture bytes by function.
    capture_offsets: i64[>..] = [],
    capture_bytes: i64[>..] = [],
    direct_capture: bool[>..] = [],
    fn_new_cell: i64 = -1,
    capture_helpers: i64[>..] = [],
    // Direct register-arg fast-entry Wasm function index (-1 if ineligible) & arity (0..4).
    js_fast_funcs: i64[>..] = [],
    js_fast_arity: i64[>..] = [],
    // See src/invoke.goose: how to enter each function, its types by number
    // of parameters, and the shared code that takes an argument vector.
    js_entries: i64[>..] = [],
    ty_entries: i64[>..] = [],
    fn_method_find: i64 = -1,
    fn_method_note: i64 = -1,
    fn_method_is: i64 = -1,
    fn_text_case: i64 = -1,
    fn_fields_find: i64 = -1,
    fn_fields_fill: i64 = -1,
    fn_dense_find: i64 = -1,
    fn_dense_take: i64 = -1,
    fn_view_set: i64 = -1,
    fn_dense_slice: i64 = -1,
    entries: bool = false,  // some functions take register arguments
    js_hinted: bool[>..] = [], // whether calls enter the function without a test of its kind
    class_entries: bool = false,
    new_adapters: i64[>..] = [],
    super_adapters: i64[>..] = [],
    fn_instance: i64 = -1,
    derived_entries: bool = false, // some derived constructor can be entered with its arguments in registers
    fn_constructed: i64 = -1,
    // See src/targets.goose: heads of lists of functions by name, and for
    // each operation that is a call the name of its callee.
    target_first: i64[>..] = [],
    target_fids: i64[>..] = [],
    target_next: i64[>..] = [],
    call_names: i64[>..] = [],
    method_calls: i64[>..] = [],    // for a read of a method, the position of its call
    method_adapters: NamedAdapter[>..] = [],
    named_adapters: NamedAdapter[>..] = [],
    // O(1) inline cache globals (mut i32 property index on g_global_obj) indexed by atom ID (-1 if uncached).
    atom_glob_cache: GlobalSlot[>..] = [],

    // Static string memory layout (pointer to string header in linear memory, by atom ID).
    atom_ptr: i64[>..] = [],
    char_strs: i64 = 0, // the text of each ASCII character, at 16 bytes per code
    const_table_ptr: i64[>..] = [],
    record_shapes: i64[>..] = [],
    field_shapes: i64[>..] = [],
    field_offsets: i64[>..] = [],
    static_fills: u8[>..] = [],
    // Static raw print-line memory layout: offset & byte length (for direct WASI print fast path).
    print_lit_ptr: i64[>..] = [],
    print_lit_len: i64[>..] = [],
    data_end: i64 = MEM_DATA_START,
    arg_stack_base: i64 = 0,
    heap_start: i64 = 0,
}

fn rt_align8(n: i64) -> i64 { return (n + 7) & (-8); }
fn rt_align16(n: i64) -> i64 { return (n + 15) & (-16); }

// Allocate a static JS string object `[len: i32, hash: i32, bytes...]` in linear memory data section.
fn rt_static_str(wm: WasmModule&, rt: RtPlan&, m: Model&, s: const u8[:]) -> i64 {
    let atom = model_intern(m, s);
    return rt_static_str_atom(wm, rt, m, atom);
}

fn rt_static_str_atom(wm: WasmModule&, rt: RtPlan&, m: const Model&, atom: i64) -> i64 {
    if rt.atom_ptr.len < m.atoms.len {
        rt.atom_ptr.resize(m.atoms.len, 0);
    }
    if atom < 0 || atom >= m.atoms.len { return 0; }
    if rt.atom_ptr[atom] != 0 { return rt.atom_ptr[atom]; }
    let bytes = model_atom_bytes(m, atom);
    if rt.char_strs == 0 {
        rt.char_strs = rt_align8(rt.data_end);
        rt.data_end = rt.char_strs + 128 * 16;
    }
    let single = bytes.len == 1 && bytes[0] < 128;
    let ptr = if single { rt.char_strs + 16 * (bytes[0] as i64) } else { rt_align8(rt.data_end) };
    var flags: i64 = STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN;
    var u16_len: i64 = 0;
    for b in bytes {
        if b >= 128 { flags &= ~STR_FLAG_ASCII; }
        if b < 32 || b == 34 || b == 92 || b == 237 { flags &= ~STR_FLAG_JSON_CLEAN; }
        if (b & 192) != 128 {
            u16_len += 1;
            if (b & 248) == 240 { u16_len += 1; }
        }
    }
    if u16_len < 536870912 { flags |= STR_FLAG_UTF16_LEN | (u16_len << 3); }
    wm_add_string(wm, ptr, flags as u64, bytes, bytes.len < 4096);
    if bytes.len >= 4096 {
        // Keep long runs out of the Wasm data section. Reconstruct the
        // exact bytes in the original address range before realm setup.
        var start: i64 = 0;
        var pos: i64 = 0;
        while pos < bytes.len {
            let from = pos;
            let value = bytes[pos];
            pos += 1;
            while pos < bytes.len && bytes[pos] == value { pos += 1; }
            if pos - from < 4096 { continue; }
            wm_add_data(wm, ptr + 8 + start, bytes[start..from]);
            w_i32_const(rt.static_fills, ptr + 8 + from);
            w_i32_const(rt.static_fills, value);
            w_i32_const(rt.static_fills, pos - from);
            w_memory_fill(rt.static_fills);
            start = pos;
        }
        wm_add_data(wm, ptr + 8 + start, bytes[start..]);
    }
    rt.atom_ptr[atom] = ptr;
    if !single { rt.data_end = rt_align8(ptr + 8 + bytes.len); }
    return ptr;
}

// Allocate raw `text + "\n"` in linear memory for zero-overhead WASI print fast path!
fn rt_static_print_line(wm: WasmModule&, rt: RtPlan&, m: const Model&, atom: i64) -> i64, i64 {
    if rt.print_lit_ptr.len < m.atoms.len {
        rt.print_lit_ptr.resize(m.atoms.len, 0);
        rt.print_lit_len.resize(m.atoms.len, 0);
    }
    if rt.print_lit_ptr[atom] != 0 {
        return rt.print_lit_ptr[atom], rt.print_lit_len[atom];
    }
    let bytes = model_atom_bytes(m, atom);
    let ptr = rt_align8(rt.data_end);
    var seg: u8[>..] = [];
    seg.append(bytes);
    seg.push('\n');
    wm_add_data(wm, ptr, seg[..]);
    rt.print_lit_ptr[atom] = ptr;
    rt.print_lit_len[atom] = seg.len;
    rt.data_end = rt_align8(ptr + seg.len);
    return ptr, seg.len;
}

// Emit inline Wasm code to push a tagged static string JSVal for `s`.
fn w_push_static_str(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, s: const u8[:]) {
    let ptr = rt_static_str(wm, rt, m, s);
    w_i64_const(b, TAG_STR | ptr);
}

fn w_push_static_str_atom(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: const Model&, atom: i64) {
    let ptr = rt_static_str_atom(wm, rt, m, atom);
    w_i64_const(b, TAG_STR | ptr);
}

fn w_big_tag(b: u8[>..]&) {
    w_i64_extend_i32_u(b); w_i64_const(b, TAG_BIG); w_i64_or(b);
}
fn w_big_ptr(b: u8[>..]&, loc: i64) {
    w_local_get(b, loc); w_i32_wrap_i64(b);
}

// Helper inside rt_call_builtin: load arg `idx` (or JS_UNDEF if idx >= argc).
// Assumes params: 0=bi, 1=this_val, 2=argv, 3=argc, 4=new_target.
fn w_bi_arg(b: u8[>..]&, idx: i64) {
    w_local_get(b, 3); w_i32_const(b, idx); w_i32_gt_u(b);
    w_if(b, WT_I64);
        w_local_get(b, 2); w_i64_load(b, idx * 8);
    w_else(b);
        w_i64_const(b, JS_UNDEF);
    w_end(b);
}

fn w_bi_case(b: u8[>..]&, id: i64) {
    w_local_get(b, 0); w_i32_const(b, id); w_i32_eq(b);
    w_if(b, WT_VOID);
}

// A weak string cursor must never survive reuse of its allocation.
fn w_heap_rewind(b: u8[>..]&, rt: const RtPlan&) {
    w_global_set(b, rt.g_heap_ptr);
    if rt.g_run_raw >= 0 {
        w_global_get(b, rt.g_run_ptr); w_global_get(b, rt.g_heap_ptr); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 0); w_global_set(b, rt.g_run_ptr);
            w_i32_const(b, 0); w_global_set(b, rt.g_run_limit);
            w_i32_const(b, 0); w_global_set(b, rt.g_run_base);
            w_i32_const(b, 0); w_global_set(b, rt.g_run_raw);
            w_i32_const(b, 0); w_global_set(b, rt.g_run_dirty);
        w_end(b);
    }
    w_global_get(b, rt.g_utf16_string); w_global_get(b, rt.g_heap_ptr); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_utf16_string); w_end(b);
    w_global_get(b, rt.g_rx_text); w_global_get(b, rt.g_heap_ptr); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_rx_text); w_end(b);
}

// Maintain the 256-byte alloc-time block index for any constant block size.
// Uses only one scratch local `tmp` and leaves `hdr` untouched.
fn w_gc_idx_const(b: u8[>..]&, rt: const RtPlan&, hdr: i64, size_const: i64, tmp: i64) {
    if rt.gc_idx == 0 { return; }
    if size_const <= 256 {
        // A <=256B block touches a 256B boundary iff ((hdr - 1) & 255) + size_const >= 256.
        w_local_get(b, hdr); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 255); w_i32_and(b);
        w_i32_const(b, size_const); w_i32_add(b); w_i32_const(b, 256); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, hdr); w_i32_const(b, 255); w_i32_add(b); w_i32_const(b, 8); w_i32_shr_u(b); w_local_tee(b, tmp);
            w_i32_const(b, GC_IDX_BUCKETS); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, tmp); w_i32_const(b, 2); w_i32_shl(b);
                w_local_get(b, hdr); w_i32_store(b, rt.gc_idx);
            w_end(b);
        w_end(b);
        return;
    }
    if size_const > 512 {
        // Three or more regions can start inside the block.
        w_local_get(b, hdr); w_i32_const(b, 255); w_i32_add(b); w_i32_const(b, 8); w_i32_shr_u(b); w_local_set(b, tmp);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, tmp); w_local_get(b, hdr); w_i32_const(b, size_const - 1); w_i32_add(b); w_i32_const(b, 8); w_i32_shr_u(b); w_i32_gt_u(b);
            w_local_get(b, tmp); w_i32_const(b, GC_IDX_BUCKETS); w_i32_ge_u(b); w_i32_or(b); w_br_if(b, 1);
            w_local_get(b, tmp); w_i32_const(b, 2); w_i32_shl(b); w_local_get(b, hdr); w_i32_store(b, rt.gc_idx);
            w_local_get(b, tmp); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, tmp); w_br(b, 0);
        w_end(b); w_end(b);
        return;
    }
    w_local_get(b, hdr); w_i32_const(b, 255); w_i32_add(b); w_i32_const(b, 8); w_i32_shr_u(b); w_local_tee(b, tmp);
    w_local_get(b, hdr); w_i32_const(b, size_const - 1); w_i32_add(b); w_i32_const(b, 8); w_i32_shr_u(b);
    w_i32_le_u(b);
    w_local_get(b, tmp); w_i32_const(b, GC_IDX_BUCKETS); w_i32_lt_u(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, tmp); w_i32_const(b, 2); w_i32_shl(b);
        w_local_get(b, hdr); w_i32_store(b, rt.gc_idx);
        w_local_get(b, tmp); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, tmp);
        w_local_get(b, hdr); w_i32_const(b, size_const - 1); w_i32_add(b); w_i32_const(b, 8); w_i32_shr_u(b);
        w_i32_le_u(b);
        w_local_get(b, tmp); w_i32_const(b, GC_IDX_BUCKETS); w_i32_lt_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, tmp); w_i32_const(b, 2); w_i32_shl(b);
            w_local_get(b, hdr); w_i32_store(b, rt.gc_idx);
        w_end(b);
    w_end(b);
}

// Maintain the 256-byte alloc-time block index for any dynamic block [hdr .. hdr + size_loc).
// Zero stores when the block stays inside one 256-byte bucket. Preserves `hdr` and `size_loc`.
fn w_gc_idx_range(b: u8[>..]&, rt: const RtPlan&, hdr: i64, size_loc: i64, tmp1: i64, tmp2: i64) {
    if rt.gc_idx == 0 { return; }
    w_local_get(b, hdr); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, tmp1);
    w_local_get(b, tmp1); w_local_get(b, size_loc); w_i32_add(b); w_local_tee(b, tmp2);
    w_i32_xor(b); w_i32_const(b, 255); w_i32_gt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, tmp1); w_i32_const(b, 8); w_i32_shr_u(b); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, tmp1);
        w_local_get(b, tmp2); w_i32_const(b, 8); w_i32_shr_u(b); w_local_set(b, tmp2);
        w_i32_const(b, GC_IDX_BUCKETS); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_i32_const(b, GC_IDX_BUCKETS - 1); w_local_get(b, tmp2);
            w_local_get(b, tmp2); w_i32_const(b, GC_IDX_BUCKETS - 1); w_i32_gt_u(b); w_select(b); w_local_set(b, tmp2);
            w_loop(b, WT_VOID);
                w_local_get(b, tmp1); w_i32_const(b, 2); w_i32_shl(b);
                w_local_get(b, hdr); w_i32_store(b, rt.gc_idx);
                w_local_get(b, tmp1); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, tmp1);
                w_local_get(b, tmp2); w_i32_le_u(b); w_br_if(b, 0);
            w_end(b);
        w_end(b);
    w_end(b);
}

fn w_gc_charge(b: u8[>..]&, rt: const RtPlan&) {
    w_global_get(b, rt.g_heap_ptr); w_global_get(b, rt.g_gc_end); w_i32_sub(b);
    w_global_get(b, rt.g_gc_reused); w_i32_add(b);
    if rt.g_run_raw >= 0 {
        w_i32_const(b, 0);
        w_global_get(b, rt.g_run_ptr); w_global_get(b, rt.g_run_base); w_i32_sub(b);
        w_global_get(b, rt.g_run_raw); w_select(b);
        w_i32_add(b);
    } else {
        w_global_get(b, rt.g_run_ptr); w_global_get(b, rt.g_run_base); w_i32_sub(b); w_i32_add(b);
    }
}

fn w_gc_due(b: u8[>..]&, rt: const RtPlan&) {
    w_gc_charge(b, rt); w_gc_job_limit(b, rt); w_i32_ge_u(b);
}

fn w_gc_job_limit(b: u8[>..]&, rt: const RtPlan&) {
    w_global_get(b, rt.g_gc_limit); w_i32_const(b, 1); w_i32_shl(b); w_i32_const(b, GC_JOB_MAX);
    w_global_get(b, rt.g_gc_limit); w_i32_const(b, GC_JOB_MAX / 2); w_i32_lt_u(b); w_select(b);
}

// Choose the next limit once the collector knows what is alive. The sweep
// has left the number of free bytes below the heap end in g_gc_limit.
fn w_gc_update_limit(b: u8[>..]&, rt: const RtPlan&, span: i64, limit: i64) {
    w_global_get(b, rt.g_gc_end); w_i32_const(b, rt.heap_start); w_i32_sub(b); w_local_tee(b, span);
    w_global_get(b, rt.g_gc_limit); w_i32_sub(b); w_i32_const(b, 1); w_i32_shl(b); w_local_set(b, limit);
    w_i32_const(b, GC_LOOP_MIN); w_local_get(b, limit); w_local_get(b, limit); w_i32_const(b, GC_LOOP_MIN); w_i32_lt_u(b); w_select(b); w_local_set(b, limit);
    w_i32_const(b, GC_LOOP_MAX); w_local_get(b, limit); w_local_get(b, limit); w_i32_const(b, GC_LOOP_MAX); w_i32_gt_u(b); w_select(b); w_local_set(b, limit);
    w_local_get(b, span); w_i32_const(b, 1); w_i32_shr_u(b); w_local_tee(b, span); w_local_get(b, limit);
    w_local_get(b, span); w_local_get(b, limit); w_i32_gt_u(b); w_select(b); w_global_set(b, rt.g_gc_limit);
}

// Recompute exact `g_run_ptr` threshold `g_gc_trip` at which loop GC becomes due.
// Called only on slow allocation paths (TLAB refill / run switch / raw alloc), turning
// every hot loop GC checkpoint into a single `g_run_ptr >= g_gc_trip` compare!
fn w_gc_update_trip(b: u8[>..]&, rt: const RtPlan&, tmp1: i64, tmp2: i64) {
    if rt.g_gc_trip < 0 { return; }
    w_global_get(b, rt.g_gc_limit); w_local_set(b, tmp1);
    // tmp2 = base_charge = (g_heap_ptr - g_gc_end) + g_gc_reused
    w_global_get(b, rt.g_heap_ptr); w_global_get(b, rt.g_gc_end); w_i32_sub(b);
    w_global_get(b, rt.g_gc_reused); w_i32_add(b); w_local_tee(b, tmp2);
    w_local_get(b, tmp1); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 0); w_global_set(b, rt.g_gc_trip);
    w_else(b);
        w_global_get(b, rt.g_run_ptr); w_i32_const(b, 0); w_i32_ne(b);
        if rt.g_run_raw >= 0 {
            w_global_get(b, rt.g_run_raw); w_i32_eqz(b); w_i32_and(b);
        }
        w_if(b, WT_VOID);
            // Active recycled run: trip = g_run_base + (limit - base_charge), clamped on u32 wrap.
            w_local_get(b, tmp1); w_local_get(b, tmp2); w_i32_sub(b);
            w_global_get(b, rt.g_run_base); w_i32_add(b); w_local_tee(b, tmp1);
            w_global_get(b, rt.g_run_base); w_i32_lt_u(b);
            w_if(b, WT_I32); w_i32_const(b, -1); w_else(b); w_local_get(b, tmp1); w_end(b);
            w_global_set(b, rt.g_gc_trip);
        w_else(b);
            w_i32_const(b, -1); w_global_set(b, rt.g_gc_trip);
        w_end(b);
    w_end(b);
}

// Keep names for a bounded prefix of the synchronous JS call stack.
// Depth counts all frames so unwinding through the limit is balanced.
const TRACE_FRAMES: i64 = 64; // that an error keeps
const TRACE_DEPTH: i64 = 1024; // of calls

// These weak references are valid only until the next collection.
// Nested checkouts, an observable dispatch or legacy arguments access
// prevent the suspended caller from releasing its records again.
fn w_cancel_batch(b: u8[>..]&, rt: const RtPlan&) {
    if rt.g_batch_owner >= 0 {
        w_i32_const(b, 0); w_global_set(b, rt.g_batch_owner);
        w_i32_const(b, 0); w_global_set(b, rt.g_batch_spare);
    }
}

fn w_publish_argument(b: u8[>..]&, rt: const RtPlan&) {
    if rt.g_borrowed >= 0 { w_i32_const(b, 0); w_global_set(b, rt.g_borrowed); }
}

fn w_trace_leave(b: u8[>..]&, rt: const RtPlan&) {
    w_global_get(b, rt.g_trace_depth); w_i32_const(b, 1); w_i32_sub(b); w_global_set(b, rt.g_trace_depth);
}

// ErrorData keeps a private copy of the active frame names. No JS getter
// or string conversion runs while constructing or inspecting the trace.
fn w_error_data(b: u8[>..]&, rt: const RtPlan&, obj: i64) {
    w_local_get(b, obj); w_i32_const(b, OK_ERR); w_i32_store(b, 0);
    w_local_get(b, obj);
    w_global_get(b, rt.g_trace_depth); w_i32_const(b, TRACE_FRAMES);
    w_global_get(b, rt.g_trace_depth); w_i32_const(b, TRACE_FRAMES); w_i32_lt_u(b); w_select(b);
    w_i32_const(b, 2); w_i32_shl(b); w_i32_store(b, 24);
    w_local_get(b, obj); w_local_get(b, obj); w_i32_load(b, 24); w_call(b, rt.fn_alloc); w_i32_store(b, 28);
    w_local_get(b, obj); w_i32_load(b, 28); w_i32_const(b, rt.trace_base);
    w_local_get(b, obj); w_i32_load(b, 24); w_memory_copy(b);
}

fn w_gc_kind(b: u8[>..]&, ptr: i64, kind: i64) {
    for i in 2 { w_local_get(b, ptr); w_i32_const(b, 8); w_i32_sub(b); }
    w_i32_load(b, 0); w_i32_const(b, kind); w_i32_or(b); w_i32_store(b, 0);
}

// Cached blocks are never garbage and may hold anything, so the collector
// keeps them without reading them. Remember where they are: a collection
// that uses the allocation-time index does not walk the heap to find them.
fn w_gc_cached(b: u8[>..]&, rt: const RtPlan&, ptr: i64) {
    w_gc_kind(b, ptr, GC_CACHED);
    if rt.gc_cached == 0 { return; }
    w_i32_const(b, rt.gc_cached); w_i32_load(b, 0); w_i32_const(b, GC_CACHED_MAX); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_i32_const(b, rt.gc_cached); w_i32_load(b, 0); w_i32_const(b, 2); w_i32_shl(b);
        w_local_get(b, ptr); w_i32_const(b, 8); w_i32_sub(b); w_i32_store(b, rt.gc_cached + 4);
        w_i32_const(b, rt.gc_cached);
        w_i32_const(b, rt.gc_cached); w_i32_load(b, 0); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
    w_else(b);
        w_i32_const(b, 1); w_global_set(b, rt.g_gc_idx_dirty);
    w_end(b);
}

// Tables that most instances never read stay in the passive segment. The
// first use copies one into a cached heap block, so an idle instance and
// its snapshot do not carry it. Returns the address of a static record:
// +0 heap copy or zero, +4 offset in the segment, +8 byte count.
fn rt_lazy_table(wm: WasmModule&, rt: RtPlan&, bytes: const u8[:]) -> i64 {
    let cell = rt_align8(rt.data_end);
    var record: u8[>..] = [];
    for v in [wm.passive_bytes.len, bytes.len] {
        for i in 4 { record.push(((v >> (8 * i)) & 255) as! u8); }
    }
    wm_add_data(wm, cell + 4, record[..]);
    rt.data_end = cell + 16;
    wm.passive_bytes.append(bytes);
    return cell;
}

fn emit_lazy_table(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    if wm.passive_bytes.len == 0 {
        // Nothing calls this, and memory.init needs a segment to validate.
        w_unreachable(b);
        wm_set_func_body(wm, rt.fn_lazy_table, 0, 0, 0, b[..]);
        return;
    }
    w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 1);
    w_if(b, WT_VOID); w_local_get(b, 1); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_load(b, 8); w_call(b, rt.fn_alloc); w_local_tee(b, 1);
    w_local_get(b, 0); w_i32_load(b, 4); w_local_get(b, 0); w_i32_load(b, 8); w_memory_init(b);
    w_gc_cached(b, rt, 1);
    w_local_get(b, 0); w_local_get(b, 1); w_i32_store(b, 0);
    w_local_get(b, 1);
    wm_set_func_body(wm, rt.fn_lazy_table, 1, 0, 0, b[..]);
}

// Push the address of a byte in a lazy table. This may allocate.
fn w_lazy_table(b: u8[>..]&, rt: const RtPlan&, cell: i64, offset: i64) {
    w_i32_const(b, cell); w_call(b, rt.fn_lazy_table);
    if offset != 0 { w_i32_const(b, offset); w_i32_add(b); }
}

fn w_touch_intrinsic(b: u8[>..]&, rt: const RtPlan&, obj: i64) {
    if rt.g_intrinsic_dirty >= 0 {
        w_local_get(b, obj); w_i32_load(b, 20); w_i32_const(b, OF_INTRINSIC); w_i32_and(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_global_set(b, rt.g_intrinsic_dirty); w_end(b);
    }
}

fn w_touch_intrinsic_entry(b: u8[>..]&, rt: const RtPlan&, obj: i64, entry: i64) {
    if rt.g_intrinsic_dirty >= 0 {
        w_local_get(b, obj); w_i32_load(b, 20); w_i32_const(b, OF_INTRINSIC); w_i32_and(b);
        w_local_get(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_INTRINSIC); w_i32_and(b);
        w_i32_or(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_global_set(b, rt.g_intrinsic_dirty); w_end(b);
    }
}
