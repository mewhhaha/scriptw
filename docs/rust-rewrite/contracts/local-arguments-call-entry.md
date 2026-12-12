# Local arguments and one canonical callable body

An eligible function has one compiled body. It receives arguments in rooted
Wasm `eqref` slots. The ordinary vector entry remains the function's original
callable index and source ID. Its adapter checks vector/count agreement
and tail-enters the body with the actual callable, receiver, `new.target`,
caller Realm and calling program. Missing arguments
receive packed `undefined`. Every supplied operand runs, including extras.

| Entry | Argument slots | Admission |
| --- | ---: | --- |
| Narrow | 2 | Eligible short calls, including a counted variant for deferred reflection |
| Wide | 6 | Includes the actual count and space for the original vector when required |
| Extended | 12 | Seven to twelve formals with no observable argument list |

For strict functions with an unobserved argument list, the planner selects
narrow for up to two formals and wide for three through five. Six unobserved
formals currently retain vector dispatch. Some observers can use a counted
entry under a separate proof. Rest parameters, unsupported observers and
resumable bodies retain their ordinary argument handling.

Strict functions with plain parameters and literal defaults for numbers,
strings, Booleans, `null` or `undefined` can use fixed slots when the
arguments proof succeeds. An omitted argument and
an explicit `undefined` trigger the same initializer. An initializer that
can inspect `arguments` or run user code keeps the vector path.

The compiler checks uses of each parameter before choosing its local storage.
It can forward the incoming reference through calls, property reads, tests,
record fields and returns. Scalar uses and writes keep ordinary locals.
Captured bindings keep their environment cells. Unsupported control flow
disables this choice for the function.

A lexical call snapshots the callee before its arguments. The actual
`FunctionObject` supplies the context and defining Realm and program. A
predicted source entry must pass its code identity guard. A miss dispatches
the saved callee with the already evaluated values. Spread, incompatible
entries and oversized calls can still use the full argument vector.

For an eligible fixed-arity method call, the compiler requires the property
base and `this` to refer to the same saved receiver. It evaluates that
receiver once, performs the live property read and keeps both references
rooted while evaluating the arguments. The ordinary callable check still
runs after the arguments. A getter can throw before any argument runs.
Discarding a call's result permits dropping its packed value directly
only when the statement completion value is unobserved.

A nested call can write its result straight into the next packed operand
when the active throw target allows propagation. Short-circuit expressions
keep their left operand rooted and evaluate the right side only when selected.
Only the right operand inherits tail position. A proper tail call retires
the caller before the typed Wasm transfer. Pending cleanup and exception
handlers retain their normal completion routing.

Unknown local entries preserve the ordinary native-caller boundary. A native
call can invoke getters or Proxy callbacks; their caller reflection must see
the same opaque native caller as vector dispatch. Native tail forwarding uses
call, boundary restoration and Return; it cannot tail-transfer past that
restoration. Planned direct source calls retain their JavaScript identity
guards and source lifecycle.

The `instanceof` operator still performs its observable method lookup and
callability checks first. Its held constructor and object values then enter
completion-preserving local dispatch before constructing a fallback argument
vector. Proxy, bound, custom and ineligible handlers retain existing dispatch.
The builtin's body keeps its normal Realm and native entry protocol; this is
argument transport, not permission to bypass `OrdinaryHasInstance` observations.

Mutable captured declarations retain only an Open original-source candidate,
validated against their owning environment and cell slot. Held-Reference calls
carry these callee candidates separately from their unknown result facts.
Argument effects never strengthen that information. A known single candidate
can select a direct canonical Wasm call only after actual source-ID and defining
program guards; identity misses use the actual published typed entry.

This is one body with an adapter, not a second heap or execution backend. It
removes argument transport and dispatch work. A direct call to the body is not
by itself evidence that a native compiler inlined it.

[Runtime ABI 134](../runtime-requirements.md#runtime-abi) adds the native
wide entry for the private async-context accessor. Its argument count
distinguishes reads from writes. The nine-argument request projection
also needs the original vector to inspect values beyond the six slots.
Portable pairs and native images must agree on this layout.

Native argument-list slicing retains a fresh ValueArray whose entries refer to
the original immutable StoredValue snapshots. Its fill seed is the existing
shared Undefined snapshot, initialized by the runtime's immutable nonnull global
constant expression before any function runs. Filling and then replacing array
entries cannot mutate that snapshot or expose its identity. Function.call/bind
and Promise argument tails retain their original extent, order and tail-call
lifecycle; this removes only the otherwise unused seed allocation.
