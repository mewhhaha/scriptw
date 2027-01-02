// Spec & Lowering IR for Scriptw: structured, typed intermediate representation
// sitting between ECMAScript lowering and WebAssembly binary emission.
import std;
import model;
import ast;
import resolve;

// IR opcodes.
const IR_NOP: i64 = 0;
const IR_UNDEF: i64 = 1;
const IR_NULL: i64 = 2;
const IR_BOOL: i64 = 3;         // a = 0/1
const IR_NUM: i64 = 4;          // num = f64
const IR_STR: i64 = 5;          // a = atom
const IR_BIGINT: i64 = 6;       // a = atom
const IR_REGEX: i64 = 7;        // a = pat_atom, b = flags_atom
const IR_TDZ_VAL: i64 = 8;

const IR_POP: i64 = 10;
const IR_DUP: i64 = 11;

// For LOCAL_GET and LOCAL_SET, b = 1 brackets a discarded local += statement.
const IR_LOCAL_GET: i64 = 15;   // a = local slot
const IR_LOCAL_SET: i64 = 16;   // a = local slot (consumes value)
const IR_LOCAL_TEE: i64 = 17;   // a = local slot (leaves value), b = instruction count of guarded replacements, c = replacement table offset, -1 first split, -2-index private split
const IR_CELL_NEW: i64 = 18;    // a = module slot + 1, b = private group size, c = local binding + 1 when eligible for capture analysis
const IR_CELL_GET: i64 = 19;    // a = local slot holding cell ptr, b = CELL_* mode -> pushes JSVal
const IR_CELL_SET: i64 = 20;    // a = local slot holding cell ptr, consumes val
const IR_UPVAL_GET: i64 = 21;   // a = upval idx, b = CELL_* mode -> pushes JSVal
const IR_UPVAL_SET: i64 = 22;   // a = upval idx, consumes val
// Reads of a cell whose text grows in place (opt_cell_appends).
const CELL_ESCAPE: i64 = 1;     // the value leaves the cell, which no longer owns it
const CELL_LEND: i64 = 2;       // the left operand of an append to the same cell
const CELL_PEEK: i64 = 3;       // only its length is read
const IR_CHECK_TDZ: i64 = 23;   // top JSVal -> checks not TDZ, passes through
const IR_GLOBAL_GET: i64 = 24;  // a = atom
const IR_GLOBAL_SET: i64 = 25;  // a = atom, b = strict (0/1)
const IR_GLOBAL_DECL: i64 = 26; // a = atom (declares var on global if absent)
const IR_GLOBAL_TYPEOF: i64 = 27; // a = atom (returns undefined if missing, never throws)
const IR_GLOBAL_DEL: i64 = 28;  // a = atom -> pushes bool

const IR_THIS: i64 = 30;
const IR_NEW_TARGET: i64 = 31;
const IR_ARG_GET: i64 = 32;     // a = arg index -> pushes JSVal (undefined if oob)
const IR_ARG_COUNT: i64 = 33;   // pushes the number of arguments from a on
const IR_REST_ARR: i64 = 34;    // a = start index -> pushes Array of remaining args
const IR_WITH_OBJECT: i64 = 37; // ToObject for with
const IR_WITH_HAS: i64 = 38; // a = atom, [receiver] -> i32
const IR_MAP_ARG: i64 = 36; // consume arguments object, a = index, b = parameter cell slot
const IR_ARGUMENTS_OBJ: i64 = 35; // pushes arguments array-like object

// Operators.
const IR_ADD: i64 = 40;        // a = destination slot + 1 for discarded local +=
const IR_SUB: i64 = 41;
const IR_MUL: i64 = 42;
const IR_DIV: i64 = 43;
const IR_MOD: i64 = 44;
const IR_EXP: i64 = 45;
const IR_SHL: i64 = 46;
const IR_SAR: i64 = 47;
const IR_SHR: i64 = 48;
const IR_BAND: i64 = 49;
const IR_BOR: i64 = 50;
const IR_BXOR: i64 = 51;
const IR_EQ: i64 = 52;
const IR_NE: i64 = 53;
const IR_SEQ: i64 = 54;
const IR_SNE: i64 = 55;
const IR_LT: i64 = 56;
const IR_LE: i64 = 57;
const IR_GT: i64 = 58;
const IR_GE: i64 = 59;
const IR_IN: i64 = 60;
const IR_INSTANCEOF: i64 = 61;
const IR_NEG: i64 = 62;
const IR_POS: i64 = 63;
const IR_NOT: i64 = 64;
const IR_BITNOT: i64 = 65;
const IR_TYPEOF: i64 = 66;
const IR_TO_BOOL: i64 = 67;     // JSVal -> i32 (0/1) on Wasm stack (used right before IF/BR_IF)
const IR_IS_NULLISH: i64 = 68;  // JSVal -> i32 (0/1)
const IR_IS_UNDEF: i64 = 69;    // JSVal -> i32 (0/1)
const IR_TO_NUM: i64 = 70;
const IR_TO_STR: i64 = 71;
const IR_INC_VAL: i64 = 72;     // JSVal -> ToNumber(v) + 1
const IR_DEC_VAL: i64 = 73;     // JSVal -> ToNumber(v) - 1

// Objects, arrays, properties, iteration.
const IR_PROJECT_OBJ: i64 = 203; // shape for a guard miss, no operand
const IR_PROJECT_CALL: i64 = 204; // [callee, receiver] -> [field], b = target, c = projection
// A pair reserves two independently collectible objects in one allocation.
// a = field count of the other record, b/c = this record's key range.
// Negative pair a encodes -1 minus the private batch plan index.
// Negative child a encodes -1 minus the outer field count when the
// batch allocation site has already initialized the child header.
const IR_RECORD_PAIR: i64 = 200;
const IR_RECORD_CHILD: i64 = 201;
const IR_NEW_OBJ: i64 = 80;     // a = capacity (negative for a borrowed argument), b/c = ordered record key range (zero count for generic objects)
const IR_TEMPLATE: i64 = 150; // a = cooked/raw atom pairs, b = segment count, c = cache upvalue + 1 or 0 for static
// a = capacity hint, b = batch plan + 1, c = private input local + 1
// for a result capacity hint. Zero denotes an absent batch operand.
// For a counted copy, negative b encodes -(start local + 1) and c is the end local.
const IR_NEW_ARR: i64 = 81;
const IR_ARR_PUSH: i64 = 82;    // [arr, val] -> [arr]
const IR_ARR_HOLE: i64 = 83;    // [arr] -> [arr]
const IR_ARR_SPREAD: i64 = 84;  // [arr, iter] -> [arr]
// PROP_GET b=1 checks a private batch push slot before the initializer.
// PROP_GET/SET c=1 accesses an already resolved object environment binding.
// GET b < 0 selects a split result, 1 selects private push. Higher
// values identify the receiver. SET keeps strictness in b and uses
// negative c for a guarded record hint.
const PROP_STRING: i64 = 2;
const PROP_ARRAY: i64 = 3;
const PROP_LENT: i64 = 3;       // not "length": the left operand of an append to the same field
const PROP_RECORD: i64 = 4;     // PROP_RECORD + first key << 16 + number of keys
const IR_PROP_GET: i64 = 85;    // a = atom; [obj] -> [val]
const IR_PROP_SET: i64 = 86;    // a = atom, b = strict; [obj, val] -> [val]
const IR_PROP_DEL: i64 = 87;    // a = atom; [obj] -> [bool]
const IR_ELEM_GET: i64 = 88;    // [obj, key] -> [val], a=1 for a confined constant record, b=1 for loop reads
const IR_ELEM_SET: i64 = 89;    // b = strict, c = 1 inside a loop; [obj, key, val] -> [val]
const IR_ELEM_DEL: i64 = 90;    // [obj, key] -> [bool]
// For property, element and accessor definitions, b = 1 marks a non-enumerable class method.
const IR_DEF_PROP: i64 = 91;    // a = atom, c = 1 for a fresh record field, b = -1-index for paired stores; [obj, val] -> [obj]
const IR_DEF_ELEM: i64 = 92;    // [obj, key, val] -> [obj]
const IR_DEF_ACCESSOR: i64 = 93;// a = kind (0=get, 1=set); [obj, key, fn] -> [obj]
const IR_OBJ_SPREAD: i64 = 94;  // [dst, src] -> [dst]
const IR_SET_PROTO: i64 = 95;   // [obj, proto] -> [obj]
const IR_GET_PROTO: i64 = 96;   // [obj] -> [proto]
const IR_ENUM_BEGIN: i64 = 97; // [value] -> [for-in state]
const IR_MODULE_REGISTER: i64 = 155; // closure -> () with unit id, initial state
const IR_MODULE_EXPORT: i64 = 156; // unit, public name, cell slot or encoded namespace
const IR_MODULE_GET: i64 = 157; // push namespace or import.meta
const IR_MODULE_LOAD: i64 = 158; // evaluate static dependency
// Decoration takes value, decorator and receiver, kind, name, key,
// static/private flags, extra initializer list and field transform list.
const IR_DECORATE: i64 = 164;
const IR_INITIALIZERS: i64 = 165; // [value, receiver, list] -> value (a=1 for transforms)
const IR_EVAL_REGISTER: i64 = 182; // a = text atom, stack: [closure or null for SyntaxError] -> []
const IR_EVAL_UNMATCHED: i64 = 183; // reject unmatched source, a = first eval argument local or -1 for a constructor
const IR_SOURCE_UNIT: i64 = 190; // string -> i32 match against prefix, suffix and code-unit bitmap
// Optional invariant callback check: a = local, b = guarded IR_CALL position.
const IR_ITER_GUARD: i64 = 202; // [next, iterator] -> [i64 ordinary source pointer or zero]
const IR_ITER_STEP: i64 = 192; // [next, iterator] -> [i32 done], a = value local, b = guard local, c = private batch candidate
const IR_SOURCE_REGEX: i64 = 191; // checked literal source -> new RegExp
const IR_SOURCE_HASH: i64 = 187; // value -> masked i64 hash, a = mask
const IR_SOURCE_BUCKET: i64 = 188; // masked hash -> i32 test against bucket a
const IR_BOUND_TARGET: i64 = 185; // function -> bound target or undefined, a = required stored arity
const IR_BOUND_ARGS: i64 = 186; // checked bound function -> private argument array
const IR_SOURCE_LIST: i64 = 184; // [array-like] -> dense argument snapshot, a = allow nullish
const IR_SOURCE_STRINGS: i64 = 189; // convert a private dense list in place, a = receiver prefix
const IR_LIST_ARG: i64 = 181; // internal dense arguments array -> item a, undefined if missing, length if a = -1
const IR_SOURCE_PROTO: i64 = 180; // a = kind, b = newTarget local, c = closure local
const IR_SCRIPT_LEXICAL: i64 = 179; // a = atom, b = const, c = check only
const IR_SOURCE_ENTER: i64 = 176; // a = kind, b = callee local, c = receiver local, pushes saved realm
const IR_SOURCE_RESTORE: i64 = 177; // consumes saved realm
const IR_SHADOW_VALUE: i64 = 178; // transfer a result into the restored caller realm
const IR_SWAP: i64 = 175; // [value, receiver] -> [receiver, value]
const IR_EVAL_ENV: i64 = 172; // [] -> hidden variable environment
const IR_EVAL_DECLARE: i64 = 173; // [environment] -> [], a = binding name, b bits 1 = function, 2 = check only
const IR_ENV_THIS: i64 = 174; // [environment] -> with receiver or undefined
const IR_SOURCE_MATCH: i64 = 170; // [callee] -> i32 intrinsic identity, b = 1 original realm, 0 current, -1 unequal, c = optional newTarget local + 1
const IR_REALM_GLOBAL: i64 = 171; // [] -> global this value
const IR_GLOBAL_HAS: i64 = 169; // a = atom, test binding before RHS evaluation
const IR_AGENT_YIELD: i64 = 168; // [] -> promise resolved on the next worker turn
const IR_AGENT_START: i64 = 167; // [callee, receiver, source, entry, ...parameters] -> result
const IR_LITERAL_ARRAY: i64 = 166; // a = literal start, b = length, c = row width (0 for flat)
const IR_MODULE_READY: i64 = 163; // end of graph setup, before running entry code
const IR_SET_RECEIVER: i64 = 162; // base, key, value, receiver -> value
const IR_MODULE_DATA: i64 = 161; // push default value from a data module
const IR_MODULE_ARM: i64 = 160; // activate deferred namespace after linking
const IR_DYNAMIC_IMPORT: i64 = 159; // [specifier, options] -> Promise
const IR_RESOURCE_BEGIN: i64 = 152; // [] -> [capability]
const IR_RESOURCE_ADD: i64 = 153;   // [capability, value] -> [value], a = hint
const IR_RESOURCE_END: i64 = 154;   // [capability, completion kind, value] -> [promise or undefined]
const IR_ENUM_NEXT: i64 = 151; // [for-in state] -> [key or undefined]
const IR_ITER_TO_ARR: i64 = 98; // [iterable] -> [array of items]
const IR_ARR_SLICE: i64 = 99;   // a = start_idx; [arr] -> [sub_arr]
const IR_OBJ_REST: i64 = 100;   // [src, excluded_arr] -> [rest_obj]

// Functions, closures, calls, classes.
const IR_CLOSURE: i64 = 105;    // a = fid, b = 0 (plain), -1 (class constructor), or home local + 1, c = atom + 1, 0 for function name or -(local + 1) for computed key
const CALL_LINK: i64 = -3; // append a record to an unobservable batch
const CALL_BUFFER: i64 = -4; // consume an unaliased result's buffer property
const CALL_BATCH: i64 = -5; // CALL_BATCH - plan index, guarded consumer
const CALL_PUSH: i64 = -2; // direct single-element push candidate
const CALL_STRINGIFY: i64 = -1; // verify the consumer before passing a private record
const CALL_BORROW: i64 = 2; // 2..5, record argument 0..3
const CALL_BORROW_ARROW: i64 = 6; // 6..9, arrow argument 0..3
const IR_BORROW_ARROW: i64 = 196; // same operands as IR_CLOSURE, private to a guarded call
const IR_CALL: i64 = 106;       // a = argc, b = target hint, c = 1 for tail position or a CALL_* mode; stack: [callee, this_val, arg0..argN-1] -> [res]
const IR_CLOSURE_ENV: i64 = 193; // a = function id, produces only the private environment
const IR_CALL_DIRECT: i64 = 194; // IR_CALL with a proven environment and exact fid in b
const IR_ARRAY_CALL: i64 = 195; // guarded method call with callback environment, b = arrow fid
const IR_CALL_SPREAD: i64 = 107;// stack: [callee, this_val, args_arr] -> [res]
const IR_NEW: i64 = 108;        // a = argc; stack: [callee, arg0..argN-1] -> [obj]
const IR_NEW_SPREAD: i64 = 109; // stack: [callee, args_arr] -> [obj]
const IR_CLASS_INIT: i64 = 110; // [ctor_fn, super_val] -> [ctor_fn] (sets prototype inheritance & constructor), b = 1 if the constructor only calls super
const IR_SUPER_CALL: i64 = 111; // a = argc; stack: [super_ctor, new_target, arg0..argN-1] -> [this_obj]
const IR_SUPER_CALL_SPREAD: i64 = 112; // stack: [super_ctor, new_target, args_arr] -> [this_obj]

// Direct print / WASI fast paths & explicit unsupported dynamic eval.
const IR_PRINT_STR_LIT: i64 = 115; // a = atom (writes literal + '\n' directly via WASI fd_write!)
const IR_PRINT_ARGS: i64 = 116;    // a = argc; prints space-separated args + '\n' -> pushes undef

// Structured control flow (maps cleanly to Wasm structured blocks & try_table).
const IR_BLOCK: i64 = 120;      // void block
const IR_LOOP: i64 = 121;       // void loop, a=1 at an empty statement boundary, b=1 checks GC pressure
const IR_IF: i64 = 122;         // consumes i32 cond (void block)
const IR_IF_VAL: i64 = 123;     // consumes i32 cond (result i64)
const IR_IF_CLEAN: i64 = 205;   // branch on g_intrinsic_dirty == 0; a=0 (result i64), a=1 (void); b=recv check kind (0=none,1=str,2=map,3=arr), c=local
const IR_JSON_TRY: i64 = 206;   // a = json_lit idx; opens result i64 block streaming literal to json_scratch, falls through to slow path before IR_END
const IR_INTRINSIC: i64 = 207;  // a = INTR_* kind, b = extra (e.g. ascii byte / plus flag), c = atom for slow prop lookup when standalone
const IR_DENSE_LEN: i64 = 208;  // a = arr_local, b = optional lim_local + 1 (0 = full len) -> pushes JS Number bound
const IR_DENSE_STEP: i64 = 209; // a = arr_local, b = idx_local, c = out_local -> pushes i32 (1=present, 0=hole/oob)
const IR_SPLIT_INIT: i64 = 210; // a = split_loop idx; initializes split cursor, opens void `if` for slow fallback closed by IR_END
const IR_CONST_LIT: i64 = 211;  // a = const_lit slot; opens result i64 if (cached) else <build>
const IR_CONST_LIT_END: i64 = 212; // a = const_lit slot; caches top i64 if clean and closes IR_CONST_LIT
const IR_SB_INIT: i64 = 213;    // a = sb_local; initializes string builder into sb_local
const IR_SB_PUSH_STR: i64 = 214; // a = sb_local, b = str atom; appends static string to sb_local
const IR_SB_PUSH_VAL: i64 = 215; // a = sb_local, b = mode (0=join, 1=add, 2=replace), c = replace_idx; pops i64 val
const IR_SB_FINISH: i64 = 216;  // a = sb_local; finishes string builder and pushes TAG_STR i64
const IR_SPLIT_KV_INIT: i64 = 217; // a = split_kv idx; initializes cursor, opens void `if` for slow fallback closed by IR_END
const IR_SPLIT_KV_STEP: i64 = 218; // a = split_kv idx; scans sep/eq & decodes key/val into locals, pushes i32 (1=done, 0=step)
const IR_TMP_MARK: i64 = 221;      // a = local slot saving g_tmp_ptr
const IR_TMP_REWIND: i64 = 222;    // a = local slot restoring g_tmp_ptr
const IR_SMAP_INIT: i64 = 223;     // a = base local of 9-slot scalarized Map (k0..3, v0..3, overflow)
const IR_SMAP_GET: i64 = 224;      // a = base local; pops key, pushes value
const IR_SMAP_SET: i64 = 225;      // a = base local; pops key, val, pushes undef
const IR_JSON_FLAT_PARSE: i64 = 226; // a = flat_idx; pops str JSVal, parses compact object into scalar locals (or obj_loc)
const IR_JSON_FLAT_GET: i64 = 227;   // a = obj_loc, b = val_loc, c = key_atom; pushes field JSVal
const IR_JSON_FLAT_BOOL: i64 = 228;  // a = obj_loc, b = negate (0/1); pushes i32 cond
const IR_JSON_FLAT_MAT: i64 = 229;   // a = flat_idx; materializes obj_loc from saved str if still JS_HOLE
const IR_SARR_INIT: i64 = 230;       // a = base local of 5-slot scalarized Array (s0..3, len_or_arr)
const IR_SARR_PUSH: i64 = 231;       // a = base local; pops val, pushes into sarr
const IR_SARR_SORT0: i64 = 232;      // a = base local; default lexicographical sort
const IR_SARR_TO_VAL: i64 = 233;     // a = base local; materializes real TAG_ARR JSVal onto stack
const IR_CONST_TBL_GET: i64 = 234;   // a = const_table idx, b = 0 (1D JSVal) / 1 (2D row ptr); pops idx
const IR_CONST_ROW_GET: i64 = 235;   // a = const_table idx, b = col idx, c = row local; pushes JSVal
const IR_JSON_FLAT_ARR_LEN: i64 = 236; // a = arr_ptr_loc; pushes length i32/f64
const IR_JSON_FLAT_ARR_GET: i64 = 237; // a = arr_ptr_loc, b = idx_loc, c = (fidx<<4)|kcnt; pushes JSVal
const IR_ASCII_STR_LEN: i64 = 238;     // a = s_loc (proven ASCII TAG_STR); pushes byte_len
const IR_ASCII_BYTE_AT: i64 = 239;     // a = s_loc, b = idx_loc, c = 1 (in-bounds) / 0 (checked); pushes byte code unit
const IR_WTF8_STEP: i64 = 240;         // a = s_loc (proven TAG_STR), b = bpos_loc, c = pend_loc; advances & pushes next UTF-16 code unit (or -1 at EOF)

const INTR_MATH_FLOOR: i64 = 1;
const INTR_MATH_MIN: i64 = 2;
const INTR_MATH_MAX: i64 = 3;
const INTR_NUM_IS_FINITE: i64 = 4;
const INTR_NUM_IS_INT: i64 = 5;
const INTR_ARR_IS_ARRAY: i64 = 6;
const INTR_NUM_CTOR: i64 = 7;
const INTR_STR_CTOR: i64 = 8;
const INTR_OBJ_HAS_OWN: i64 = 9;
const INTR_JSON_PARSE: i64 = 10;
const INTR_DECODE_URI: i64 = 11;
const INTR_STR_INDEX_OF_BYTE: i64 = 12;
const INTR_STR_ENDS_WITH_BYTE: i64 = 13;
const INTR_STR_SLICE1: i64 = 14;
const INTR_STR_SLICE2: i64 = 15;
const INTR_STR_TRIM: i64 = 16;
const INTR_STR_TO_LOWER: i64 = 17;
const INTR_ARR_SORT0: i64 = 18;
const INTR_MAP_GET: i64 = 19;
const INTR_MAP_SET: i64 = 20;
const INTR_STR_HAS_NON_WS: i64 = 21;
const INTR_STR_CHAR_CODE_AT: i64 = 22;
const INTR_MATH_IMUL: i64 = 23;
const INTR_STR_TRIM_LEN: i64 = 24;
const INTR_JSON_STRINGIFY: i64 = 25;
const INTR_ARR_SLICE2: i64 = 26;
const INTR_ARR_REDUCE2: i64 = 27;
const INTR_MATH_SQRT: i64 = 28;
const INTR_MATH_ABS: i64 = 29;
const INTR_MATH_CEIL: i64 = 30;
const INTR_MATH_TRUNC: i64 = 31;
const INTR_MATH_ROUND: i64 = 32;

const EFF_TOTAL: i64 = 0;        // pure, deterministic, proven terminating, never throws (under clean guard)
const EFF_ALLOC_THROW: i64 = 1;  // pure w.r.t. external state, may throw
const EFF_LOCAL_STATE: i64 = 2;  // mutates only encapsulated local/region state
const EFF_IMPURE: i64 = 3;       // writes global/upval/escaped heap, I/O, unknown calls, or non-terminating

fn ir_intrinsic_arity(kind: i64) -> i64 {
    if kind == INTR_MATH_MIN || kind == INTR_MATH_MAX || kind == INTR_OBJ_HAS_OWN ||
       kind == INTR_STR_SLICE1 || kind == INTR_MAP_GET ||
       kind == INTR_STR_CHAR_CODE_AT || kind == INTR_MATH_IMUL { return 2; }
    if kind == INTR_STR_SLICE2 || kind == INTR_MAP_SET ||
       kind == INTR_ARR_SLICE2 || kind == INTR_ARR_REDUCE2 { return 3; }
    return 1;
}
const IR_LEAD: i64 = 242;  // text: text, ""; other values: a mark, value. The mark plus x is x (see low_grown)
const IR_METHOD_IS: i64 = 243; // object -> i32 (0/1): would a call of its method named a enter function b? If c > 0, local c - 1 gets that function
const IR_ARG_ITEM: i64 = 245;  // key -> item of the arguments from a on. b = whether they are `arguments`, not a rest parameter
const IR_ARG_SPREAD: i64 = 247; // [arr] -> [arr] with the arguments from a on at its end, b as for IR_ARG_ITEM
const LIST_ARGUMENTS: i64 = 65536; // added to the index of the first one where a call hands `arguments` on
const IR_APPLY: i64 = 246;     // a call of two or three values whose last one, left out here, is that list. a and b as above, b + 2 for three, c as for IR_CALL
const IR_FAR_GET: i64 = 244;   // capture a of function b, from the function object in local c - 1
const IR_FRAME: i64 = 241; // trace frame of an inlined function, a = fid, b = 1 to leave it. If c = 1, accesses to fields enter it where they need it
const IR_ELSE: i64 = 124;
const IR_END: i64 = 125;
const IR_BR: i64 = 126;         // a = relative depth
const IR_BR_IF: i64 = 127;      // a = relative depth; consumes i32 cond
const IR_TRY_BEGIN: i64 = 128;  // a = local slot to store caught JSVal
const IR_TRY_CATCH: i64 = 129;  // c = batch input local + 1 for a guarded IteratorClose
const IR_TRY_END: i64 = 130;
const IR_THROW: i64 = 131;      // consumes JSVal, throws Wasm tag $js_exn
const IR_THROW_ERR: i64 = 132; // a = msg atom, b = runtime error kind
const IR_RETURN: i64 = 133;     // consumes JSVal, returns from function

const IR_GET_ITERATOR: i64 = 140; // [iterable] -> [iterator]
const IR_REQUIRE_OBJECT: i64 = 141; // [value] -> [value] or throw TypeError
const IR_HOME_OBJECT: i64 = 138; // class method's home object or active constructor
const IR_GET_RECEIVER: i64 = 139; // [target, key, receiver] -> [value]

// A generator runs parameter initialization before suspending at START.
// YIELD consumes a value. Its continuation reads the incoming completion.
const IR_SET_FIELD_KEY: i64 = 148; // pop key into ctor environment (a = slot, b = local, c = fid)
const IR_FIELD_KEY: i64 = 149;     // push constructor's captured key at slot a
const IR_PROPERTY_KEY: i64 = 147; // a=0 full conversion, a>0 retain observable conversion for a reference with base local a-1
const IR_CALLEE: i64 = 146; // self binding of a named function expression
const IR_GEN_START: i64 = 142;
const IR_YIELD: i64 = 143; // a = 0 yield, 1 forward yield*, 2 await a promise reaction
const IR_RESUME_KIND: i64 = 144; // pushes i32 (resume kind == a)
const IR_RESUME_VALUE: i64 = 145; // pushes the argument of next, return or throw

// Async / Promise helpers.
const IR_AWAIT: i64 = 135;      // [val] -> [unwrapped value]
const IR_PROMISE_RESOLVE: i64 = 136; // [val] -> [promise]
const IR_PROMISE_REJECT: i64 = 137;  // [err] -> [rejected promise]

// Runtime capability flags (bitmask) so unused runtime helpers are never emitted!
const NEED_WASI_WRITE: i64 = 1;
const NEED_WASI_EXIT: i64 = 2;
const NEED_WASI_CLOCK: i64 = 4;
const NEED_HEAP: i64 = 8;
const NEED_STR: i64 = 16;
const NEED_OBJ: i64 = 32;
const NEED_ARR: i64 = 64;
const NEED_FUNC: i64 = 128;
const NEED_EXN: i64 = 256;
const NEED_REALM: i64 = 512;
const NEED_BIGINT: i64 = 1024;
const NEED_LOCAL_APPEND: i64 = 134217728;
const NEED_PROMISES: i64 = 67108864;
const NEED_NORMALIZE: i64 = 33554432;
const NEED_EXTENDED_GLOBALS: i64 = 4194304;
const NEED_COLLECTIONS: i64 = 8388608;
const NEED_JSON: i64 = 536870912;
const NEED_UTF8: i64 = 2147483648;
const NEED_ITERATOR_FACTORIES: i64 = 1073741824;
const NEED_MATH: i64 = 16777216;
const NEED_REPLACE_ALL: i64 = 268435456;
const NEED_SPLIT_JOIN: i64 = 2097152;
const NEED_REGEX: i64 = 2048;
const NEED_DATE_NOW: i64 = 4294967296;
const NEED_DATE: i64 = 8589934592;
const NEED_INTL_GLOBALS: i64 = 262144;
const NEED_LOCALE_METHODS: i64 = 524288;
const NEED_UNICODE: i64 = 1048576;
const NEED_EVAL_CALLBACKS: i64 = 131072;
const NEED_SCRIPT_SCOPE: i64 = 65536;
const NEED_AGENTS: i64 = 32768;
const NEED_PRIVATE_DEF: i64 = 16384;
const NEED_DECORATORS: i64 = 8192;
const NEED_ACTIVE_CALLS: i64 = 4096;

// These global constructors exist independently of Intl. Keep the order
// within each family in sync with the runtime's intrinsic and prototype IDs.
const CTOR_ERROR: i64 = 0;
const CTOR_COLLECTION: i64 = 9;
const CTOR_TYPED: i64 = 13;
const CTOR_COUNT: i64 = 25;

fn ir_ctor_name(id: i64) -> const u8[:] {
    let names: const u8[:][25] = [
        "Error", "TypeError", "ReferenceError", "RangeError", "SyntaxError", "URIError",
        "EvalError", "AggregateError", "SuppressedError",
        "Map", "WeakMap", "Set", "WeakSet",
        "Int8Array", "Uint8Array", "Uint8ClampedArray", "Int16Array", "Uint16Array", "Int32Array",
        "Uint32Array", "Float32Array", "Float64Array", "BigInt64Array", "BigUint64Array", "Float16Array",
    ];
    return names[id];
}

fn ir_ctor_needs(name: const u8[:]) -> i64 {
    for id in CTOR_COUNT {
        if ir_ctor_name(id) == name {
            if id >= CTOR_TYPED { return NEED_EXTENDED_GLOBALS; }
            if id >= CTOR_COLLECTION { return NEED_COLLECTIONS; }
            return 0;
        }
    }
    return -1;
}

struct IrOp {
    code: i64 = 0,
    a: i64 = 0,
    b: i64 = 0,
    c: i64 = 0,
    num: f64 = 0.0,
}

// Bound the spill cost of introducing extra scalar record fields.
const MAX_RECORD_LOCALS: i64 = 1024;

struct IrFunc {
    init_start: i64 = 0,
    init_count: i64 = -1, // -1 initializes every local for suspended frames
    derived_this: i64 = -1,
    this_cell: i64 = -1,
    super_this_uv: i64 = -1,
    mapped_args: bool = false,
    uses_tmp_arena: bool = false,
    i32_locals_start: i64 = 0,
    i32_locals_count: i64 = 0,
    i32_param_loc: i64 = -1,
    effect: i64 = EFF_IMPURE,
    terminates: bool = false,
    clean_pure: bool = false,
    pure_prim_args: bool = false,
    pure_nonneg_args: bool = false,
    ret_orig: i64 = 0,
    field_key_count: i64 = 0,
    id: i64 = 0,
    name_atom: i64 = -1,
    arity: i64 = 0,
    local_count: i64 = 0,
    upval_start: i64 = 0,
    upval_len: i64 = 0,
    flags: i64 = 0,
    ops_start: i64 = 0,
    ops_len: i64 = 0,
    is_strict: bool = false,
    source_start: i64 = 0,
    source_end: i64 = 0,
}

// Functions that add fields to an instance of one class, to guess its size.
struct ClassLink {
    ctor: i64 = 0,
    initializer: i64 = -1,
    parent: i64 = -1, // constructor of the class named after `extends`
}

struct DeferredDependency {
    root_id: i64 = 0,
    target: i64 = 0,
    async_module: bool = false,
}

struct IrLiteral {
    code: i64 = 0,
    atom: i64 = -1,
    num: f64 = 0.0,
}

struct IrProjection {
    outer: i64 = 0,
    child: i64 = -1,
    child_slot: i64 = -1,
    base: i64 = 0,
    result: i64 = 0,
}

struct IrBatch {
    array: i64 = 0,
    child: i64 = 0,
    callback: i64 = 0,
}

struct IrSplit {
    local: i64 = 0,
    last: i64 = 0,
}

struct IrJsonLit {
    chunk_start: i64 = 0, // count + 1 static string atoms in ir.json_chunks
    count: i64 = 0,
    local_base: i64 = 0,
    leaf_start: i64 = -1, // optional explicit local indices in ir.json_leaf_locs
    raw_mask: i64 = 0,    // bit k set -> leaf k is an i64 SB pointer with pre-serialized raw JSON bytes
    raw_len_mask: i64 = 0,// bit k set -> raw leaf k is an i64 UTF-16 length counter (len-only SB)
    sarr_mask: i64 = 0,   // bit k set -> leaf k is a 5-slot scalarized Array base local
    trim_mask: i64 = 0,   // bit k set -> leaf k may be a deferred untrimmed TAG_STR (flag in trim_flags_start+k)
    trim_flags_start: i64 = -1,
}

struct IrJsonFlat {
    obj_loc: i64 = 0,
    val_base: i64 = 0,    // count scalar field locals + 1 saved input string local at val_base+count
    key_start: i64 = 0,
    count: i64 = 0,
    use_tmp: i64 = 0,
    arr_field: i64 = -1,
    arr_ptr_loc: i64 = -1,
    arr_kstart: i64 = 0,
    arr_kcount: i64 = 0,
}

struct IrHoGuard {
    arr_loc: i64 = -1,
    inner_loc: i64 = -1,
    lim_loc: i64 = -1,
    fresh_loc: i64 = -1,
}

struct IrSplitLoop {
    sep: i64 = 0,
    str_loc: i64 = -1,
    start_loc: i64 = -1,
    iter_loc: i64 = -1,
    next_loc: i64 = -1,
    guard_loc: i64 = -1,
}

struct IrSplitKv {
    sep: i64 = 0,
    eq_byte: i64 = 0,
    plus_k: i64 = 0,
    plus_v: i64 = 0,
    str_loc: i64 = -1,
    start_loc: i64 = -1,
    cur_loc: i64 = -1,
    key_loc: i64 = -1,
    val_loc: i64 = -1,
    key_view: bool = false,
    val_view: bool = false,
}

struct IrReplacement {
    replace_all: bool = false,
    byte: i64 = 0,
    atom: i64 = 0,
}

const MAX_CYCLE: i64 = 64;

struct NumberLoop {
    start: i64 = 0,
    end: i64 = 0,
    test: i64 = 0,
    body_end: i64 = 0,
    latch: i64 = 0,
    used: i64 = 0,
    inputs: i64 = 0,
    writes: i64 = 0,
    bits: i64 = 0,
    trips: i64 = 0, // positive for a guarded cyclic read
    rows: i64 = 0,
    keys: i64 = 0,
    row_mask: i64 = 0,
    key_mask: i64 = 0,
    blocker: i64 = -1,
}

struct IrChunk {
    unit: i64 = 0,
    first: i64 = 0,
    last: i64 = 0,
}

// Binding identity survives forwarding through arbitrarily many scopes.
// These slots belong to lexical functions, never module exports or globals.
struct IrDeclaration {
    binding: i64 = 0,
    owner: i64 = 0,
    slot: i64 = 0,
    target: i64 = 0,
    captured: bool = false,
    fixed: bool = false, // a const, which may be read before it has its value
}

// Every forwarding hop uses the same representation for a binding.
const CAP_CELL: i64 = 0;
const CAP_ENV: i64 = 1;
const CAP_FUNCTION: i64 = 2;
const CAP_VALUE: i64 = 3;

struct IrConstTable {
    val_start: i64 = 0,
    rows: i64 = 0,
    cols: i64 = 0,
}

root struct IrModule {
    capture_modes: i64[>..] = [],
    declarations: IrDeclaration[>..] = [],
    chunks: IrChunk[>..] = [],
    number_loops: NumberLoop[>..] = [],
    i32_locals: i64[>..] = [],
    const_tables: IrConstTable[>..] = [],
    const_table_vals: IrOp[>..] = [],
    explain: bool = false,
    gc_root_count: i64 = 0,
    borrow_arrows: bool = false,
    borrow_records: bool = false,
    guard_stringify: bool = false,
    init_slots: i64[>..] = [],
    projections: IrProjection[>..] = [],
    batches: IrBatch[>..] = [],
    splits: IrSplit[>..] = [],
    json_lits: IrJsonLit[>..] = [],
    json_chunks: i64[>..] = [],
    json_leaf_locs: i64[>..] = [],
    json_flats: IrJsonFlat[>..] = [],
    json_flat_keys: i64[>..] = [],
    ho_guards: IrHoGuard[>..] = [],
    split_loops: IrSplitLoop[>..] = [],
    split_kvs: IrSplitKv[>..] = [],
    const_lit_count: i64 = 0,
    has_silent_try: bool = false,
    has_sb: bool = false,
    replacements: IrReplacement[>..] = [],
    empty_constructors: i64 = -1,
    record_keys: i64[>..] = [],
    literals: IrLiteral[>..] = [],
    deferred_deps: DeferredDependency[>..] = [],
    has_defer: bool = false,
    entry_unit: i64 = 0,
    unit_count: i64 = 0,
    module_slots: i64 = 0,
    class_links: ClassLink[>..] = [],
    // Atoms of the fields that grow with `o.name += x` (opt_field_appends).
    text_fields: bool[>..] = [],
    requests: ModuleRequest[>..] = [],
    template_atoms: i64[>..] = [],
    is_module: bool = false,
    funcs: IrFunc[>..] = [],
    ops: IrOp[>..] = [],
    upvals: UpvalueSpec[>..] = [],
    needs: i64 = 0,
    // Ordered list of static string atoms referenced in the IR (mapped to Wasm data offsets).
    str_atoms: i64[>..] = [],
    atom_to_str_idx: i64[>..] = [],
}

fn ir_emit(ir: IrModule&, code: i64, a: i64, b: i64, c: i64) {
    ir.ops.push(IrOp { code: code, a: a, b: b, c: c, num: 0.0 });
}

fn ir_emit_num(ir: IrModule&, v: f64) {
    ir.ops.push(IrOp { code: IR_NUM, a: 0, b: 0, c: 0, num: v });
}

fn ir_intern_str_atom(ir: IrModule&, m: const Model&, atom: i64) -> i64 {
    if ir.atom_to_str_idx.len < m.atoms.len {
        ir.atom_to_str_idx.resize(m.atoms.len, -1);
    }
    if atom < 0 || atom >= m.atoms.len { return 0; }
    let existing = ir.atom_to_str_idx[atom];
    if existing >= 0 { return existing; }
    let idx = ir.str_atoms.len;
    ir.str_atoms.push(atom);
    ir.atom_to_str_idx[atom] = idx;
    return idx;
}

// Analyze whether IrFunc `fid` is eligible for direct register-arg fast entry (returns fast_arity 0..4, or -1 if ineligible).
fn ir_fast_arity(ir: const IrModule&, fid: i64) -> i64 {
    if fid == 0 { return -1; }
    let f = ir.funcs[fid];
    if (f.flags & (FN_GEN | FN_ASYNC)) != 0 { return -1; }
    if f.arity > 4 { return -1; }
    var max_arg: i64 = f.arity - 1;
    for i in f.ops_len {
        let op = ir.ops[f.ops_start + i];
        let c = op.code;
        if c == IR_ARG_COUNT || c == IR_REST_ARR || c == IR_ARGUMENTS_OBJ || c == IR_NEW_TARGET && f.derived_this < 0 ||
           c == IR_ARG_ITEM || c == IR_ARG_SPREAD || c == IR_APPLY || c == IR_MAP_ARG || c == IR_MODULE_READY {
            return -1;
        }
        if c == IR_ARG_GET {
            if op.a >= 4 { return -1; }
            if op.a > max_arg { max_arg = op.a; }
        }
    }
    return max_arg + 1;
}

fn ir_op_name(code: i64) -> const u8[:] {
    if code == IR_NOP { return "nop"; }
    if code == IR_UNDEF { return "undef"; }
    if code == IR_NULL { return "null"; }
    if code == IR_BOOL { return "bool"; }
    if code == IR_NUM { return "num"; }
    if code == IR_STR { return "str"; }
    if code == IR_BIGINT { return "bigint"; }
    if code == IR_REGEX { return "regex"; }
    if code == IR_TDZ_VAL { return "tdz_val"; }
    if code == IR_POP { return "pop"; }
    if code == IR_EVAL_ENV { return "eval.env"; }
    if code == IR_EVAL_DECLARE { return "eval.declare"; }
    if code == IR_ENV_THIS { return "env.this"; }
    if code == IR_EVAL_REGISTER { return "eval.register"; }
    if code == IR_EVAL_UNMATCHED { return "eval.unmatched"; }
    if code == IR_SOURCE_UNIT { return "source.unit"; }
    if code == IR_SOURCE_REGEX { return "source.regex"; }
    if code == IR_SOURCE_HASH { return "source.hash"; }
    if code == IR_SOURCE_BUCKET { return "source.bucket"; }
    if code == IR_BOUND_TARGET { return "bound.target"; }
    if code == IR_BOUND_ARGS { return "bound.args"; }
    if code == IR_SOURCE_STRINGS { return "source.strings"; }
    if code == IR_SOURCE_LIST { return "source.list"; }
    if code == IR_LIST_ARG { return "args.item"; }
    if code == IR_SOURCE_PROTO { return "source.prototype"; }
    if code == IR_SOURCE_MATCH { return "source.match"; }
    if code == IR_REALM_GLOBAL { return "realm.global"; }
    if code == IR_SCRIPT_LEXICAL { return "script.lexical"; }
    if code == IR_SOURCE_ENTER { return "source.enter"; }
    if code == IR_SOURCE_RESTORE { return "source.restore"; }
    if code == IR_SHADOW_VALUE { return "shadow.value"; }
    if code == IR_SWAP { return "swap"; }
    if code == IR_DUP { return "dup"; }
    if code == IR_LOCAL_GET { return "local.get"; }
    if code == IR_LOCAL_SET { return "local.set"; }
    if code == IR_LOCAL_TEE { return "local.tee"; }
    if code == IR_CELL_NEW { return "cell.new"; }
    if code == IR_CELL_GET { return "cell.get"; }
    if code == IR_CELL_SET { return "cell.set"; }
    if code == IR_UPVAL_GET { return "upval.get"; }
    if code == IR_UPVAL_SET { return "upval.set"; }
    if code == IR_CHECK_TDZ { return "check_tdz"; }
    if code == IR_GLOBAL_HAS { return "global.has"; }
    if code == IR_GLOBAL_GET { return "global.get"; }
    if code == IR_GLOBAL_SET { return "global.set"; }
    if code == IR_GLOBAL_DECL { return "global.decl"; }
    if code == IR_GLOBAL_TYPEOF { return "global.typeof"; }
    if code == IR_GLOBAL_DEL { return "global.del"; }
    if code == IR_THIS { return "this"; }
    if code == IR_NEW_TARGET { return "new.target"; }
    if code == IR_ARG_GET { return "arg.get"; }
    if code == IR_ARG_COUNT { return "arg.count"; }
    if code == IR_REST_ARR { return "rest.arr"; }
    if code == IR_WITH_HAS { return "with.has"; }
    if code == IR_WITH_OBJECT { return "with.object"; }
    if code == IR_MAP_ARG { return "map_arg"; }
    if code == IR_ARGUMENTS_OBJ { return "arguments.obj"; }
    if code == IR_ADD { return "add"; }
    if code == IR_SUB { return "sub"; }
    if code == IR_MUL { return "mul"; }
    if code == IR_DIV { return "div"; }
    if code == IR_MOD { return "mod"; }
    if code == IR_EXP { return "exp"; }
    if code == IR_SHL { return "shl"; }
    if code == IR_SAR { return "sar"; }
    if code == IR_SHR { return "shr"; }
    if code == IR_BAND { return "band"; }
    if code == IR_BOR { return "bor"; }
    if code == IR_BXOR { return "bxor"; }
    if code == IR_EQ { return "eq"; }
    if code == IR_NE { return "ne"; }
    if code == IR_SEQ { return "seq"; }
    if code == IR_SNE { return "sne"; }
    if code == IR_LT { return "lt"; }
    if code == IR_LE { return "le"; }
    if code == IR_GT { return "gt"; }
    if code == IR_GE { return "ge"; }
    if code == IR_IN { return "in"; }
    if code == IR_INSTANCEOF { return "instanceof"; }
    if code == IR_NEG { return "neg"; }
    if code == IR_POS { return "pos"; }
    if code == IR_NOT { return "not"; }
    if code == IR_BITNOT { return "bitnot"; }
    if code == IR_TYPEOF { return "typeof"; }
    if code == IR_TO_BOOL { return "to_bool"; }
    if code == IR_IS_NULLISH { return "is_nullish"; }
    if code == IR_IS_UNDEF { return "is_undef"; }
    if code == IR_TO_NUM { return "to_num"; }
    if code == IR_TO_STR { return "to_str"; }
    if code == IR_INC_VAL { return "inc"; }
    if code == IR_DEC_VAL { return "dec"; }
    if code == IR_PROJECT_OBJ { return "record.shape"; }
    if code == IR_PROJECT_CALL { return "call.project"; }
    if code == IR_RECORD_PAIR { return "record.pair"; }
    if code == IR_RECORD_CHILD { return "record.child"; }
    if code == IR_NEW_OBJ { return "new_obj"; }
    if code == IR_TEMPLATE { return "template"; }
    if code == IR_NEW_ARR { return "new_arr"; }
    if code == IR_ARR_PUSH { return "arr.push"; }
    if code == IR_ARR_HOLE { return "arr.hole"; }
    if code == IR_ARR_SPREAD { return "arr.spread"; }
    if code == IR_PROP_GET { return "prop.get"; }
    if code == IR_PROP_SET { return "prop.set"; }
    if code == IR_PROP_DEL { return "prop.del"; }
    if code == IR_ELEM_GET { return "elem.get"; }
    if code == IR_ELEM_SET { return "elem.set"; }
    if code == IR_ELEM_DEL { return "elem.del"; }
    if code == IR_DEF_PROP { return "def.prop"; }
    if code == IR_DEF_ELEM { return "def.elem"; }
    if code == IR_DEF_ACCESSOR { return "def.accessor"; }
    if code == IR_OBJ_SPREAD { return "obj.spread"; }
    if code == IR_SET_PROTO { return "set_proto"; }
    if code == IR_HOME_OBJECT { return "home_object"; }
    if code == IR_GET_ITERATOR { return "get_iterator"; }
    if code == IR_REQUIRE_OBJECT { return "require_object"; }
    if code == IR_GET_RECEIVER { return "get_receiver"; }
    if code == IR_GET_PROTO { return "get_proto"; }
    if code == IR_ENUM_BEGIN { return "enum_begin"; }
    if code == IR_MODULE_REGISTER { return "module.register"; }
    if code == IR_MODULE_EXPORT { return "module.export"; }
    if code == IR_MODULE_GET { return "module.get"; }
    if code == IR_MODULE_LOAD { return "module.load"; }
    if code == IR_SET_RECEIVER { return "set.receiver"; }
    if code == IR_MODULE_DATA { return "module.data"; }
    if code == IR_AGENT_YIELD { return "agent.yield"; }
    if code == IR_AGENT_START { return "agent.start"; }
    if code == IR_LITERAL_ARRAY { return "literal.array"; }
    if code == IR_DECORATE { return "decorate"; }
    if code == IR_INITIALIZERS { return "initializers"; }
    if code == IR_MODULE_READY { return "module.ready"; }
    if code == IR_MODULE_ARM { return "module.arm"; }
    if code == IR_DYNAMIC_IMPORT { return "import"; }
    if code == IR_RESOURCE_BEGIN { return "resource_begin"; }
    if code == IR_RESOURCE_ADD { return "resource_add"; }
    if code == IR_RESOURCE_END { return "resource_end"; }
    if code == IR_ITER_GUARD { return "iter_guard"; }
    if code == IR_ITER_STEP { return "iter_step"; }
    if code == IR_ENUM_NEXT { return "enum_next"; }
    if code == IR_ITER_TO_ARR { return "iter_to_arr"; }
    if code == IR_ARR_SLICE { return "arr.slice"; }
    if code == IR_SET_FIELD_KEY { return "set_field_key"; }
    if code == IR_FIELD_KEY { return "field_key"; }
    if code == IR_PROPERTY_KEY { return "property_key"; }
    if code == IR_OBJ_REST { return "obj.rest"; }
    if code == IR_CLOSURE { return "closure"; }
    if code == IR_BORROW_ARROW { return "arrow.borrow"; }
    if code == IR_CLOSURE_ENV { return "closure.env"; }
    if code == IR_FRAME { return "frame"; }
    if code == IR_METHOD_IS { return "method_is"; }
    if code == IR_FAR_GET { return "far.get"; }
    if code == IR_ARG_ITEM { return "arg.item"; }
    if code == IR_ARG_SPREAD { return "arg.spread"; }
    if code == IR_APPLY { return "apply"; }
    if code == IR_LEAD { return "lead"; }
    if code == IR_CALL_DIRECT { return "call.direct"; }
    if code == IR_ARRAY_CALL { return "call.array"; }
    if code == IR_CALL { return "call"; }
    if code == IR_CALL_SPREAD { return "call.spread"; }
    if code == IR_NEW { return "new"; }
    if code == IR_NEW_SPREAD { return "new.spread"; }
    if code == IR_CLASS_INIT { return "class.init"; }
    if code == IR_SUPER_CALL { return "super.call"; }
    if code == IR_SUPER_CALL_SPREAD { return "super.call.spread"; }
    if code == IR_PRINT_STR_LIT { return "print.str_lit"; }
    if code == IR_PRINT_ARGS { return "print.args"; }
    if code == IR_BLOCK { return "block"; }
    if code == IR_LOOP { return "loop"; }
    if code == IR_IF { return "if"; }
    if code == IR_IF_VAL { return "if.val"; }
    if code == IR_IF_CLEAN { return "if.clean"; }
    if code == IR_JSON_TRY { return "json.try"; }
    if code == IR_INTRINSIC { return "intrinsic"; }
    if code == IR_DENSE_LEN { return "dense.len"; }
    if code == IR_DENSE_STEP { return "dense.step"; }
    if code == IR_SPLIT_INIT { return "split.init"; }
    if code == IR_ELSE { return "else"; }
    if code == IR_END { return "end"; }
    if code == IR_BR { return "br"; }
    if code == IR_BR_IF { return "br_if"; }
    if code == IR_TRY_BEGIN { return "try.begin"; }
    if code == IR_TRY_CATCH { return "try.catch"; }
    if code == IR_TRY_END { return "try.end"; }
    if code == IR_THROW { return "throw"; }
    if code == IR_THROW_ERR { return "throw.error"; }
    if code == IR_RETURN { return "return"; }
    if code == IR_CALLEE { return "callee"; }
    if code == IR_GEN_START { return "generator.start"; }
    if code == IR_YIELD { return "yield"; }
    if code == IR_RESUME_KIND { return "resume.kind"; }
    if code == IR_RESUME_VALUE { return "resume.value"; }
    if code == IR_AWAIT { return "await"; }
    if code == IR_PROMISE_RESOLVE { return "promise.resolve"; }
    if code == IR_PROMISE_REJECT { return "promise.reject"; }
    if code == IR_CONST_LIT { return "const_lit"; }
    if code == IR_CONST_LIT_END { return "const_lit.end"; }
    if code == IR_SB_INIT { return "sb.init"; }
    if code == IR_SB_PUSH_STR { return "sb.push_str"; }
    if code == IR_SB_PUSH_VAL { return "sb.push_val"; }
    if code == IR_SB_FINISH { return "sb.finish"; }
    if code == IR_SPLIT_KV_INIT { return "split_kv.init"; }
    if code == IR_SPLIT_KV_STEP { return "split_kv.step"; }
    if code == IR_TMP_MARK { return "tmp.mark"; }
    if code == IR_TMP_REWIND { return "tmp.rewind"; }
    if code == IR_SMAP_INIT { return "smap.init"; }
    if code == IR_SMAP_GET { return "smap.get"; }
    if code == IR_SMAP_SET { return "smap.set"; }
    if code == IR_JSON_FLAT_PARSE { return "json_flat.parse"; }
    if code == IR_JSON_FLAT_GET { return "json_flat.get"; }
    if code == IR_JSON_FLAT_BOOL { return "json_flat.bool"; }
    if code == IR_JSON_FLAT_MAT { return "json_flat.mat"; }
    if code == IR_SARR_INIT { return "sarr.init"; }
    if code == IR_SARR_PUSH { return "sarr.push"; }
    if code == IR_SARR_SORT0 { return "sarr.sort0"; }
    if code == IR_SARR_TO_VAL { return "sarr.to_val"; }
    if code == IR_CONST_TBL_GET { return "const_tbl.get"; }
    if code == IR_CONST_ROW_GET { return "const_row.get"; }
    if code == IR_JSON_FLAT_ARR_LEN { return "json_flat_arr.len"; }
    if code == IR_JSON_FLAT_ARR_GET { return "json_flat_arr.get"; }
    if code == IR_ASCII_STR_LEN { return "ascii_str.len"; }
    if code == IR_ASCII_BYTE_AT { return "ascii_byte.at"; }
    if code == IR_WTF8_STEP { return "wtf8.step"; }
    return "unknown";
}

fn ir_dump(m: const Model&, ir: const IrModule&, out: u8[>..]&) {
    format(out, "; Scriptw IR (needs=", ir.needs, ", funcs=", ir.funcs.len, ", strings=", ir.str_atoms.len, ")\n");
    for f in ir.funcs {
        out.append("func $");
        if f.name_atom >= 0 { out.append(model_atom_bytes(m, f.name_atom)); }
        else if f.id == 0 { out.append("__script_main"); }
        else { format(out, "fn_", f.id); }
        format(out, " (id=", f.id, " arity=", f.arity, " locals=", f.local_count, " upvals=", f.upval_len, ")\n");
        var indent: i64 = 1;
        for i in f.ops_len {
            let op = ir.ops[f.ops_start + i];
            if op.code == IR_END || op.code == IR_ELSE || op.code == IR_TRY_CATCH || op.code == IR_TRY_END || op.code == IR_CONST_LIT_END {
                if indent > 1 { indent -= 1; }
            }
            for _ in min(indent, 64) { out.append("  "); }
            if op.code == IR_UPVAL_GET && ir.capture_modes[f.upval_start+op.a] != CAP_CELL { out.append("capture.get"); }
            else if op.code == IR_NEW_OBJ && op.a < 0 { out.append("record.borrow"); }
            else if op.code == IR_CALL && op.c == CALL_BUFFER { out.append("call.buffer"); }
            else if op.code == IR_CALL && op.c <= CALL_BATCH { out.append("call.batch"); }
            else if op.code == IR_NEW_ARR && op.b < 0 { out.append("new_arr.range"); }
            else if op.code == IR_NEW_ARR && op.b > 0 { out.append("batch.start"); }
            else if op.code == IR_CALL && op.c == CALL_LINK { out.append("batch.append"); }
            else if op.code == IR_CALL && op.c == CALL_PUSH { out.append("call.push"); }
            else if op.code == IR_CALL && op.c == CALL_STRINGIFY { out.append("call.stringify"); }
            else { out.append(ir_op_name(op.code)); }
            if op.code == IR_NEW_ARR && op.b < 0 {
                format(out, " ", -op.b-1, " ", op.c);
            } else if op.code == IR_NUM {
                format(out, " ", op.num);
            } else if op.a >= PRIVATE_KEY && (op.code == IR_STR || op.code == IR_PROP_GET || op.code == IR_PROP_SET || op.code == IR_DEF_PROP) {
                format(out, if (op.a & 1) != 0 { " private.upval " } else { " private.local " }, (op.a & (PRIVATE_KEY - 1)) >> 1, " index ", (op.a & ~PRIVATE_METHOD_REF) >> 33);
            } else if op.code == IR_STR || op.code == IR_GLOBAL_HAS || op.code == IR_GLOBAL_GET || op.code == IR_GLOBAL_SET || op.code == IR_GLOBAL_DECL || op.code == IR_GLOBAL_TYPEOF || op.code == IR_PROP_GET || op.code == IR_PROP_SET || op.code == IR_DEF_PROP || op.code == IR_PRINT_STR_LIT || op.code == IR_BIGINT {
                out.append(" \"");
                out.append(model_atom_bytes(m, op.a));
                out.push('"');
            } else if op.a != 0 || op.b != 0 || op.code == IR_LOCAL_GET || op.code == IR_LOCAL_SET || op.code == IR_BR || op.code == IR_BR_IF || op.code == IR_CALL || op.code == IR_CLOSURE || op.code == IR_BOOL {
                format(out, " ", if op.code == IR_NEW_OBJ && op.a < 0 { -op.a } else { op.a });
                if op.b != 0 { format(out, " ", op.b); }
                if op.code == IR_CALL && op.c >= CALL_BORROW {
                    let base = if op.c >= CALL_BORROW_ARROW { CALL_BORROW_ARROW } else { CALL_BORROW };
                    format(out, " borrow=", op.c-base);
                }
            }
            out.push('\n');
            if op.code == IR_BLOCK || op.code == IR_LOOP || op.code == IR_IF || op.code == IR_IF_VAL || op.code == IR_IF_CLEAN || op.code == IR_JSON_TRY || op.code == IR_SPLIT_INIT || op.code == IR_SPLIT_KV_INIT || op.code == IR_CONST_LIT || op.code == IR_ELSE || op.code == IR_TRY_BEGIN || op.code == IR_TRY_CATCH {
                indent += 1;
            }
        }
        out.append("end\n\n");
    }
}
