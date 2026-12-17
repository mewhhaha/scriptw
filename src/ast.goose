// Flat-arena ECMAScript AST representation.
import model;

// Expression kinds.
const EXPR_NULL: i64 = 1;
const EXPR_BOOL: i64 = 2;       // a = 0/1
const EXPR_NUM: i64 = 3;        // num = f64
const EXPR_BIGINT: i64 = 4;     // a = atom (digits text)
const EXPR_STR: i64 = 5;        // a = atom
const EXPR_REGEX: i64 = 6;      // a = pattern atom, b = flags atom
const EXPR_IDENT: i64 = 7;      // a = atom
const EXPR_THIS: i64 = 8;
const EXPR_SUPER: i64 = 9;
const EXPR_NEW_TARGET: i64 = 10;
const EXPR_ARRAY: i64 = 11;     // a = list_start, b = list_len (child_ids: expr or -1 hole)
const EXPR_OBJECT: i64 = 12;    // a = props_start, b = props_len (index into ast.props)
const EXPR_FUNC: i64 = 13;      // a = func_id
const EXPR_CLASS: i64 = 14;     // a = class_id
const EXPR_TEMPLATE: i64 = 15;  // a = list_start, b = list_len (alternating str-atom, expr, ..., str-atom), c = tag_expr (-1 if untagged), d = raw atoms for tagged templates
const EXPR_MEMBER: i64 = 16;    // a = obj_expr, b = prop_atom (if !computed) or key_expr (if computed), flags: EF_COMPUTED | EF_OPTIONAL
const EXPR_CALL: i64 = 17;      // a = callee_expr, b = list_start, c = list_len, flags: EF_OPTIONAL
const EXPR_NEW: i64 = 18;       // a = callee_expr, b = list_start, c = list_len
const EXPR_SPREAD: i64 = 19;    // a = arg_expr
const EXPR_UNARY: i64 = 20;     // op = UOP_*, a = arg_expr
const EXPR_UPDATE: i64 = 21;    // op = 0 (++), 1 (--), a = target_expr, flags: EF_PREFIX
const EXPR_BINARY: i64 = 22;    // op = BOP_*, a = left_expr, b = right_expr
const EXPR_LOGICAL: i64 = 23;   // op = LOP_*, a = left_expr, b = right_expr
const EXPR_COND: i64 = 24;      // a = test, b = cons, c = alt
const EXPR_ASSIGN: i64 = 25;    // op = AOP_*, a = target_expr_or_pat, b = value_expr, flags: EF_PAT_TARGET
const EXPR_SEQ: i64 = 26;       // a = list_start, b = list_len
const EXPR_AWAIT: i64 = 27;     // a = arg_expr
const EXPR_YIELD: i64 = 28;     // a = arg_expr (-1 if none), flags: EF_DELEGATE
const EXPR_PRIVATE_IN: i64 = 29; // a = private_atom, b = rhs_expr
const EXPR_MODULE_DATA: i64 = 33; // a = source atom, b = module format
const EXPR_IMPORT: i64 = 31; // a = specifier, b = options, c = referrer
const EXPR_META: i64 = 32;
const EXPR_CHAIN: i64 = 30;     // a = inner optional chain expr

// Expression flags.
const EF_COMPUTED: i64 = 1;
const EF_OPTIONAL: i64 = 2;
const EF_PREFIX: i64 = 4;
const EF_PAT_TARGET: i64 = 8;
const EF_PRIVATE: i64 = 16;
const EF_DELEGATE: i64 = 32;
const EF_LEGACY_LITERAL: i64 = 256;
const EF_PAREN: i64 = 64;
const EF_CHAIN_TAG: i64 = 512; // template directly following an optional chain
const EF_SPREAD_COMMA: i64 = 128; // invalid if reinterpreted as a rest target

// Unary operators.
const UOP_PLUS: i64 = 1;
const UOP_NEG: i64 = 2;
const UOP_NOT: i64 = 3;
const UOP_BITNOT: i64 = 4;
const UOP_TYPEOF: i64 = 5;
const UOP_VOID: i64 = 6;
const UOP_DELETE: i64 = 7;

// Binary operators.
const BOP_ADD: i64 = 1;
const BOP_SUB: i64 = 2;
const BOP_MUL: i64 = 3;
const BOP_DIV: i64 = 4;
const BOP_MOD: i64 = 5;
const BOP_EXP: i64 = 6;
const BOP_SHL: i64 = 7;
const BOP_SAR: i64 = 8;
const BOP_SHR: i64 = 9;
const BOP_BAND: i64 = 10;
const BOP_BOR: i64 = 11;
const BOP_BXOR: i64 = 12;
const BOP_EQ: i64 = 13;
const BOP_NE: i64 = 14;
const BOP_SEQ: i64 = 15;
const BOP_SNE: i64 = 16;
const BOP_LT: i64 = 17;
const BOP_LE: i64 = 18;
const BOP_GT: i64 = 19;
const BOP_GE: i64 = 20;
const BOP_IN: i64 = 21;
const BOP_INSTANCEOF: i64 = 22;

// Logical operators.
const LOP_AND: i64 = 1;
const LOP_OR: i64 = 2;
const LOP_NULLISH: i64 = 3;

// Assignment operators.
const AOP_EQ: i64 = 0;
const AOP_ADD: i64 = 1;
const AOP_SUB: i64 = 2;
const AOP_MUL: i64 = 3;
const AOP_DIV: i64 = 4;
const AOP_MOD: i64 = 5;
const AOP_EXP: i64 = 6;
const AOP_SHL: i64 = 7;
const AOP_SAR: i64 = 8;
const AOP_SHR: i64 = 9;
const AOP_BAND: i64 = 10;
const AOP_BOR: i64 = 11;
const AOP_BXOR: i64 = 12;
const AOP_AND: i64 = 13;
const AOP_OR: i64 = 14;
const AOP_NULLISH: i64 = 15;

// Statement kinds.
const STMT_EMPTY: i64 = 1;
const STMT_BLOCK: i64 = 2;      // a = list_start, b = list_len (stmt_ids)
const STMT_EXPR: i64 = 3;       // a = expr
const STMT_VAR: i64 = 4;        // a = decls_start, b = decls_len (ast.var_decls), flags = VK_*
const STMT_IF: i64 = 5;         // a = test_expr, b = cons_stmt, c = alt_stmt (-1)
const STMT_WHILE: i64 = 6;      // a = test_expr, b = body_stmt
const STMT_DO_WHILE: i64 = 7;   // a = body_stmt, b = test_expr
const STMT_FOR: i64 = 8;        // a = init_stmt_or_expr (-1), b = test_expr (-1), c = update_expr (-1), d = body_stmt, flags: SF_INIT_EXPR
const STMT_FOR_IN: i64 = 9;     // a = lhs_pat_or_expr, b = rhs_expr, c = body_stmt, d = decl initializer, flags: VK_* (0=expr, 1=var, 2=let, 3=const)
const STMT_FOR_OF: i64 = 10;    // a = lhs_pat_or_expr, b = rhs_expr, c = body_stmt, d = decl initializer, flags: VK_* | SF_AWAIT
const STMT_SWITCH: i64 = 11;    // a = disc_expr, b = cases_start, c = cases_len (ast.cases)
const STMT_BREAK: i64 = 12;     // a = label_atom (-1)
const STMT_CONTINUE: i64 = 13;  // a = label_atom (-1)
const STMT_RETURN: i64 = 14;    // a = expr (-1)
const STMT_THROW: i64 = 15;     // a = expr
const STMT_TRY: i64 = 16;       // a = block_stmt, b = catch_pat (-2=no catch, -1=catch without binding, >=0=pat), c = catch_block (-1), d = finally_block (-1)
const STMT_LABEL: i64 = 17;     // a = label_atom, b = body_stmt
const STMT_FUNC: i64 = 18;      // a = func_id
const STMT_CLASS: i64 = 19;     // a = class_id
const STMT_WITH: i64 = 20;      // a = obj_expr, b = body_stmt
const STMT_DEBUGGER: i64 = 21;
const STMT_EXPORT_DEFAULT: i64 = 22; // a = expr_or_stmt, flags: SF_EXPORT_STMT
const STMT_EXPORT_DECL: i64 = 23;    // a = inner_stmt (var/func/class)
const STMT_EXPORT_NAMED: i64 = 24;   // a = list_start, b = list_len
const STMT_IMPORT: i64 = 25;         // a = source_atom

const VK_NONE: i64 = 0;
const VK_VAR: i64 = 1;
const VK_LET: i64 = 2;
const VK_CONST: i64 = 3;

const SF_INIT_EXPR: i64 = 1;
const SF_AWAIT: i64 = 16;
const SF_ASYNC_LHS: i64 = 64; // unparenthesized async before of
const SF_EXPORT_STMT: i64 = 32;

// Pattern kinds.
const PAT_IDENT: i64 = 1;   // a = atom
const PAT_ARRAY: i64 = 2;   // a = list_start, b = list_len (pat_ids, -1 for hole)
const PAT_OBJECT: i64 = 3;  // a = props_start, b = props_len (ast.pat_props)
const PAT_ASSIGN: i64 = 4;  // a = inner_pat, b = default_expr
const PAT_REST: i64 = 5;    // a = inner_pat
const PAT_EXPR: i64 = 6;    // a = member_expr (for destructuring assignment)

// Object property / class element kinds.
const PROP_DATA: i64 = 1;
const PROP_METHOD: i64 = 2;
const PROP_GET: i64 = 3;
const PROP_SET: i64 = 4;
const PROP_SPREAD: i64 = 5;
const PROP_FIELD: i64 = 6;
const PROP_STATIC_BLOCK: i64 = 7;

const PF_COMPUTED: i64 = 1;
const PF_STATIC: i64 = 2;
const PF_PRIVATE: i64 = 4;
const PF_SHORTHAND: i64 = 8;
const PF_LEGACY_KEY: i64 = 32;
const PF_AUTO_ACCESSOR: i64 = 64;
const PF_SPREAD_COMMA: i64 = 16;

// Function flags.
const FN_ARROW: i64 = 1;
const FN_ASYNC: i64 = 2;
const FN_GEN: i64 = 4;
const FN_STRICT: i64 = 8;
const FN_EXPR: i64 = 16;
const FN_EXPR_BODY: i64 = 32;
const FN_CONSTRUCTOR: i64 = 64;
const FN_METHOD: i64 = 128;
const FN_DEFAULT_CTOR: i64 = 256;
const FN_AGENT_CALLBACK: i64 = 1024; // resumable receiveBroadcast callback
const FN_LEXICAL_ONLY: i64 = 512; // Block function without an Annex B var binding

// Source text parsed during compilation. A failed parse belongs to the
// call, so its SyntaxError must be catchable and conditional.
const SOURCE_DIRECT: i64 = 1;
const SOURCE_INDIRECT: i64 = 2;
const SOURCE_FUNCTION: i64 = 3;
const SOURCE_ASYNC: i64 = 4;
const SOURCE_GENERATOR: i64 = 5;
const SOURCE_ASYNC_GENERATOR: i64 = 6;
const SOURCE_SHADOW: i64 = 7;
const SOURCE_SCRIPT: i64 = 8;
const SOURCE_CALL: i64 = 9; // Function.prototype.call identity guard
const SOURCE_APPLY: i64 = 10;
const SOURCE_REFLECT_APPLY: i64 = 11;
const SOURCE_CONSTRUCT: i64 = 12;
const SOURCE_CALL_CALL: i64 = 13;
const SOURCE_APPLY_CALL: i64 = 14;
const SOURCE_REFLECT_CALL: i64 = 15;

// The list is the outer argument containing the input to apply or
// construct. The implicit receiver of a nested call is never source.
fn source_list_slot(adapter: i64) -> i64 {
    if adapter == SOURCE_APPLY || adapter == SOURCE_CONSTRUCT { return 1; }
    if adapter == SOURCE_REFLECT_APPLY || adapter == SOURCE_APPLY_CALL || adapter == SOURCE_REFLECT_CALL { return 2; }
    return -1;
}

fn source_skip(adapter: i64) -> i64 {
    if adapter == SOURCE_CALL_CALL { return 2; }
    if adapter == SOURCE_CALL { return 1; }
    return 0;
}

fn source_constructor(kind: i64) -> bool {
    return kind >= SOURCE_FUNCTION && kind <= SOURCE_ASYNC_GENERATOR;
}

const FN_SCRIPT_SOURCE: i64 = 16384; // separate Script Record in a host realm
const FN_EVAL_SCOPE: i64 = 8192; // can gain bindings through a direct eval
const FN_EVAL: i64 = 2048;
const FN_GLOBAL_SOURCE: i64 = 4096;

struct PreparedSource {
    units: i64 = -1, // prevalidated code-unit set between two literal source fragments
    regex: bool = false,
    bound_shape: i64 = -1, // a.ids stores depth and arity of each bound wrapper
    alternative: i64 = 0, // alternate grammar selected by intrinsic identity
    foreign: bool = false, // bare eval bound to another realm’s intrinsic
    fid: i64 = -1,
    first: i64 = 0,
    count: i64 = 0,
}

struct ExprNode {
    // Every expression pays for these fields, even in a program with no
    // prepared source. The kind and adapter are small enums. Indices
    // and counts address PreparedSource records in a Wasm32 arena.
    source_adapter: i32 = 0,
    source_kind: i32 = 0,
    source_first: i32 = 0,
    source_count: i32 = 0,
    kind: i64 = 0,
    op: i64 = 0,
    a: i64 = -1,
    b: i64 = -1,
    c: i64 = -1,
    d: i64 = -1,
    num: f64 = 0.0,
    flags: i64 = 0,
    pos: i64 = 0,
}

// A directive requires the exact source spelling, with no escapes or
// line continuations even if the cooked string is identical.
fn ast_use_strict(m: const Model&, e: ExprNode) -> bool {
    return e.a == ATOM_USE_STRICT && e.pos + 11 < m.src.len && m.src[e.pos + 11] == m.src[e.pos];
}

const RESOURCE_SYNC: i64 = 1;
const RESOURCE_ASYNC: i64 = 2;

struct StmtNode {
    loop_end: i64 = -1, // extent of a for loop body for source inference
    module_format: i64 = 0,
    resource: i64 = 0, // A using binding otherwise has const semantics.
    kind: i64 = 0,
    a: i64 = -1,
    b: i64 = -1,
    c: i64 = -1,
    d: i64 = -1,
    flags: i64 = 0,
    pos: i64 = 0,
}

struct VarDecl {
    pat: i64 = -1,
    init: i64 = -1,
    pos: i64 = 0,
}

struct PatNode {
    synthetic_default: bool = false, // module export cell, no source identifier
    rest_comma: bool = false,
    kind: i64 = 0,
    a: i64 = -1,
    b: i64 = -1,
    pos: i64 = 0,
}

struct PatProp {
    key_atom: i64 = -1,
    key_expr: i64 = -1,
    pat: i64 = -1,
    flags: i64 = 0, // PF_COMPUTED | PF_SHORTHAND | PROP_SPREAD (via kind)
    is_rest: bool = false,
}

struct PropNode {
    decorators: i64 = 0,
    decorators_len: i64 = 0,
    kind: i64 = 0,
    key_atom: i64 = -1,
    key_expr: i64 = -1,
    val_expr: i64 = -1, // or func_id for method/get/set/static block
    flags: i64 = 0,
    pos: i64 = 0,
}

struct FuncNode {
    forwarded_source: i64 = -1, // candidates for the implicit derived constructor's super call
    name_atom: i64 = -1,
    params_start: i64 = 0,
    params_len: i64 = 0, // slice of ast.ids holding PatNode indices
    body_stmt: i64 = -1,
    body_expr: i64 = -1,
    flags: i64 = 0,
    pos: i64 = 0,
    source_start: i64 = 0,
    source_end: i64 = 0,
}

struct ClassNode {
    decorators: i64 = 0,
    decorators_len: i64 = 0,
    initializer: i64 = -1,
    static_initializer: i64 = -1,
    ctor: i64 = -1,
    name_atom: i64 = -1,
    super_expr: i64 = -1,
    elems_start: i64 = 0,
    elems_len: i64 = 0, // slice of ast.props
    pos: i64 = 0,
}

struct SwitchCaseNode {
    test_expr: i64 = -1, // -1 = default
    stmts_start: i64 = 0,
    stmts_len: i64 = 0,  // slice of ast.ids
    pos: i64 = 0,
}

const MODULE_JS: i64 = 0;
const MODULE_JSON: i64 = 1;
const MODULE_TEXT: i64 = 2;
const MODULE_BYTES: i64 = 3;
const MODULE_SOURCE: i64 = 4;
const MODULE_UTF8: i64 = 6; // synthetic module data, a = export name
const MODULE_HOST: i64 = 5; // synthetic module data, a = binding index

struct ModuleUnit {
    first_fid: i64 = 0,
    async_graph: bool = false,
    has_await: bool = false,
    format_id: i64 = 0,
    path: i64 = -1,
    first: i64 = 0,
    count: i64 = 0,
    fid: i64 = 0,
    failure: i64 = 0,
}

struct ModuleRequest {
    format_id: i64 = 0,
    owner: i64 = 0,
    spec: i64 = -1,
    target: i64 = -1,
}

struct ModuleExport {
    owner: i64 = 0,
    name: i64 = -1,
    target: i64 = -1,
    local: i64 = -1,
    star: bool = false,
}

root struct Ast {
    additional_modules: i64[>..] = [],
    eval_callbacks: i64 = -1, // indirect source entries for native callbacks
    empty_constructors: i64 = -1, // first of four shared empty source bodies
    prepared: PreparedSource[>..] = [],
    source_args: i64[>..] = [],
    agent_entries: i64[>..] = [], // independent host scripts referenced by EXPR_CALL.d
    entry_await: bool = false,
    entry_unit: i64 = 0, // A script prelude can precede the entry module.
    units: ModuleUnit[>..] = [],
    binary_source: i64 = -1,
    has_defer: bool = false,
    requests: ModuleRequest[>..] = [],
    exports: ModuleExport[>..] = [],
    exprs: ExprNode[>..] = [],
    stmts: StmtNode[>..] = [],
    var_decls: VarDecl[>..] = [],
    pats: PatNode[>..] = [],
    pat_props: PatProp[>..] = [],
    props: PropNode[>..] = [],
    funcs: FuncNode[>..] = [],
    classes: ClassNode[>..] = [],
    cases: SwitchCaseNode[>..] = [],
    ids: i64[>..] = [],
    // Reusable scratch stacks for recursive parser routines.
    template_stack: i64[>..] = [],
    id_stack: i64[>..<] = [],
    decl_stack: VarDecl[>..<] = [],
    prop_stack: PropNode[>..<] = [],
    pat_prop_stack: PatProp[>..<] = [],
    case_stack: SwitchCaseNode[>..<] = [],
    // Root script/module body statements.
    realm_scripts: bool = false, // multiple global environments may run the same prepared code
    prelude: i64 = -1, // separate host Script Record, executed before the entry
    root_start: i64 = 0,
    root_len: i64 = 0,
    is_strict: bool = false,
    is_module: bool = false,
}

// Labelled function declarations contribute names to the enclosing
// statement list. Preserve the label for control flow and diagnostics.
fn ast_declaration(a: const Ast&, sid: i64) -> i64 {
    var body = sid;
    while body >= 0 && a.stmts[body].kind == STMT_LABEL { body = a.stmts[body].b; }
    if body >= 0 && a.stmts[body].kind == STMT_FUNC { return body; }
    return sid;
}

fn ast_add_expr(a: Ast&, e: ExprNode) -> i64 {
    let id = a.exprs.len;
    a.exprs.push(e);
    return id;
}

fn ast_add_stmt(a: Ast&, s: StmtNode) -> i64 {
    let id = a.stmts.len;
    a.stmts.push(s);
    return id;
}

fn ast_add_pat(a: Ast&, p: PatNode) -> i64 {
    let id = a.pats.len;
    a.pats.push(p);
    return id;
}

fn ast_add_func(a: Ast&, f: FuncNode) -> i64 {
    let id = a.funcs.len;
    a.funcs.push(f);
    return id;
}

fn ast_add_class(a: Ast&, c: ClassNode) -> i64 {
    let id = a.classes.len;
    a.classes.push(c);
    return id;
}

fn ast_commit_ids(a: Ast&, mark: i64) -> i64, i64 {
    let start = a.ids.len;
    let count = a.id_stack.len - mark;
    var i = mark;
    while i < a.id_stack.len {
        a.ids.push(a.id_stack[i]);
        i += 1;
    }
    a.id_stack.resize(mark, 0);
    return start, count;
}

fn ast_commit_decls(a: Ast&, mark: i64) -> i64, i64 {
    let start = a.var_decls.len;
    let count = a.decl_stack.len - mark;
    var i = mark;
    while i < a.decl_stack.len {
        a.var_decls.push(a.decl_stack[i]);
        i += 1;
    }
    a.decl_stack.resize(mark, VarDecl {});
    return start, count;
}

fn ast_commit_props(a: Ast&, mark: i64) -> i64, i64 {
    let start = a.props.len;
    let count = a.prop_stack.len - mark;
    var i = mark;
    while i < a.prop_stack.len {
        a.props.push(a.prop_stack[i]);
        i += 1;
    }
    a.prop_stack.resize(mark, PropNode {});
    return start, count;
}

fn ast_commit_pat_props(a: Ast&, mark: i64) -> i64, i64 {
    let start = a.pat_props.len;
    let count = a.pat_prop_stack.len - mark;
    var i = mark;
    while i < a.pat_prop_stack.len {
        a.pat_props.push(a.pat_prop_stack[i]);
        i += 1;
    }
    a.pat_prop_stack.resize(mark, PatProp {});
    return start, count;
}

fn ast_commit_cases(a: Ast&, mark: i64) -> i64, i64 {
    let start = a.cases.len;
    let count = a.case_stack.len - mark;
    var i = mark;
    while i < a.case_stack.len {
        a.cases.push(a.case_stack[i]);
        i += 1;
    }
    a.case_stack.resize(mark, SwitchCaseNode {});
    return start, count;
}
