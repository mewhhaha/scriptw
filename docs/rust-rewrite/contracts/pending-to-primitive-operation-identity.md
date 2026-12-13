# Pending ToPrimitive operation identity

## Typed boundary

The named operation boundaries now own identity. The pending ToPrimitive
emitter accepts a `ToPrimitiveHint` and returns primitive inputs unchanged in
a normal completion. For objects it constructs `ValueToPrimitiveArguments`
from the input, the encoded hint, the caller's environment and the current
program. The exhaustive `to_primitive_hint_code` conversion maps Default to 0,
Number to 1 and String to 2. Arbitrary integer hints are unrepresentable
through the pending emitter's interface.

One registered `ValueToPrimitive` helper handles all three hints. Its compiler
obtains the input and hint from `ValueToPrimitiveParameters` and emits the
conversion body directly. Calling the pending emitter here would make the
helper call itself. The body passes the corresponding string to
`@@toPrimitive`. When that method is absent, the string hint tries `toString`
before `valueOf`. The default and number hints try `valueOf` first.

## Completion handling

The helper returns a `Value` on success and raises a Wasm exception with the
JavaScript exception tag on a throw. At the call site,
`call_value_helper_catching` stores a successful value with kind `Normal` and
target zero. On the catch path it restores the caller's realm, active function
and any counted call depth, then records the thrown value in a `Throw`
completion.

`CompletionLocals` preserves the value's tag, scalar and GC reference along
with the completion kind and target. The routed wrapper passes that same
completion to the exhaustive `ToPrimitiveAbruptRoute` finisher. Spec operation
dispatch propagates a throw only on the abrupt edge. On the normal path it
copies the value to the operation's output.

## Verification

The [source guards](../../../crates/scriptw-aot-wasm/tests/structure_builtins/pending_to_primitive_operation_identity_structure.rs)
check operation dispatch, completion copying and routing, hint encoding,
the sole argument constructor and the single conversion body. They also
exclude the ignored `MayThrowOperation` marker and the retired
`PendingToPrimitiveCompletion` payload and tag pair. Runtime fixtures must
separately check conversion order, error realms and thrown object identity.
