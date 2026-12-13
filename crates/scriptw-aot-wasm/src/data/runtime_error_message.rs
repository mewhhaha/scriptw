//! Compiler-authored native error messages and admitted source diagnostics.
//!
//! Catalog constants are the only admission for compiler-authored text. The
//! same rows drive pool interning and every static throw. Source diagnostics
//! instead carry their actual IR/prepared-unit authority: only StringPool can
//! mint a pooled handle after validating its projected diagnostic text was
//! collected in this pool. This does not prove Rust identity of the IR owner.

use super::*;
use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RuntimeErrorMessage(RuntimeErrorMessageValue);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuntimeErrorMessageValue {
    Catalog(&'static str),
    CollectedSource(StringPoolToken, PooledStringIndex),
}

macro_rules! runtime_error_message_catalog {
    ($($name:ident => $text:literal),+ $(,)?) => {
        impl RuntimeErrorMessage {
            $(pub(crate) const $name: Self = Self(RuntimeErrorMessageValue::Catalog($text));)+
            pub(crate) const CATALOG: &'static [Self] = &[$(Self::$name),+];
        }
    };
}

runtime_error_message_catalog! {
    FOREIGN_NUMBER_ARGUMENT_REQUIRED => "Foreign function requires Number arguments",
    FOREIGN_STRING_ARGUMENT_REQUIRED => "Foreign function requires primitive String arguments",
    FOREIGN_BYTES_ARGUMENT_REQUIRED => "Foreign function requires Uint8Array arguments",
    FOREIGN_TRANSFER_TOO_LARGE => "Foreign transfer exceeds the supported extent",
    FOREIGN_HOST_OPERATION_FAILED => "Foreign host operation failed",
    FOREIGN_HOST_OPERATION_CANCELLED => "Host operation cancelled",
    MAXIMUM_SOURCE_CALL_STACK_SIZE_EXCEEDED => "Maximum source call stack size exceeded",
    MAXIMUM_NATIVE_RECURSION_DEPTH_EXCEEDED => "Maximum nested built-in operation depth exceeded",
    STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT => "Invalid string length: the result exceeds the maximum string length",
    BOUND_FUNCTION_NESTING_EXCEEDS_IMPLEMENTATION_LIMIT => "Function.prototype.bind: bound function nesting exceeds the implementation limit",
    BIGINT_SIZE_EXCEEDS_IMPLEMENTATION_LIMIT => "Maximum BigInt size exceeded",
    STREAM_REQUIRES_NEW => "ReadableStream constructor requires new",
    STREAM_ILLEGAL_CONSTRUCTOR => "ReadableByteStreamController cannot be constructed directly",
    STREAM_RECEIVER => "Stream operation called on an incompatible receiver",
    STREAM_LOCKED => "ReadableStream is locked",
    STREAM_RELEASED => "ReadableStreamDefaultReader has released its stream",
    STREAM_CLOSED => "ReadableStream controller is closed or errored",
    STREAM_BYTES_ONLY => "Only byte ReadableStream sources are supported",
    STREAM_BYOB_UNSUPPORTED => "BYOB and auto-allocated byte stream readers are not supported",
    STREAM_DICTIONARY => "Stream options must be an object",
    STREAM_CALLBACK => "Stream source callback must be callable",
    STREAM_HWM => "Stream highWaterMark must be nonnegative and not NaN",
    STREAM_SIZE => "A byte stream cannot have a strategy size algorithm",
    STREAM_CHUNK => "Byte stream enqueue requires a nonempty, attached ArrayBufferView",
    WEB_EVENT_REQUIRES_NEW => "Web platform constructors require new",
    WEB_EVENT_INVALID_RECEIVER => "Incompatible Web platform receiver",
    WEB_EVENT_ILLEGAL_CONSTRUCTOR => "Illegal constructor",
    WEB_EVENT_REQUIRED_ARGUMENT => "Required Web platform argument is missing",
    WEB_EVENT_INVALID_CALLBACK => "Event listener must be an object or null",
    WEB_EVENT_INVALID_SIGNAL => "Listener signal must be an AbortSignal",
    WEB_EVENT_INVALID_EVENT => "Argument must be an Event",
    WEB_EVENT_DISPATCHING => "Event is already being dispatched",
    SHADOW_REALM_REQUIRES_NEW => "ShadowRealm constructor requires new",
    TEXT_ENCODER_INVALID_RECEIVER => "TextEncoder requires a TextEncoder receiver",
    TEXT_DECODER_INVALID_RECEIVER => "TextDecoder requires a TextDecoder receiver",
    TEXT_CODEC_REQUIRES_NEW => "Text codec constructors require new",
    TEXT_DECODER_INVALID_LABEL => "Unsupported TextDecoder encoding label; this backend provides UTF-8",
    TEXT_DECODER_INVALID_DATA => "Invalid encoded data",
    TEXT_DECODER_INVALID_INPUT => "TextDecoder input must be a valid BufferSource",
    TEXT_CODEC_OPTIONS_INVALID => "Text codec options must be an object",
    SHADOW_REALM_INCOMPATIBLE_RECEIVER => "ShadowRealm method called on incompatible receiver",
    SHADOW_REALM_SOURCE_STRING => "ShadowRealm evaluate source must be a String",
    SHADOW_REALM_EXPORT_NAME_STRING => "ShadowRealm export name must be a String",
    SHADOW_REALM_CALLABLE_REQUIRED => "Only primitives and callable objects may cross a ShadowRealm boundary",
    SHADOW_REALM_ABRUPT => "ShadowRealm execution failed",
    SHADOW_REALM_MISSING_EXPORT => "ShadowRealm module has no requested export",
    TYPEDARRAY_CANNOT_BE_CALLED_OR_CONSTRUCTED_DIRECTLY => "%TypedArray% cannot be called or constructed directly",
    ACCESSOR_MUST_BE_CALLABLE => "Accessor must be callable",
    AGGREGATEERROR_ERRORS_INPUT_MUST_BE_ITERABLE => "AggregateError errors input must be iterable",
    AGGREGATEERROR_ITERATOR_METHOD_MUST_RETURN_OBJECT => "AggregateError iterator method must return object",
    AGGREGATEERROR_ITERATOR_NEXT_MUST_BE_CALLABLE => "AggregateError iterator next must be callable",
    AGGREGATEERROR_ITERATOR_NEXT_RESULT_MUST_BE_OBJECT => "AggregateError iterator next result must be object",
    AMBIGUOUS_TEMPORAL_PLAINTIME_STRING_REQUIRES_THE_T_DESIGNATOR => "Ambiguous Temporal.PlainTime string requires the T designator",
    ARRAY_ITERATOR_NEXT_CALLED_ON_INCOMPATIBLE_RECEIVER => "Array Iterator next called on incompatible receiver",
    ARRAY_ACCUMULATION_INDEX_EXCEEDS_EXACT_BACKEND_RANGE => "Array accumulation index exceeds exact backend range",
    ARRAY_SPECIES_CONSTRUCTOR_IS_NOT_A_CONSTRUCTOR => "Array species constructor is not a constructor",
    ARRAY_FROM_CALLED_ON_NULL_OR_UNDEFINED => "Array.from called on null or undefined",
    ARRAY_FROM_INDEX_PROPERTY_IS_NON_CONFIGURABLE => "Array.from index property is non-configurable",
    ARRAY_FROM_ITERATOR_METHOD_MUST_BE_CALLABLE => "Array.from iterator method must be callable",
    ARRAY_FROM_ITERATOR_METHOD_MUST_RETURN_OBJECT => "Array.from iterator method must return object",
    ARRAY_FROM_ITERATOR_NEXT_MUST_BE_CALLABLE => "Array.from iterator next must be callable",
    ARRAY_FROM_ITERATOR_NEXT_RESULT_MUST_BE_OBJECT => "Array.from iterator next result must be object",
    ARRAY_FROM_MAPPER_IS_NOT_CALLABLE => "Array.from mapper is not callable",
    ARRAY_FROM_ITERATOR_PRODUCED_TOO_MANY_VALUES => "Array.from iterator produced too many values",
    ARRAY_FROM_TARGET_IS_NOT_EXTENSIBLE => "Array.from target is not extensible",
    ARRAY_FROMASYNC_INPUT_IS_NULL_OR_UNDEFINED => "Array.fromAsync input is null or undefined",
    ARRAY_FROMASYNC_ITERATOR_METHOD_IS_NOT_CALLABLE => "Array.fromAsync iterator method is not callable",
    ARRAY_FROMASYNC_ITERATOR_METHOD_MUST_RETURN_OBJECT => "Array.fromAsync iterator method must return object",
    ARRAY_FROMASYNC_ITERATOR_NEXT_IS_NOT_CALLABLE => "Array.fromAsync iterator next is not callable",
    ARRAY_FROMASYNC_ITERATOR_NEXT_RESULT_MUST_BE_OBJECT => "Array.fromAsync iterator next result must be object",
    ARRAY_FROMASYNC_ITERATOR_PRODUCED_TOO_MANY_VALUES => "Array.fromAsync iterator produced too many values",
    ARRAY_FROMASYNC_MAPPER_IS_NOT_CALLABLE => "Array.fromAsync mapper is not callable",
    ARRAY_OF_INDEX_PROPERTY_IS_NON_CONFIGURABLE => "Array.of index property is non-configurable",
    ARRAY_OF_TARGET_IS_NOT_EXTENSIBLE => "Array.of target is not extensible",
    ARRAY_PROTOTYPE_ITERATOR_METHOD_CALLED_ON_NULL_OR_UNDEFINED => "Array.prototype iterator method called on null or undefined",
    ARRAY_PROTOTYPE_AT_CALLED_ON_NULL_OR_UNDEFINED => "Array.prototype.at called on null or undefined",
    ARRAY_PROTOTYPE_CONCAT_CALLED_ON_NULL_OR_UNDEFINED => "Array.prototype.concat called on null or undefined",
    ARRAY_PROTOTYPE_CONCAT_CANNOT_ADD_PROPERTY_TO_NON_EXTENSIBLE_TARGET => "Array.prototype.concat cannot add property to non-extensible target",
    ARRAY_PROTOTYPE_CONCAT_CANNOT_DEFINE_NON_CONFIGURABLE_TARGET_PROPERTY => "Array.prototype.concat cannot define non-configurable target property",
    ARRAY_PROTOTYPE_CONCAT_CONSTRUCTOR_IS_NOT_OBJECT => "Array.prototype.concat constructor is not object",
    ARRAY_PROTOTYPE_CONCAT_RESULT_EXCEEDS_MAXIMUM_SAFE_LENGTH => "Array.prototype.concat result exceeds maximum safe length",
    HOST_TASK_CALLBACK_IS_NOT_CALLABLE => "Scheduled callback is not callable",
    ARRAY_PROTOTYPE_EVERY_CALLBACK_IS_NOT_CALLABLE => "Array.prototype.every callback is not callable",
    ARRAY_PROTOTYPE_FILTER_CALLBACK_IS_NOT_CALLABLE => "Array.prototype.filter callback is not callable",
    ARRAY_PROTOTYPE_FIND_PREDICATE_IS_NOT_CALLABLE => "Array.prototype.find predicate is not callable",
    ARRAY_PROTOTYPE_FINDINDEX_PREDICATE_IS_NOT_CALLABLE => "Array.prototype.findIndex predicate is not callable",
    ARRAY_PROTOTYPE_FINDLAST_PREDICATE_IS_NOT_CALLABLE => "Array.prototype.findLast predicate is not callable",
    ARRAY_PROTOTYPE_FINDLASTINDEX_PREDICATE_IS_NOT_CALLABLE => "Array.prototype.findLastIndex predicate is not callable",
    ARRAY_PROTOTYPE_FLAT_CALLED_ON_NULL_OR_UNDEFINED => "Array.prototype.flat called on null or undefined",
    ARRAY_PROTOTYPE_FLAT_RESULT_EXCEEDS_THE_MAXIMUM_SAFE_LENGTH => "Array.prototype.flat result exceeds the maximum safe length",
    ARRAY_PROTOTYPE_FLAT_CONSTRUCTOR_IS_NOT_OBJECT => "Array.prototype.flat constructor is not object",
    ARRAY_PROTOTYPE_FLAT_RECEIVER_IS_NOT_ARRAY => "Array.prototype.flat receiver is not array",
    ARRAY_PROTOTYPE_FLATMAP_CANNOT_ADD_PROPERTY_TO_NON_EXTENSIBLE_TARGET => "Array.prototype.flatMap cannot add property to non-extensible target",
    ARRAY_PROTOTYPE_FLATMAP_CANNOT_DEFINE_NON_CONFIGURABLE_TARGET_PROPERTY => "Array.prototype.flatMap cannot define non-configurable target property",
    ARRAY_PROTOTYPE_FLATMAP_MAPPER_IS_NOT_CALLABLE => "Array.prototype.flatMap mapper is not callable",
    ARRAY_PROTOTYPE_FLATMAP_RESULT_EXCEEDS_THE_MAXIMUM_SAFE_LENGTH => "Array.prototype.flatMap result exceeds the maximum safe length",
    ARRAY_PROTOTYPE_FOREACH_CALLBACK_IS_NOT_CALLABLE => "Array.prototype.forEach callback is not callable",
    ARRAY_PROTOTYPE_FOREACH_CALLED_ON_NULL_OR_UNDEFINED => "Array.prototype.forEach called on null or undefined",
    ARRAY_PROTOTYPE_INDEXOF_CALLED_ON_NULL_OR_UNDEFINED => "Array.prototype.indexOf called on null or undefined",
    ARRAY_PROTOTYPE_LASTINDEXOF_CALLED_ON_NULL_OR_UNDEFINED => "Array.prototype.lastIndexOf called on null or undefined",
    ARRAY_PROTOTYPE_MAP_MAPPER_IS_NOT_CALLABLE => "Array.prototype.map mapper is not callable",
    ARRAY_PROTOTYPE_PUSH_INDEX_WRITE_FAILED => "Array.prototype.push index write failed",
    ARRAY_PROTOTYPE_PUSH_LENGTH_EXCEEDS_SAFE_INTEGER => "Array.prototype.push length exceeds safe integer",
    ARRAY_PROTOTYPE_PUSH_LENGTH_IS_NOT_WRITABLE => "Array.prototype.push length is not writable",
    ARRAY_PROTOTYPE_PUSH_RECEIVER_IS_NOT_ARRAY => "Array.prototype.push receiver is not array",
    ARRAY_PROTOTYPE_REDUCE_CALLBACK_IS_NOT_CALLABLE => "Array.prototype.reduce callback is not callable",
    ARRAY_PROTOTYPE_REDUCERIGHT_CALLBACK_IS_NOT_CALLABLE => "Array.prototype.reduceRight callback is not callable",
    ARRAY_PROTOTYPE_SHIFT_CALLED_ON_NULL_OR_UNDEFINED => "Array.prototype.shift called on null or undefined",
    ARRAY_PROTOTYPE_SHIFT_CANNOT_DELETE_PROPERTY => "Array.prototype.shift cannot delete property",
    ARRAY_PROTOTYPE_SHIFT_CANNOT_MODIFY_A_STRING => "Array.prototype.shift cannot modify a string",
    ARRAY_PROTOTYPE_SOME_CALLBACK_IS_NOT_CALLABLE => "Array.prototype.some callback is not callable",
    ARRAY_PROTOTYPE_TOLOCALESTRING_CALLED_ON_NULL_OR_UNDEFINED => "Array.prototype.toLocaleString called on null or undefined",
    ARRAY_PROTOTYPE_TOLOCALESTRING_ELEMENT_METHOD_IS_NOT_CALLABLE => "Array.prototype.toLocaleString element method is not callable",
    ARRAY_PROTOTYPE_TOSPLICED_RESULT_EXCEEDS_MAXIMUM_SAFE_LENGTH => "Array.prototype.toSpliced result exceeds maximum safe length",
    ARRAY_PROTOTYPE_UNSHIFT_CALLED_ON_NULL_OR_UNDEFINED => "Array.prototype.unshift called on null or undefined",
    ARRAY_PROTOTYPE_UNSHIFT_CANNOT_DELETE_DESTINATION_PROPERTY => "Array.prototype.unshift cannot delete destination property",
    ARRAY_PROTOTYPE_UNSHIFT_CANNOT_MODIFY_A_STRING => "Array.prototype.unshift cannot modify a string",
    ARRAY_PROTOTYPE_UNSHIFT_LENGTH_EXCEEDS_SAFE_INTEGER => "Array.prototype.unshift length exceeds safe integer",
    ARRAY_PROTOTYPE_WITH_INDEX_OUT_OF_RANGE => "Array.prototype.with index out of range",
    ARRAYBUFFER_ALLOCATION_SIZE_IS_TOO_LARGE => "ArrayBuffer allocation size is too large",
    ARRAYBUFFER_BYTELENGTH_GETTER_REQUIRES_ARRAYBUFFER => "ArrayBuffer byteLength getter requires ArrayBuffer",
    ARRAYBUFFER_CONSTRUCTOR_REQUIRES_NEW => "ArrayBuffer constructor requires new",
    ARRAYBUFFER_DETACHED_GETTER_REQUIRES_ARRAYBUFFER => "ArrayBuffer detached getter requires ArrayBuffer",
    ARRAYBUFFER_IMMUTABLE_GETTER_REQUIRES_ARRAYBUFFER => "ArrayBuffer immutable getter requires ArrayBuffer",
    ARRAYBUFFER_MAXBYTELENGTH_GETTER_REQUIRES_ARRAYBUFFER => "ArrayBuffer maxByteLength getter requires ArrayBuffer",
    ARRAYBUFFER_RECEIVER_IS_IMMUTABLE => "ArrayBuffer receiver is immutable",
    ARRAYBUFFER_RESIZABLE_GETTER_REQUIRES_ARRAYBUFFER => "ArrayBuffer resizable getter requires ArrayBuffer",
    ARRAYBUFFER_RESIZE_LENGTH_IS_OUT_OF_RANGE => "ArrayBuffer resize length is out of range",
    ARRAYBUFFER_RESIZE_RECEIVER_IS_NOT_RESIZABLE_ARRAYBUFFER => "ArrayBuffer resize receiver is not resizable ArrayBuffer",
    ARRAYBUFFER_SLICE_RECEIVER_IS_DETACHED => "ArrayBuffer slice receiver is detached",
    ARRAYBUFFER_SLICE_RECEIVER_IS_NOT_ARRAYBUFFER => "ArrayBuffer slice receiver is not ArrayBuffer",
    ARRAYBUFFER_SLICE_SOURCE_IS_SHORTER_THAN_THE_RESOLVED_FINAL_BOUND => "ArrayBuffer slice source is shorter than the resolved final bound",
    ARRAYBUFFER_SPECIES_CONSTRUCTOR_RETURNED_INVALID_ARRAYBUFFER => "ArrayBuffer species constructor returned invalid ArrayBuffer",
    ARRAYBUFFER_TRANSFER_LENGTH_IS_OUT_OF_RANGE => "ArrayBuffer transfer length is out of range",
    ARRAYBUFFER_TRANSFER_RECEIVER_IS_DETACHED => "ArrayBuffer transfer receiver is detached",
    ARRAYBUFFER_TRANSFER_RECEIVER_IS_NOT_ARRAYBUFFER => "ArrayBuffer transfer receiver is not ArrayBuffer",
    ASYNCDISPOSABLESTACK_CONSTRUCTOR_REQUIRES_NEW => "AsyncDisposableStack constructor requires new",
    ASYNCDISPOSABLESTACK_IS_ALREADY_DISPOSED => "AsyncDisposableStack is already disposed",
    ASYNCDISPOSABLESTACK_METHOD_RECEIVER_DOES_NOT_HAVE_ASYNCDISPOSABLESTATE => "AsyncDisposableStack method receiver does not have [[AsyncDisposableState]]",
    ASYNCDISPOSABLESTACK_METHOD_RECEIVER_IS_NOT_AN_OBJECT => "AsyncDisposableStack method receiver is not an object",
    ASYNCDISPOSABLESTACK_PROTOTYPE_ADOPT_ONDISPOSEASYNC_IS_NOT_CALLABLE => "AsyncDisposableStack.prototype.adopt onDisposeAsync is not callable",
    ASYNCDISPOSABLESTACK_PROTOTYPE_DEFER_ONDISPOSEASYNC_IS_NOT_CALLABLE => "AsyncDisposableStack.prototype.defer onDisposeAsync is not callable",
    ASYNCDISPOSABLESTACK_PROTOTYPE_USE_DISPOSE_METHOD_IS_NOT_CALLABLE => "AsyncDisposableStack.prototype.use dispose method is not callable",
    ASYNCDISPOSABLESTACK_PROTOTYPE_USE_VALUE_IS_NOT_AN_OBJECT => "AsyncDisposableStack.prototype.use value is not an object",
    ASYNCDISPOSABLESTACK_PROTOTYPE_USE_VALUE_IS_NOT_DISPOSABLE => "AsyncDisposableStack.prototype.use value is not disposable",
    ASYNCGENERATOR_METHOD_CALLED_ON_INCOMPATIBLE_RECEIVER => "AsyncGenerator method called on incompatible receiver",
    ASYNCITERATOR_ASYNCDISPOSE_RECEIVER_IS_NULL_OR_UNDEFINED => "AsyncIterator asyncDispose receiver is null or undefined",
    ASYNCITERATOR_ASYNCDISPOSE_RETURN_METHOD_IS_NOT_CALLABLE => "AsyncIterator asyncDispose return method is not callable",
    ATOMICS_ADD_INDEX_OUT_OF_RANGE => "Atomics.add index out of range",
    ATOMICS_ADD_REQUIRES_AN_INTEGER_TYPED_ARRAY => "Atomics.add requires an integer typed array",
    ATOMICS_AND_INDEX_OUT_OF_RANGE => "Atomics.and index out of range",
    ATOMICS_AND_REQUIRES_AN_INTEGER_TYPED_ARRAY => "Atomics.and requires an integer typed array",
    ATOMICS_COMPAREEXCHANGE_INDEX_OUT_OF_RANGE => "Atomics.compareExchange index out of range",
    ATOMICS_COMPAREEXCHANGE_REQUIRES_AN_INTEGER_TYPED_ARRAY => "Atomics.compareExchange requires an integer typed array",
    ATOMICS_EXCHANGE_INDEX_OUT_OF_RANGE => "Atomics.exchange index out of range",
    ATOMICS_EXCHANGE_REQUIRES_AN_INTEGER_TYPED_ARRAY => "Atomics.exchange requires an integer typed array",
    ATOMICS_LOAD_INDEX_OUT_OF_RANGE => "Atomics.load index out of range",
    ATOMICS_LOAD_REQUIRES_AN_INTEGER_TYPED_ARRAY => "Atomics.load requires an integer typed array",
    ATOMICS_NOTIFY_INDEX_OUT_OF_RANGE => "Atomics.notify index out of range",
    ATOMICS_NOTIFY_REQUIRES_AN_INT32ARRAY_OR_BIGINT64ARRAY => "Atomics.notify requires an Int32Array or BigInt64Array",
    ATOMICS_OR_INDEX_OUT_OF_RANGE => "Atomics.or index out of range",
    ATOMICS_OR_REQUIRES_AN_INTEGER_TYPED_ARRAY => "Atomics.or requires an integer typed array",
    ATOMICS_PAUSE_ITERATIONNUMBER_MUST_BE_A_FINITE_INTEGRAL_NUMBER => "Atomics.pause iterationNumber must be a finite integral Number",
    ATOMICS_STORE_INDEX_OUT_OF_RANGE => "Atomics.store index out of range",
    ATOMICS_STORE_REQUIRES_AN_INTEGER_TYPED_ARRAY => "Atomics.store requires an integer typed array",
    ATOMICS_SUB_INDEX_OUT_OF_RANGE => "Atomics.sub index out of range",
    ATOMICS_SUB_REQUIRES_AN_INTEGER_TYPED_ARRAY => "Atomics.sub requires an integer typed array",
    ATOMICS_WAIT_CANNOT_SUSPEND_THE_CURRENT_AGENT => "Atomics.wait cannot suspend the current agent",
    ATOMICS_WAIT_INDEX_OUT_OF_RANGE => "Atomics.wait index out of range",
    ATOMICS_WAIT_REQUIRES_A_SHARED_INT32ARRAY_OR_BIGINT64ARRAY => "Atomics.wait requires a shared Int32Array or BigInt64Array",
    ATOMICS_WAITASYNC_INDEX_OUT_OF_RANGE => "Atomics.waitAsync index out of range",
    ATOMICS_WAITASYNC_REQUIRES_A_SHARED_INT32ARRAY_OR_BIGINT64ARRAY => "Atomics.waitAsync requires a shared Int32Array or BigInt64Array",
    ATOMICS_XOR_INDEX_OUT_OF_RANGE => "Atomics.xor index out of range",
    ATOMICS_XOR_REQUIRES_AN_INTEGER_TYPED_ARRAY => "Atomics.xor requires an integer typed array",
    BASE64_OUTPUT_IS_TOO_LARGE => "Base64 output is too large",
    BIGINT_DIVISION_BY_ZERO => "BigInt division by zero",
    BIGINT_EXPONENT_MUST_BE_NON_NEGATIVE => "BigInt exponent must be non-negative",
    BIGINT_IS_NOT_A_CONSTRUCTOR => "BigInt is not a constructor",
    BIGINT_PROTOTYPE_TOSTRING_RADIX_OUT_OF_RANGE => "BigInt.prototype.toString radix out of range",
    BIGINTS_DO_NOT_SUPPORT_UNSIGNED_RIGHT_SHIFT => "BigInts do not support unsigned right shift",
    BOOLEAN_PROTOTYPE_METHOD_REQUIRES_A_BOOLEAN_RECEIVER => "Boolean.prototype method requires a Boolean receiver",
    CANNOT_ADD_PROPERTY_TO_NON_EXTENSIBLE_ARRAY => "Cannot add property to non-extensible array",
    CANNOT_ADD_PROPERTY_TO_NON_EXTENSIBLE_OBJECT => "Cannot add property to non-extensible object",
    CANNOT_ADD_PROPERTY_TO_NON_EXTENSIBLE_TARGET => "Cannot add property to non-extensible target",
    CANNOT_ASSIGN_INHERITED_TYPED_ARRAY_INDEX_ON_RECEIVER => "Cannot assign inherited typed array index on receiver",
    CANNOT_ASSIGN_TO_STRING_PROPERTY => "Cannot assign to String property",
    CANNOT_ASSIGN_TO_ARGUMENTS_INDEX => "Cannot assign to arguments index",
    CANNOT_ASSIGN_TO_ARGUMENTS_PROPERTY => "Cannot assign to arguments property",
    CANNOT_ASSIGN_TO_ARGUMENTS_CALLEE => "Cannot assign to arguments.callee",
    CANNOT_ASSIGN_TO_ARGUMENTS_LENGTH => "Cannot assign to arguments.length",
    CANNOT_ASSIGN_TO_ARRAY_INDEX => "Cannot assign to array index",
    CANNOT_ASSIGN_TO_ARRAY_LENGTH => "Cannot assign to array length",
    CANNOT_ASSIGN_TO_ARRAY_PROPERTY => "Cannot assign to array property",
    CANNOT_ASSIGN_TO_INHERITED_ACCESSOR_WITHOUT_SETTER => "Cannot assign to inherited accessor without setter",
    CANNOT_ASSIGN_TO_INHERITED_READ_ONLY_PROPERTY => "Cannot assign to inherited read only property",
    CANNOT_ASSIGN_TO_MODULE_NAMESPACE_PROPERTY => "Cannot assign to module namespace property",
    CANNOT_ASSIGN_TO_PROPERTY => "Cannot assign to property",
    CANNOT_ASSIGN_TO_READ_ONLY_PROPERTY_CONSTRUCTOR_OF_ITERATOR_PROTOTYPE => "Cannot assign to read only property 'constructor' of %Iterator.prototype%",
    CANNOT_ASSIGN_TO_READ_ONLY_PROPERTY_SYMBOL_TOSTRINGTAG_OF_ITERATOR_PROTOTYPE => "Cannot assign to read only property Symbol.toStringTag of %Iterator.prototype%",
    CANNOT_ASSIGN_TO_READ_ONLY_PROPERTY => "Cannot assign to read only property",
    CANNOT_ASSIGN_TO_SUPER_PROPERTY => "Cannot assign to super property",
    CANNOT_CHANGE_ENUMERABLE_FLAG_OF_NON_CONFIGURABLE_ARGUMENTS_CALLEE => "Cannot change enumerable flag of non-configurable arguments.callee",
    CANNOT_CHANGE_KIND_OF_NON_CONFIGURABLE_ARGUMENTS_CALLEE => "Cannot change kind of non-configurable arguments.callee",
    CANNOT_CHANGE_NON_CONFIGURABLE_ARGUMENTS_CALLEE_ACCESSOR => "Cannot change non-configurable arguments.callee accessor",
    CANNOT_CHANGE_NON_WRITABLE_ARGUMENTS_CALLEE => "Cannot change non-writable arguments.callee",
    CANNOT_CONVERT_BIGINT_TO_NUMBER => "Cannot convert BigInt to number",
    CANNOT_CONVERT_SYMBOL_TO_NUMBER => "Cannot convert Symbol to number",
    CANNOT_CONVERT_A_SYMBOL_VALUE_TO_A_NUMBER => "Cannot convert a Symbol value to a number",
    CANNOT_CONVERT_A_SYMBOL_VALUE_TO_A_STRING => "Cannot convert a Symbol value to a string",
    CANNOT_CONVERT_OBJECT_TO_NUMBER => "Cannot convert object to number",
    CANNOT_CONVERT_OBJECT_TO_PRIMITIVE_VALUE => "Cannot convert object to primitive value",
    CANNOT_CONVERT_UNDEFINED_OR_NULL_TO_OBJECT => "Cannot convert undefined or null to object",
    CANNOT_DEFINE_ARGUMENTS_INDEX_ON_A_NON_EXTENSIBLE_OBJECT => "Cannot define arguments index on a non-extensible object",
    CANNOT_DEFINE_ARRAY_INDEX_BEYOND_NON_WRITABLE_LENGTH => "Cannot define array index beyond non-writable length",
    CANNOT_DEFINE_ARRAY_LENGTH => "Cannot define array length",
    CANNOT_DEFINE_INCOMPATIBLE_TYPEDARRAY_INDEX_DESCRIPTOR => "Cannot define incompatible TypedArray index descriptor",
    CANNOT_DEFINE_NON_CONFIGURABLE_TARGET_PROPERTY => "Cannot define non-configurable target property",
    CANNOT_DEFINE_PROPERTY_ON_NON_EXTENSIBLE_OBJECT => "Cannot define property on non-extensible object",
    CANNOT_DELETE_PROPERTY => "Cannot delete property",
    CANNOT_DESTRUCTURE_UNDEFINED_OR_NULL => "Cannot destructure undefined or null",
    CANNOT_MAKE_NON_CONFIGURABLE_ARGUMENTS_CALLEE_WRITABLE => "Cannot make non-configurable arguments.callee writable",
    CANNOT_MIX_BIGINT_AND_OTHER_TYPES => "Cannot mix BigInt and other types",
    CANNOT_READ_PROPERTIES_OF_NULL_OR_UNDEFINED => "Cannot read properties of null or undefined",
    CANNOT_REDEFINE_ARRAY_INDEX_PROPERTY => "Cannot redefine array index property",
    CANNOT_REDEFINE_MODULE_NAMESPACE_PROPERTY => "Cannot redefine module namespace property",
    CANNOT_REDEFINE_NON_CONFIGURABLE_ARGUMENTS_PROPERTY => "Cannot redefine non-configurable arguments property",
    CANNOT_REDEFINE_NON_CONFIGURABLE_ARGUMENTS_CALLEE => "Cannot redefine non-configurable arguments.callee",
    CANNOT_REDEFINE_NON_CONFIGURABLE_PROPERTY => "Cannot redefine non-configurable property",
    CONSTRUCTED_TARGET_IS_NOT_A_TYPED_ARRAY => "Constructed target is not a typed array",
    CONSTRUCTED_TYPED_ARRAY_IS_TOO_SMALL => "Constructed typed array is too small",
    CONSTRUCTOR_PROXY_REQUIRES_NEW => "Constructor Proxy requires 'new'",
    CONVERTING_CIRCULAR_STRUCTURE_TO_JSON => "Converting circular structure to JSON",
    CREATEDATAPROPERTYORTHROW_TARGET_IS_NOT_AN_OBJECT => "CreateDataPropertyOrThrow target is not an object",
    CURRENCY_STYLE_REQUIRES_A_CURRENCY_OPTION => "Currency style requires a currency option",
    DATAVIEW_ACCESSOR_REQUIRES_DATAVIEW => "DataView accessor requires DataView",
    DATAVIEW_BACKING_BUFFER_IS_DETACHED => "DataView backing buffer is detached",
    DATAVIEW_BACKING_BUFFER_IS_IMMUTABLE => "DataView backing buffer is immutable",
    DATAVIEW_BYTELENGTH_OUT_OF_BOUNDS => "DataView byteLength out of bounds",
    DATAVIEW_BYTEOFFSET_OUT_OF_BOUNDS => "DataView byteOffset out of bounds",
    DATAVIEW_CONSTRUCTOR_REQUIRES_ARRAYBUFFER => "DataView constructor requires ArrayBuffer",
    DATAVIEW_CONSTRUCTOR_REQUIRES_NEW => "DataView constructor requires new",
    DATAVIEW_GETBIGINT64_INDEX_OUT_OF_BOUNDS => "DataView getBigInt64 index out of bounds",
    DATAVIEW_GETBIGUINT64_INDEX_OUT_OF_BOUNDS => "DataView getBigUint64 index out of bounds",
    DATAVIEW_GETFLOAT16_INDEX_OUT_OF_BOUNDS => "DataView getFloat16 index out of bounds",
    DATAVIEW_GETFLOAT32_INDEX_OUT_OF_BOUNDS => "DataView getFloat32 index out of bounds",
    DATAVIEW_GETFLOAT64_INDEX_OUT_OF_BOUNDS => "DataView getFloat64 index out of bounds",
    DATAVIEW_GETINT16_INDEX_OUT_OF_BOUNDS => "DataView getInt16 index out of bounds",
    DATAVIEW_GETINT32_INDEX_OUT_OF_BOUNDS => "DataView getInt32 index out of bounds",
    DATAVIEW_GETINT8_INDEX_OUT_OF_BOUNDS => "DataView getInt8 index out of bounds",
    DATAVIEW_GETUINT16_INDEX_OUT_OF_BOUNDS => "DataView getUint16 index out of bounds",
    DATAVIEW_GETUINT32_INDEX_OUT_OF_BOUNDS => "DataView getUint32 index out of bounds",
    DATAVIEW_GETUINT8_INDEX_OUT_OF_BOUNDS => "DataView getUint8 index out of bounds",
    DATAVIEW_SETBIGINT64_INDEX_OUT_OF_BOUNDS => "DataView setBigInt64 index out of bounds",
    DATAVIEW_SETBIGUINT64_INDEX_OUT_OF_BOUNDS => "DataView setBigUint64 index out of bounds",
    DATAVIEW_SETFLOAT16_INDEX_OUT_OF_BOUNDS => "DataView setFloat16 index out of bounds",
    DATAVIEW_SETFLOAT32_INDEX_OUT_OF_BOUNDS => "DataView setFloat32 index out of bounds",
    DATAVIEW_SETFLOAT64_INDEX_OUT_OF_BOUNDS => "DataView setFloat64 index out of bounds",
    DATAVIEW_SETUINT16_INDEX_OUT_OF_BOUNDS => "DataView setUint16 index out of bounds",
    DATAVIEW_SETUINT32_INDEX_OUT_OF_BOUNDS => "DataView setUint32 index out of bounds",
    DATAVIEW_SETUINT8_INDEX_OUT_OF_BOUNDS => "DataView setUint8 index out of bounds",
    DATE_METHOD_RECEIVER_IS_NOT_DATE => "Date method receiver is not Date",
    DATE_TOISOSTRING_METHOD_IS_NOT_CALLABLE => "Date toISOString method is not callable",
    DATE_VALUE_IS_NOT_FINITE => "Date value is not finite",
    DATE_PROTOTYPE_TOLOCALEDATESTRING_DOES_NOT_SUPPORT_THE_TIMESTYLE_OPTION => "Date.prototype.toLocaleDateString does not support the timeStyle option",
    DATE_PROTOTYPE_TOLOCALETIMESTRING_DOES_NOT_SUPPORT_THE_DATESTYLE_OPTION => "Date.prototype.toLocaleTimeString does not support the dateStyle option",
    DATE_PROTOTYPE_SYMBOL_TOPRIMITIVE_HINT_MUST_BE_DEFAULT_NUMBER_OR_STRING => "Date.prototype[Symbol.toPrimitive] hint must be \"default\", \"number\", or \"string\"",
    DATE_PROTOTYPE_SYMBOL_TOPRIMITIVE_RECEIVER_IS_NOT_AN_OBJECT => "Date.prototype[Symbol.toPrimitive] receiver is not an object",
    DELETEPROPERTYORTHROW_TARGET_IS_NOT_AN_OBJECT => "DeletePropertyOrThrow target is not an object",
    DISPOSABLESTACK_CONSTRUCTOR_REQUIRES_NEW => "DisposableStack constructor requires new",
    DISPOSABLESTACK_IS_ALREADY_DISPOSED => "DisposableStack is already disposed",
    DISPOSABLESTACK_METHOD_RECEIVER_DOES_NOT_HAVE_DISPOSABLESTATE => "DisposableStack method receiver does not have [[DisposableState]]",
    DISPOSABLESTACK_METHOD_RECEIVER_IS_NOT_AN_OBJECT => "DisposableStack method receiver is not an object",
    DISPOSABLESTACK_PROTOTYPE_ADOPT_ONDISPOSE_IS_NOT_CALLABLE => "DisposableStack.prototype.adopt onDispose is not callable",
    DISPOSABLESTACK_PROTOTYPE_DEFER_ONDISPOSE_IS_NOT_CALLABLE => "DisposableStack.prototype.defer onDispose is not callable",
    DISPOSABLESTACK_PROTOTYPE_USE_DISPOSE_METHOD_IS_NOT_CALLABLE => "DisposableStack.prototype.use dispose method is not callable",
    DISPOSABLESTACK_PROTOTYPE_USE_VALUE_IS_NOT_AN_OBJECT => "DisposableStack.prototype.use value is not an object",
    DISPOSABLESTACK_PROTOTYPE_USE_VALUE_IS_NOT_DISPOSABLE => "DisposableStack.prototype.use value is not disposable",
    DO_NOT_KNOW_HOW_TO_SERIALIZE_A_BIGINT => "Do not know how to serialize a BigInt",
    ERROR_STACK_ACCESSOR_REQUIRES_OBJECT_RECEIVER => "Error stack accessor requires object receiver",
    ERROR_STACK_SETTER_REQUIRES_STRING => "Error stack setter requires a String value",
    ERROR_STACK_SETTER_CANNOT_WRITE_HOME_PROTOTYPE => "Error stack setter cannot write its home prototype",
    ERROR_PROTOTYPE_TOSTRING_RECEIVER_IS_NOT_OBJECT => "Error.prototype.toString receiver is not object",
    FINALIZATIONREGISTRY_CLEANUP_CALLBACK_IS_NOT_CALLABLE => "FinalizationRegistry cleanup callback is not callable",
    FINALIZATIONREGISTRY_CONSTRUCTOR_REQUIRES_NEW => "FinalizationRegistry constructor requires new",
    FINALIZATIONREGISTRY_METHOD_RECEIVER_DOES_NOT_HAVE_CELLS => "FinalizationRegistry method receiver does not have [[Cells]]",
    FINALIZATIONREGISTRY_TARGET_AND_HOLDINGS_MUST_NOT_BE_THE_SAME_VALUE => "FinalizationRegistry target and holdings must not be the same value",
    FINALIZATIONREGISTRY_TARGET_CANNOT_BE_HELD_WEAKLY => "FinalizationRegistry target cannot be held weakly",
    FINALIZATIONREGISTRY_UNREGISTER_TOKEN_CANNOT_BE_HELD_WEAKLY => "FinalizationRegistry unregister token cannot be held weakly",
    FIRST_ARGUMENT_TO_STRING_PROTOTYPE_ENDSWITH_MUST_NOT_BE_A_REGEXP => "First argument to String.prototype.endsWith must not be a RegExp",
    FIRST_ARGUMENT_TO_STRING_PROTOTYPE_INCLUDES_MUST_NOT_BE_A_REGEXP => "First argument to String.prototype.includes must not be a RegExp",
    FIRST_ARGUMENT_TO_STRING_PROTOTYPE_STARTSWITH_MUST_NOT_BE_A_REGEXP => "First argument to String.prototype.startsWith must not be a RegExp",
    FUNCTION_HAS_NON_OBJECT_PROTOTYPE_IN_INSTANCEOF_CHECK => "Function has non-object prototype in instanceof check",
    FUNCTION_PROTOTYPE_APPLY_ARGUMENT_LIST_MUST_BE_ARRAY_LIKE => "Function.prototype.apply argument list must be array-like",
    FUNCTION_PROTOTYPE_APPLY_RECEIVER_IS_NOT_CALLABLE => "Function.prototype.apply receiver is not callable",
    FUNCTION_PROTOTYPE_BIND_RECEIVER_IS_NOT_CALLABLE => "Function.prototype.bind receiver is not callable",
    FUNCTION_PROTOTYPE_TOSTRING_RECEIVER_IS_NOT_CALLABLE => "Function.prototype.toString receiver is not callable",
    GENERATOR_IS_ALREADY_RUNNING => "Generator is already running",
    GENERATOR_METHOD_CALLED_ON_INCOMPATIBLE_RECEIVER => "Generator method called on incompatible receiver",
    GET_TARGET_IS_NOT_AN_OBJECT => "Get target is not an object",
    GETMETHOD_TARGET_IS_NOT_CALLABLE => "GetMethod target is not callable",
    HASOWNPROPERTY_TARGET_IS_NOT_AN_OBJECT => "HasOwnProperty target is not an object",
    HEXADECIMAL_OUTPUT_IS_TOO_LARGE => "Hexadecimal output is too large",
    HEXADECIMAL_STRING_LENGTH_MUST_BE_EVEN => "Hexadecimal string length must be even",
    INTL_COLLATOR_METHOD_REQUIRES_A_COLLATOR_RECEIVER => "Intl.Collator method requires a Collator receiver",
    INTL_DATETIMEFORMAT_DOES_NOT_SUPPORT_TEMPORAL_ZONEDDATETIME => "Intl.DateTimeFormat does not support Temporal.ZonedDateTime",
    INTL_DATETIMEFORMAT_PROTOTYPE_FORMATRANGE_CALLED_ON_A_NON_INTL_DATETIMEFORMAT_OBJECT => "Intl.DateTimeFormat.prototype.formatRange called on a non-Intl.DateTimeFormat object",
    INTL_DATETIMEFORMAT_PROTOTYPE_FORMATRANGE_STARTDATE_AND_ENDDATE_MUST_BE_DEFINED => "Intl.DateTimeFormat.prototype.formatRange startDate and endDate must be defined",
    INTL_DATETIMEFORMAT_PROTOTYPE_FORMATRANGE_STARTDATE_AND_ENDDATE_MUST_BE_THE_SAME_TYPE => "Intl.DateTimeFormat.prototype.formatRange startDate and endDate must be the same type",
    INTL_DATETIMEFORMAT_PROTOTYPE_FORMATRANGETOPARTS_CALLED_ON_A_NON_INTL_DATETIMEFORMAT_OBJECT => "Intl.DateTimeFormat.prototype.formatRangeToParts called on a non-Intl.DateTimeFormat object",
    INTL_DATETIMEFORMAT_PROTOTYPE_FORMATTOPARTS_CALLED_ON_A_NON_INTL_DATETIMEFORMAT_OBJECT => "Intl.DateTimeFormat.prototype.formatToParts called on a non-Intl.DateTimeFormat object",
    INTL_DATETIMEFORMAT_PROTOTYPE_RESOLVEDOPTIONS_CALLED_ON_A_NON_INTL_DATETIMEFORMAT_OBJECT => "Intl.DateTimeFormat.prototype.resolvedOptions called on a non-Intl.DateTimeFormat object",
    INTL_DISPLAYNAMES_METHOD_REQUIRES_A_DISPLAYNAMES_RECEIVER => "Intl.DisplayNames method requires a DisplayNames receiver",
    INTL_DISPLAYNAMES_OPTIONS_MUST_BE_AN_OBJECT => "Intl.DisplayNames options must be an object",
    INTL_DISPLAYNAMES_REQUIRES_A_TYPE_OPTION => "Intl.DisplayNames requires a type option",
    INTL_DISPLAYNAMES_REQUIRES_NEW => "Intl.DisplayNames requires new",
    INTL_DURATIONFORMAT_DURATION_FIELD_MUST_BE_AN_INTEGER => "Intl.DurationFormat duration field must be an integer",
    INTL_DURATIONFORMAT_DURATION_MUST_BE_AN_OBJECT_WITH_AT_LEAST_ONE_DURATION_FIELD => "Intl.DurationFormat duration must be an object with at least one duration field",
    INTL_DURATIONFORMAT_METHOD_REQUIRES_A_DURATIONFORMAT_RECEIVER => "Intl.DurationFormat method requires a DurationFormat receiver",
    INTL_DURATIONFORMAT_OPTIONS_MUST_BE_AN_OBJECT => "Intl.DurationFormat options must be an object",
    INTL_DURATIONFORMAT_REQUIRES_NEW => "Intl.DurationFormat requires new",
    INTL_LISTFORMAT_INPUT_IS_NOT_ITERABLE => "Intl.ListFormat input is not iterable",
    INTL_LISTFORMAT_ITERABLE_VALUE_MUST_BE_A_STRING => "Intl.ListFormat iterable value must be a string",
    INTL_LISTFORMAT_ITERATOR_METHOD_RESULT_MUST_BE_OBJECT => "Intl.ListFormat iterator method result must be object",
    INTL_LISTFORMAT_ITERATOR_NEXT_MUST_BE_CALLABLE => "Intl.ListFormat iterator next must be callable",
    INTL_LISTFORMAT_ITERATOR_NEXT_RESULT_MUST_BE_OBJECT => "Intl.ListFormat iterator next result must be object",
    INTL_LISTFORMAT_METHOD_REQUIRES_A_LISTFORMAT_RECEIVER => "Intl.ListFormat method requires a ListFormat receiver",
    INTL_LISTFORMAT_OPTIONS_MUST_BE_AN_OBJECT => "Intl.ListFormat options must be an object",
    INTL_LISTFORMAT_REQUIRES_NEW => "Intl.ListFormat requires new",
    INTL_LOCALE_CONSTRUCTOR_REQUIRES_NEW => "Intl.Locale constructor requires new",
    INTL_LOCALE_OPTIONS_MUST_NOT_BE_NULL => "Intl.Locale options must not be null",
    INTL_LOCALE_TAG_MUST_BE_A_STRING_OR_AN_OBJECT => "Intl.Locale tag must be a string or an object",
    INTL_LOCALE_PROTOTYPE_METHOD_CALLED_ON_INCOMPATIBLE_RECEIVER => "Intl.Locale.prototype method called on incompatible receiver",
    INTL_NUMBERFORMAT_METHOD_REQUIRES_A_NUMBERFORMAT_RECEIVER => "Intl.NumberFormat method requires a NumberFormat receiver",
    INTL_NUMBERFORMAT_RANGE_ENDPOINTS_MUST_BE_DEFINED => "Intl.NumberFormat range endpoints must be defined",
    INTL_NUMBERFORMAT_RANGE_ENDPOINTS_MUST_NOT_BE_NAN => "Intl.NumberFormat range endpoints must not be NaN",
    INTL_PLURALRULES_METHOD_REQUIRES_A_PLURALRULES_RECEIVER => "Intl.PluralRules method requires a PluralRules receiver",
    INTL_PLURALRULES_RANGE_ENDPOINTS_MUST_BE_DEFINED => "Intl.PluralRules range endpoints must be defined",
    INTL_PLURALRULES_RANGE_ENDPOINTS_MUST_NOT_BE_NAN => "Intl.PluralRules range endpoints must not be NaN",
    INTL_PLURALRULES_REQUIRES_NEW => "Intl.PluralRules requires new",
    INTL_RELATIVETIMEFORMAT_METHOD_REQUIRES_A_RELATIVETIMEFORMAT_RECEIVER => "Intl.RelativeTimeFormat method requires a RelativeTimeFormat receiver",
    INTL_RELATIVETIMEFORMAT_REQUIRES_NEW => "Intl.RelativeTimeFormat requires new",
    INTL_RELATIVETIMEFORMAT_VALUE_MUST_BE_FINITE => "Intl.RelativeTimeFormat value must be finite",
    INTL_SEGMENTER_METHOD_REQUIRES_A_SEGMENTER_RECEIVER => "Intl.Segmenter method requires a Segmenter receiver",
    INTL_SEGMENTER_OPTIONS_MUST_BE_AN_OBJECT => "Intl.Segmenter options must be an object",
    INTL_SEGMENTER_REQUIRES_NEW => "Intl.Segmenter requires new",
    INTL_SUPPORTEDVALUESOF_DATA_UNAVAILABLE => "Intl.supportedValuesOf data is unavailable in the selected Custom profile",
    INTL_GETCANONICALLOCALES_LOCALE_MUST_BE_A_STRING_OR_AN_OBJECT => "Intl.getCanonicalLocales locale must be a string or an object",
    INVALID_INTL_DISPLAYNAMES_CODE => "Invalid Intl.DisplayNames code",
    INVALID_INTL_DURATIONFORMAT_DURATION => "Invalid Intl.DurationFormat duration",
    INVALID_INTL_LOCALE_CALENDAR_OPTION => "Invalid Intl.Locale calendar option",
    INVALID_INTL_LOCALE_CASEFIRST_OPTION => "Invalid Intl.Locale caseFirst option",
    INVALID_INTL_LOCALE_COLLATION_OPTION => "Invalid Intl.Locale collation option",
    INVALID_INTL_LOCALE_FIRSTDAYOFWEEK_OPTION => "Invalid Intl.Locale firstDayOfWeek option",
    INVALID_INTL_LOCALE_HOURCYCLE_OPTION => "Invalid Intl.Locale hourCycle option",
    INVALID_INTL_LOCALE_LANGUAGE_OPTION => "Invalid Intl.Locale language option",
    INVALID_INTL_LOCALE_NUMBERINGSYSTEM_OPTION => "Invalid Intl.Locale numberingSystem option",
    INVALID_INTL_LOCALE_NUMERIC_OPTION => "Invalid Intl.Locale numeric option",
    INVALID_INTL_LOCALE_REGION_OPTION => "Invalid Intl.Locale region option",
    INVALID_INTL_LOCALE_SCRIPT_OPTION => "Invalid Intl.Locale script option",
    INVALID_INTL_LOCALE_VARIANTS_OPTION => "Invalid Intl.Locale variants option",
    INVALID_INTL_SUPPORTEDVALUESOF_KEY => "Invalid Intl.supportedValuesOf key",
    INVALID_JSON_PARSE_TEXT => "Invalid JSON.parse text",
    INVALID_JSON_RAWJSON_TEXT => "Invalid JSON.rawJSON text",
    INVALID_RELATIVETIMEFORMAT_UNIT => "Invalid RelativeTimeFormat unit",
    INVALID_TEMPORAL_ERA_FOR_THIS_CALENDAR => "Invalid Temporal era for this calendar",
    INVALID_TEMPORAL_TIME_ZONE_IDENTIFIER => "Invalid Temporal time zone identifier",
    INVALID_TEMPORAL_TIME_STRING_CALENDAR_ANNOTATION => "Invalid Temporal time-string calendar annotation",
    INVALID_TEMPORAL_DURATION_RELATIVETO_MONTHCODE => "Invalid Temporal.Duration relativeTo monthCode",
    INVALID_TEMPORAL_DURATION_ROUNDING_INCREMENT => "Invalid Temporal.Duration rounding increment",
    INVALID_TEMPORAL_DURATION_ROUNDING_MODE => "Invalid Temporal.Duration rounding mode",
    INVALID_TEMPORAL_DURATION_STRING => "Invalid Temporal.Duration string",
    INVALID_TEMPORAL_DURATION_UNIT_OPTION => "Invalid Temporal.Duration unit option",
    INVALID_TEMPORAL_DURATION_FIELDS_MUST_NOT_EXCEED_THE_SUPPORTED_RANGE => "Invalid Temporal.Duration: fields must not exceed the supported range",
    INVALID_TEMPORAL_INSTANT_ROUNDING_INCREMENT => "Invalid Temporal.Instant rounding increment",
    INVALID_TEMPORAL_INSTANT_STRING => "Invalid Temporal.Instant string",
    INVALID_TEMPORAL_INSTANT_UNIT_OPTION => "Invalid Temporal.Instant unit option",
    INVALID_TEMPORAL_PLAINDATE_CALENDAR_ANNOTATION => "Invalid Temporal.PlainDate calendar annotation",
    INVALID_TEMPORAL_PLAINDATE_CALENDAR => "Invalid Temporal.PlainDate calendar",
    INVALID_TEMPORAL_PLAINDATE_CALENDARNAME_OPTION => "Invalid Temporal.PlainDate calendarName option",
    INVALID_TEMPORAL_PLAINDATE_MONTHCODE => "Invalid Temporal.PlainDate monthCode",
    INVALID_TEMPORAL_PLAINDATE_OVERFLOW_OPTION => "Invalid Temporal.PlainDate overflow option",
    INVALID_TEMPORAL_PLAINDATE_STRING => "Invalid Temporal.PlainDate string",
    INVALID_TEMPORAL_PLAINDATE_UNIT_OPTION => "Invalid Temporal.PlainDate unit option",
    INVALID_TEMPORAL_PLAINDATETIME_CALENDAR_ANNOTATION => "Invalid Temporal.PlainDateTime calendar annotation",
    INVALID_TEMPORAL_PLAINDATETIME_CALENDARNAME_OPTION => "Invalid Temporal.PlainDateTime calendarName option",
    INVALID_TEMPORAL_PLAINDATETIME_OVERFLOW_OPTION => "Invalid Temporal.PlainDateTime overflow option",
    INVALID_TEMPORAL_PLAINDATETIME_ROUNDING_INCREMENT => "Invalid Temporal.PlainDateTime rounding increment",
    INVALID_TEMPORAL_PLAINDATETIME_STRING => "Invalid Temporal.PlainDateTime string",
    INVALID_TEMPORAL_PLAINDATETIME_UNIT_OPTION => "Invalid Temporal.PlainDateTime unit option",
    INVALID_TEMPORAL_PLAINMONTHDAY_CALENDARNAME_OPTION => "Invalid Temporal.PlainMonthDay calendarName option",
    INVALID_TEMPORAL_PLAINMONTHDAY_MONTHCODE => "Invalid Temporal.PlainMonthDay monthCode",
    INVALID_TEMPORAL_PLAINMONTHDAY_OVERFLOW_OPTION => "Invalid Temporal.PlainMonthDay overflow option",
    INVALID_TEMPORAL_PLAINTIME_FRACTIONALSECONDDIGITS_OPTION => "Invalid Temporal.PlainTime fractionalSecondDigits option",
    INVALID_TEMPORAL_PLAINTIME_OVERFLOW_OPTION => "Invalid Temporal.PlainTime overflow option",
    INVALID_TEMPORAL_PLAINTIME_ROUNDING_INCREMENT => "Invalid Temporal.PlainTime rounding increment",
    INVALID_TEMPORAL_PLAINTIME_STRING => "Invalid Temporal.PlainTime string",
    INVALID_TEMPORAL_PLAINTIME_UNIT_OPTION => "Invalid Temporal.PlainTime unit option",
    INVALID_TEMPORAL_PLAINYEARMONTH_CALENDARNAME_OPTION => "Invalid Temporal.PlainYearMonth calendarName option",
    INVALID_TEMPORAL_PLAINYEARMONTH_LARGESTUNIT => "Invalid Temporal.PlainYearMonth largestUnit",
    INVALID_TEMPORAL_PLAINYEARMONTH_MONTHCODE => "Invalid Temporal.PlainYearMonth monthCode",
    INVALID_TEMPORAL_PLAINYEARMONTH_OVERFLOW_OPTION => "Invalid Temporal.PlainYearMonth overflow option",
    INVALID_TEMPORAL_PLAINYEARMONTH_SMALLESTUNIT => "Invalid Temporal.PlainYearMonth smallestUnit",
    INVALID_TEMPORAL_ZONEDDATETIME_CALENDAR => "Invalid Temporal.ZonedDateTime calendar",
    INVALID_TEMPORAL_ZONEDDATETIME_CALENDARNAME_OPTION => "Invalid Temporal.ZonedDateTime calendarName option",
    INVALID_TEMPORAL_ZONEDDATETIME_DISAMBIGUATION_OPTION => "Invalid Temporal.ZonedDateTime disambiguation option",
    INVALID_TEMPORAL_ZONEDDATETIME_MONTHCODE => "Invalid Temporal.ZonedDateTime monthCode",
    INVALID_TEMPORAL_ZONEDDATETIME_OFFSET_OPTION => "Invalid Temporal.ZonedDateTime offset option",
    INVALID_TEMPORAL_ZONEDDATETIME_OVERFLOW_OPTION => "Invalid Temporal.ZonedDateTime overflow option",
    INVALID_TEMPORAL_ZONEDDATETIME_ROUNDING_INCREMENT => "Invalid Temporal.ZonedDateTime rounding increment",
    INVALID_TEMPORAL_ZONEDDATETIME_STRING => "Invalid Temporal.ZonedDateTime string",
    INVALID_TEMPORAL_ZONEDDATETIME_TIME_ZONE => "Invalid Temporal.ZonedDateTime time zone",
    INVALID_TEMPORAL_ZONEDDATETIME_TIMEZONENAME_OPTION => "Invalid Temporal.ZonedDateTime timeZoneName option",
    INVALID_TEMPORAL_ZONEDDATETIME_TRANSITION_DIRECTION => "Invalid Temporal.ZonedDateTime transition direction",
    INVALID_TEMPORAL_ZONEDDATETIME_UNIT_OPTION => "Invalid Temporal.ZonedDateTime unit option",
    INVALID_ARRAY_LENGTH => "Invalid array length",
    INVALID_BASE64_STRING => "Invalid base64 string",
    INVALID_CALENDAR_OPTION => "Invalid calendar option",
    INVALID_CASEFIRST_OPTION => "Invalid caseFirst option",
    INVALID_COLLATION_OPTION => "Invalid collation option",
    INVALID_COMPACTDISPLAY_OPTION => "Invalid compactDisplay option",
    INVALID_CURRENCY_OPTION => "Invalid currency option",
    INVALID_CURRENCYDISPLAY_OPTION => "Invalid currencyDisplay option",
    INVALID_CURRENCYSIGN_OPTION => "Invalid currencySign option",
    INVALID_DATESTYLE_OPTION => "Invalid dateStyle option",
    INVALID_DAY_OPTION => "Invalid day option",
    INVALID_DAYPERIOD_OPTION => "Invalid dayPeriod option",
    INVALID_DAYS_OPTION => "Invalid days option",
    INVALID_DAYSDISPLAY_OPTION => "Invalid daysDisplay option",
    INVALID_DURATION_UNIT_STYLE_SEQUENCE => "Invalid duration unit style sequence",
    INVALID_ERA_OPTION => "Invalid era option",
    INVALID_FALLBACK_OPTION => "Invalid fallback option",
    INVALID_FORMATMATCHER_OPTION => "Invalid formatMatcher option",
    INVALID_FRACTIONAL_DURATION_DISPLAY => "Invalid fractional duration display",
    INVALID_FRACTIONALDIGITS_OPTION => "Invalid fractionalDigits option",
    INVALID_GRANULARITY_OPTION => "Invalid granularity option",
    INVALID_HEXADECIMAL_DIGIT => "Invalid hexadecimal digit",
    INVALID_HOUR_OPTION => "Invalid hour option",
    INVALID_HOURCYCLE_OPTION => "Invalid hourCycle option",
    INVALID_HOURS_OPTION => "Invalid hours option",
    INVALID_HOURSDISPLAY_OPTION => "Invalid hoursDisplay option",
    INVALID_LANGUAGE_TAG => "Invalid language tag",
    INVALID_LANGUAGEDISPLAY_OPTION => "Invalid languageDisplay option",
    INVALID_LOCALEMATCHER_OPTION => "Invalid localeMatcher option",
    INVALID_MAXIMUMFRACTIONDIGITS_OPTION => "Invalid maximumFractionDigits option",
    INVALID_MAXIMUMSIGNIFICANTDIGITS_OPTION => "Invalid maximumSignificantDigits option",
    INVALID_MICROSECONDS_OPTION => "Invalid microseconds option",
    INVALID_MICROSECONDSDISPLAY_OPTION => "Invalid microsecondsDisplay option",
    INVALID_MILLISECONDS_OPTION => "Invalid milliseconds option",
    INVALID_MILLISECONDSDISPLAY_OPTION => "Invalid millisecondsDisplay option",
    INVALID_MINIMUMFRACTIONDIGITS_OPTION => "Invalid minimumFractionDigits option",
    INVALID_MINIMUMINTEGERDIGITS_OPTION => "Invalid minimumIntegerDigits option",
    INVALID_MINIMUMSIGNIFICANTDIGITS_OPTION => "Invalid minimumSignificantDigits option",
    INVALID_MINUTE_OPTION => "Invalid minute option",
    INVALID_MINUTES_OPTION => "Invalid minutes option",
    INVALID_MINUTESDISPLAY_OPTION => "Invalid minutesDisplay option",
    INVALID_MONTH_OPTION => "Invalid month option",
    INVALID_MONTHS_OPTION => "Invalid months option",
    INVALID_MONTHSDISPLAY_OPTION => "Invalid monthsDisplay option",
    INVALID_NANOSECONDS_OPTION => "Invalid nanoseconds option",
    INVALID_NANOSECONDSDISPLAY_OPTION => "Invalid nanosecondsDisplay option",
    INVALID_NOTATION_OPTION => "Invalid notation option",
    INVALID_NUMBERINGSYSTEM_OPTION => "Invalid numberingSystem option",
    INVALID_NUMERIC_OPTION => "Invalid numeric option",
    INVALID_REGULAR_EXPRESSION_FLAGS => "Invalid regular expression flags",
    INVALID_REGULAR_EXPRESSION_PATTERN => "Invalid regular expression pattern",
    INVALID_ROUNDINGINCREMENT_OPTION => "Invalid roundingIncrement option",
    INVALID_ROUNDINGMODE_OPTION => "Invalid roundingMode option",
    INVALID_ROUNDINGPRIORITY_OPTION => "Invalid roundingPriority option",
    INVALID_SECOND_OPTION => "Invalid second option",
    INVALID_SECONDS_OPTION => "Invalid seconds option",
    INVALID_SECONDSDISPLAY_OPTION => "Invalid secondsDisplay option",
    INVALID_SENSITIVITY_OPTION => "Invalid sensitivity option",
    INVALID_SIGNDISPLAY_OPTION => "Invalid signDisplay option",
    INVALID_STYLE_OPTION => "Invalid style option",
    INVALID_TIMESTYLE_OPTION => "Invalid timeStyle option",
    INVALID_TIMEZONENAME_OPTION => "Invalid timeZoneName option",
    INVALID_TRAILINGZERODISPLAY_OPTION => "Invalid trailingZeroDisplay option",
    INVALID_TYPE_OPTION => "Invalid type option",
    INVALID_UNIT_OPTION => "Invalid unit option",
    INVALID_UNITDISPLAY_OPTION => "Invalid unitDisplay option",
    INVALID_USAGE_OPTION => "Invalid usage option",
    INVALID_USEGROUPING_OPTION => "Invalid useGrouping option",
    INVALID_WEEKDAY_OPTION => "Invalid weekday option",
    INVALID_WEEKS_OPTION => "Invalid weeks option",
    INVALID_WEEKSDISPLAY_OPTION => "Invalid weeksDisplay option",
    INVALID_YEAR_OPTION => "Invalid year option",
    INVALID_YEARS_OPTION => "Invalid years option",
    INVALID_YEARSDISPLAY_OPTION => "Invalid yearsDisplay option",
    ITERATOR_CONCAT_HELPER_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator concat helper called on incompatible receiver",
    ITERATOR_CONCAT_HELPER_IS_ALREADY_RUNNING => "Iterator concat helper is already running",
    ITERATOR_CONSTRUCTOR_CANNOT_BE_CALLED => "Iterator constructor cannot be called",
    ITERATOR_BUFFER_HELPER_IS_ALREADY_RUNNING => "Iterator buffered helper is already running",
    ITERATOR_BUFFER_ARGUMENT_INVALID => "Iterator buffer size must be an integral Number and undersized mode must be valid",
    ITERATOR_BUFFER_SIZE_OUT_OF_RANGE => "Iterator buffer size must be in 1..=2^32-1",
    ITERATOR_DROP_HELPER_IS_ALREADY_RUNNING => "Iterator drop helper is already running",
    ITERATOR_DROP_HELPER_NEXT_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator drop helper next called on incompatible receiver",
    ITERATOR_DROP_HELPER_NEXT_RESULT_MUST_BE_OBJECT => "Iterator drop helper next result must be object",
    ITERATOR_DROP_HELPER_RETURN_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator drop helper return called on incompatible receiver",
    ITERATOR_FILTER_HELPER_IS_ALREADY_RUNNING => "Iterator filter helper is already running",
    ITERATOR_FILTER_HELPER_NEXT_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator filter helper next called on incompatible receiver",
    ITERATOR_FILTER_HELPER_NEXT_RESULT_MUST_BE_OBJECT => "Iterator filter helper next result must be object",
    ITERATOR_FILTER_HELPER_RETURN_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator filter helper return called on incompatible receiver",
    ITERATOR_FLATMAP_HELPER_IS_ALREADY_RUNNING => "Iterator flatMap helper is already running",
    ITERATOR_FLATMAP_HELPER_NEXT_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator flatMap helper next called on incompatible receiver",
    ITERATOR_FLATMAP_HELPER_NEXT_RESULT_MUST_BE_OBJECT => "Iterator flatMap helper next result must be object",
    ITERATOR_FLATMAP_HELPER_RETURN_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator flatMap helper return called on incompatible receiver",
    ITERATOR_HELPER_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator helper called on incompatible receiver",
    ITERATOR_INCLUDES_SKIP_MUST_BE_INTEGRAL_NUMBER => "Iterator.prototype.includes skippedElements must be an integral Number or infinity",
    ITERATOR_INCLUDES_SKIP_OUT_OF_RANGE => "Iterator.prototype.includes skippedElements is out of range",
    ITERATOR_MAP_HELPER_IS_ALREADY_RUNNING => "Iterator map helper is already running",
    ITERATOR_MAP_HELPER_NEXT_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator map helper next called on incompatible receiver",
    ITERATOR_MAP_HELPER_NEXT_RESULT_MUST_BE_OBJECT => "Iterator map helper next result must be object",
    ITERATOR_MAP_HELPER_RETURN_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator map helper return called on incompatible receiver",
    ITERATOR_TAKE_HELPER_IS_ALREADY_RUNNING => "Iterator take helper is already running",
    ITERATOR_TAKE_HELPER_NEXT_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator take helper next called on incompatible receiver",
    ITERATOR_TAKE_HELPER_NEXT_RESULT_MUST_BE_OBJECT => "Iterator take helper next result must be object",
    ITERATOR_TAKE_HELPER_RETURN_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator take helper return called on incompatible receiver",
    ITERATOR_ZIP_HELPER_IS_ALREADY_RUNNING => "Iterator zip helper is already running",
    ITERATOR_ZIP_HELPER_NEXT_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator zip helper next called on incompatible receiver",
    ITERATOR_ZIP_HELPER_NEXT_RESULT_MUST_BE_OBJECT => "Iterator zip helper next result must be object",
    ITERATOR_ZIP_HELPER_RETURN_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator zip helper return called on incompatible receiver",
    ITERATOR_CONCAT_ARGUMENTS_MUST_BE_OBJECTS => "Iterator.concat arguments must be objects",
    ITERATOR_CONCAT_ITERATOR_METHOD_MUST_BE_CALLABLE => "Iterator.concat iterator method must be callable",
    ITERATOR_CONCAT_ITERATOR_METHOD_MUST_RETURN_OBJECT => "Iterator.concat iterator method must return object",
    ITERATOR_CONCAT_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.concat next method must be callable",
    ITERATOR_CONCAT_NEXT_RESULT_MUST_BE_OBJECT => "Iterator.concat next result must be object",
    ITERATOR_FROM_CALLED_ON_NULL_OR_UNDEFINED => "Iterator.from called on null or undefined",
    ITERATOR_FROM_ITERATOR_METHOD_MUST_BE_CALLABLE => "Iterator.from iterator method must be callable",
    ITERATOR_FROM_ITERATOR_METHOD_MUST_RETURN_OBJECT => "Iterator.from iterator method must return object",
    ITERATOR_FROM_WRAPPER_NEXT_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator.from wrapper next called on incompatible receiver",
    ITERATOR_FROM_WRAPPER_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.from wrapper next method must be callable",
    ITERATOR_FROM_WRAPPER_RETURN_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator.from wrapper return called on incompatible receiver",
    ITERATOR_FROM_WRAPPER_RETURN_METHOD_MUST_BE_CALLABLE => "Iterator.from wrapper return method must be callable",
    ITERATOR_PROTOTYPE_CONSTRUCTOR_SETTER_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator.prototype.constructor setter called on incompatible receiver",
    ITERATOR_PROTOTYPE_DROP_CALLED_ON_NULL_OR_UNDEFINED => "Iterator.prototype.drop called on null or undefined",
    ITERATOR_PROTOTYPE_DROP_LIMIT_MUST_BE_A_NON_NEGATIVE_NUMBER => "Iterator.prototype.drop limit must be a non-negative number",
    ITERATOR_PROTOTYPE_DROP_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.prototype.drop next method must be callable",
    ITERATOR_PROTOTYPE_EVERY_CALLBACK_MUST_BE_CALLABLE => "Iterator.prototype.every callback must be callable",
    ITERATOR_PROTOTYPE_EVERY_CALLED_ON_NULL_OR_UNDEFINED => "Iterator.prototype.every called on null or undefined",
    ITERATOR_PROTOTYPE_EVERY_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.prototype.every next method must be callable",
    ITERATOR_PROTOTYPE_EVERY_NEXT_RESULT_MUST_BE_OBJECT => "Iterator.prototype.every next result must be object",
    ITERATOR_PROTOTYPE_FILTER_CALLED_ON_NULL_OR_UNDEFINED => "Iterator.prototype.filter called on null or undefined",
    ITERATOR_PROTOTYPE_FILTER_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.prototype.filter next method must be callable",
    ITERATOR_PROTOTYPE_FILTER_PREDICATE_MUST_BE_CALLABLE => "Iterator.prototype.filter predicate must be callable",
    ITERATOR_PROTOTYPE_FIND_CALLBACK_MUST_BE_CALLABLE => "Iterator.prototype.find callback must be callable",
    ITERATOR_PROTOTYPE_FIND_CALLED_ON_NULL_OR_UNDEFINED => "Iterator.prototype.find called on null or undefined",
    ITERATOR_PROTOTYPE_FIND_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.prototype.find next method must be callable",
    ITERATOR_PROTOTYPE_FIND_NEXT_RESULT_MUST_BE_OBJECT => "Iterator.prototype.find next result must be object",
    ITERATOR_PROTOTYPE_FLATMAP_CALLED_ON_NULL_OR_UNDEFINED => "Iterator.prototype.flatMap called on null or undefined",
    ITERATOR_PROTOTYPE_FLATMAP_INNER_ITERATOR_METHOD_MUST_BE_CALLABLE => "Iterator.prototype.flatMap inner iterator method must be callable",
    ITERATOR_PROTOTYPE_FLATMAP_INNER_ITERATOR_METHOD_MUST_RETURN_OBJECT => "Iterator.prototype.flatMap inner iterator method must return object",
    ITERATOR_PROTOTYPE_FLATMAP_INNER_ITERATOR_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.prototype.flatMap inner iterator next method must be callable",
    ITERATOR_PROTOTYPE_FLATMAP_MAPPER_MUST_BE_CALLABLE => "Iterator.prototype.flatMap mapper must be callable",
    ITERATOR_PROTOTYPE_FLATMAP_MAPPER_RESULT_MUST_BE_OBJECT => "Iterator.prototype.flatMap mapper result must be object",
    ITERATOR_PROTOTYPE_FLATMAP_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.prototype.flatMap next method must be callable",
    ITERATOR_PROTOTYPE_FOREACH_CALLBACK_MUST_BE_CALLABLE => "Iterator.prototype.forEach callback must be callable",
    ITERATOR_PROTOTYPE_FOREACH_CALLED_ON_NULL_OR_UNDEFINED => "Iterator.prototype.forEach called on null or undefined",
    ITERATOR_PROTOTYPE_FOREACH_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.prototype.forEach next method must be callable",
    ITERATOR_PROTOTYPE_FOREACH_NEXT_RESULT_MUST_BE_OBJECT => "Iterator.prototype.forEach next result must be object",
    ITERATOR_PROTOTYPE_MAP_CALLED_ON_NULL_OR_UNDEFINED => "Iterator.prototype.map called on null or undefined",
    ITERATOR_PROTOTYPE_MAP_MAPPER_MUST_BE_CALLABLE => "Iterator.prototype.map mapper must be callable",
    ITERATOR_PROTOTYPE_MAP_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.prototype.map next method must be callable",
    ITERATOR_PROTOTYPE_REDUCE_CALLED_ON_NULL_OR_UNDEFINED => "Iterator.prototype.reduce called on null or undefined",
    ITERATOR_PROTOTYPE_REDUCE_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.prototype.reduce next method must be callable",
    ITERATOR_PROTOTYPE_REDUCE_NEXT_RESULT_MUST_BE_OBJECT => "Iterator.prototype.reduce next result must be object",
    ITERATOR_PROTOTYPE_REDUCE_OF_EMPTY_ITERATOR_WITH_NO_INITIAL_VALUE => "Iterator.prototype.reduce of empty iterator with no initial value",
    ITERATOR_PROTOTYPE_REDUCE_REDUCER_MUST_BE_CALLABLE => "Iterator.prototype.reduce reducer must be callable",
    ITERATOR_PROTOTYPE_SOME_CALLBACK_MUST_BE_CALLABLE => "Iterator.prototype.some callback must be callable",
    ITERATOR_PROTOTYPE_SOME_CALLED_ON_NULL_OR_UNDEFINED => "Iterator.prototype.some called on null or undefined",
    ITERATOR_PROTOTYPE_SOME_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.prototype.some next method must be callable",
    ITERATOR_PROTOTYPE_SOME_NEXT_RESULT_MUST_BE_OBJECT => "Iterator.prototype.some next result must be object",
    ITERATOR_PROTOTYPE_TAKE_CALLED_ON_NULL_OR_UNDEFINED => "Iterator.prototype.take called on null or undefined",
    ITERATOR_PROTOTYPE_TAKE_LIMIT_MUST_BE_A_NON_NEGATIVE_NUMBER => "Iterator.prototype.take limit must be a non-negative number",
    ITERATOR_PROTOTYPE_TAKE_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.prototype.take next method must be callable",
    ITERATOR_PROTOTYPE_TOARRAY_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator.prototype.toArray called on incompatible receiver",
    ITERATOR_PROTOTYPE_TOARRAY_CALLED_ON_NULL_OR_UNDEFINED => "Iterator.prototype.toArray called on null or undefined",
    ITERATOR_PROTOTYPE_TOARRAY_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.prototype.toArray next method must be callable",
    ITERATOR_PROTOTYPE_TOARRAY_NEXT_RESULT_MUST_BE_OBJECT => "Iterator.prototype.toArray next result must be object",
    ITERATOR_PROTOTYPE_SYMBOL_DISPOSE_RETURN_METHOD_MUST_BE_CALLABLE => "Iterator.prototype[Symbol.dispose] return method must be callable",
    ITERATOR_PROTOTYPE_SYMBOL_TOSTRINGTAG_SETTER_CALLED_ON_INCOMPATIBLE_RECEIVER => "Iterator.prototype[Symbol.toStringTag] setter called on incompatible receiver",
    ITERATOR_ZIP_CALLED_WITH_A_NON_OBJECT_ITERABLES_VALUE => "Iterator.zip called with a non-object iterables value",
    ITERATOR_ZIP_ITERATOR_METHOD_MUST_BE_CALLABLE => "Iterator.zip iterator method must be callable",
    ITERATOR_ZIP_ITERATOR_METHOD_MUST_RETURN_OBJECT => "Iterator.zip iterator method must return object",
    ITERATOR_ZIP_MODE_MUST_BE_A_STRING_OR_UNDEFINED => "Iterator.zip mode must be a string or undefined",
    ITERATOR_ZIP_MODE_MUST_BE_SHORTEST_LONGEST_OR_STRICT => "Iterator.zip mode must be shortest, longest, or strict",
    ITERATOR_ZIP_NEXT_METHOD_MUST_BE_CALLABLE => "Iterator.zip next method must be callable",
    ITERATOR_ZIP_NEXT_RESULT_MUST_BE_OBJECT => "Iterator.zip next result must be object",
    ITERATOR_ZIP_OPTIONS_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Iterator.zip options must be an object or undefined",
    ITERATOR_ZIP_PADDING_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Iterator.zip padding must be an object or undefined",
    ITERATOR_ZIP_STRICT_MODE_HAS_ITERATORS_OF_DIFFERENT_LENGTHS => "Iterator.zip strict mode has iterators of different lengths",
    ITERATOR_ZIPKEYED_CALLED_WITH_A_NON_OBJECT_ITERABLES_VALUE => "Iterator.zipKeyed called with a non-object iterables value",
    ITERATOR_ZIPKEYED_ITERATOR_METHOD_MUST_BE_CALLABLE => "Iterator.zipKeyed iterator method must be callable",
    ITERATOR_ZIPKEYED_ITERATOR_METHOD_MUST_RETURN_OBJECT => "Iterator.zipKeyed iterator method must return object",
    ITERATOR_ZIPKEYED_MODE_MUST_BE_A_STRING_OR_UNDEFINED => "Iterator.zipKeyed mode must be a string or undefined",
    ITERATOR_ZIPKEYED_MODE_MUST_BE_SHORTEST_LONGEST_OR_STRICT => "Iterator.zipKeyed mode must be shortest, longest, or strict",
    ITERATOR_ZIPKEYED_OPTIONS_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Iterator.zipKeyed options must be an object or undefined",
    ITERATOR_ZIPKEYED_PADDING_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Iterator.zipKeyed padding must be an object or undefined",
    ITERATOR_ZIPKEYED_PROPERTY_VALUE_MUST_BE_AN_OBJECT => "Iterator.zipKeyed property value must be an object",
    ITERATORCLOSE_RETURN_METHOD_MUST_BE_CALLABLE => "IteratorClose return method must be callable",
    ITERATORCLOSE_RETURN_RESULT_MUST_BE_OBJECT => "IteratorClose return result must be object",
    MAP_ITERATOR_PROTOTYPE_NEXT_RECEIVER_DOES_NOT_HAVE_MAP => "Map Iterator.prototype.next receiver does not have [[Map]]",
    MAP_ITERATOR_PROTOTYPE_NEXT_RECEIVER_IS_NOT_AN_OBJECT => "Map Iterator.prototype.next receiver is not an object",
    MAP_CONSTRUCTOR_ITERATOR_METHOD_IS_NOT_CALLABLE => "Map constructor iterator method is not callable",
    MAP_CONSTRUCTOR_ITERATOR_METHOD_MUST_RETURN_AN_OBJECT => "Map constructor iterator method must return an object",
    MAP_CONSTRUCTOR_ITERATOR_NEXT_METHOD_IS_NOT_CALLABLE => "Map constructor iterator next method is not callable",
    MAP_CONSTRUCTOR_ITERATOR_NEXT_RESULT_MUST_BE_AN_OBJECT => "Map constructor iterator next result must be an object",
    MAP_CONSTRUCTOR_ITERATOR_VALUE_MUST_BE_AN_OBJECT => "Map constructor iterator value must be an object",
    MAP_CONSTRUCTOR_REQUIRES_NEW => "Map constructor requires new",
    MAP_CONSTRUCTOR_SET_METHOD_IS_NOT_CALLABLE => "Map constructor set method is not callable",
    MAP_METHOD_RECEIVER_DOES_NOT_HAVE_MAPDATA => "Map method receiver does not have [[MapData]]",
    MAP_METHOD_RECEIVER_IS_NOT_AN_OBJECT => "Map method receiver is not an object",
    MAP_GROUPBY_CALLBACK_MUST_BE_CALLABLE => "Map.groupBy callback must be callable",
    MAP_GROUPBY_ITEMS_CANNOT_BE_NULL_OR_UNDEFINED => "Map.groupBy items cannot be null or undefined",
    MAP_GROUPBY_ITERATOR_METHOD_MUST_BE_CALLABLE => "Map.groupBy iterator method must be callable",
    MAP_GROUPBY_ITERATOR_METHOD_MUST_RETURN_AN_OBJECT => "Map.groupBy iterator method must return an object",
    MAP_GROUPBY_ITERATOR_NEXT_METHOD_MUST_BE_CALLABLE => "Map.groupBy iterator next method must be callable",
    MAP_GROUPBY_ITERATOR_NEXT_RESULT_MUST_BE_AN_OBJECT => "Map.groupBy iterator next result must be an object",
    MAP_GROUPBY_ITERATOR_PRODUCED_TOO_MANY_VALUES => "Map.groupBy iterator produced too many values",
    MAP_PROTOTYPE_FOREACH_CALLBACK_MUST_BE_CALLABLE => "Map.prototype.forEach callback must be callable",
    MAP_PROTOTYPE_GETORINSERTCOMPUTED_CALLBACK_MUST_BE_CALLABLE => "Map.prototype.getOrInsertComputed callback must be callable",
    MATH_SUMPRECISE_INPUT_IS_NOT_ITERABLE => "Math.sumPrecise input is not iterable",
    MATH_SUMPRECISE_ITERABLE_CONTAINS_TOO_MANY_VALUES => "Math.sumPrecise iterable contains too many values",
    MATH_SUMPRECISE_ITERATOR_METHOD_MUST_RETURN_AN_OBJECT => "Math.sumPrecise iterator method must return an object",
    MATH_SUMPRECISE_ITERATOR_NEXT_METHOD_IS_NOT_CALLABLE => "Math.sumPrecise iterator next method is not callable",
    MATH_SUMPRECISE_ITERATOR_NEXT_RESULT_MUST_BE_AN_OBJECT => "Math.sumPrecise iterator next result must be an object",
    MATH_SUMPRECISE_NON_NUMBER_ELEMENT => "Math.sumPrecise non-number element",
    MAXIMUM_DIGITS_IS_LESS_THAN_MINIMUM_DIGITS => "Maximum digits is less than minimum digits",
    NUMBER_PROTOTYPE_METHOD_REQUIRES_A_NUMBER_RECEIVER => "Number.prototype method requires a Number receiver",
    NUMBER_PROTOTYPE_TOEXPONENTIAL_FRACTION_DIGITS_OUT_OF_RANGE => "Number.prototype.toExponential fraction digits out of range",
    NUMBER_PROTOTYPE_TOFIXED_FRACTION_DIGITS_OUT_OF_RANGE => "Number.prototype.toFixed fraction digits out of range",
    NUMBER_PROTOTYPE_TOPRECISION_PRECISION_OUT_OF_RANGE => "Number.prototype.toPrecision precision out of range",
    NUMBER_PROTOTYPE_TOSTRING_RADIX_OUT_OF_RANGE => "Number.prototype.toString radix out of range",
    OBJECT_ASSIGN_CALLED_ON_NULL_OR_UNDEFINED => "Object.assign called on null or undefined",
    OBJECT_CREATE_PROTOTYPE_MUST_BE_OBJECT_OR_NULL => "Object.create prototype must be object or null",
    OBJECT_DEFINEPROPERTIES_DESCRIPTOR_MUST_BE_OBJECT => "Object.defineProperties descriptor must be object",
    OBJECT_DEFINEPROPERTIES_PROPERTIES_MUST_NOT_BE_NULL_OR_UNDEFINED => "Object.defineProperties properties must not be null or undefined",
    OBJECT_DEFINEPROPERTIES_TARGET_MUST_BE_OBJECT => "Object.defineProperties target must be object",
    OBJECT_DEFINEPROPERTY_ATTRIBUTES_MUST_BE_OBJECT => "Object.defineProperty attributes must be object",
    OBJECT_ENTRIES_CALLED_ON_NULL_OR_UNDEFINED => "Object.entries called on null or undefined",
    OBJECT_FREEZE_COULD_NOT_MAKE_AN_OWN_PROPERTY_NON_CONFIGURABLE_AND_NON_WRITABLE => "Object.freeze could not make an own property non-configurable and non-writable",
    OBJECT_FREEZE_COULD_NOT_PREVENT_EXTENSIONS => "Object.freeze could not prevent extensions",
    OBJECT_FROMENTRIES_ITERATOR_METHOD_IS_NOT_CALLABLE => "Object.fromEntries iterator method is not callable",
    OBJECT_FROMENTRIES_ITERATOR_METHOD_MUST_RETURN_AN_OBJECT => "Object.fromEntries iterator method must return an object",
    OBJECT_FROMENTRIES_ITERATOR_NEXT_METHOD_IS_NOT_CALLABLE => "Object.fromEntries iterator next method is not callable",
    OBJECT_FROMENTRIES_ITERATOR_NEXT_RESULT_MUST_BE_AN_OBJECT => "Object.fromEntries iterator next result must be an object",
    OBJECT_FROMENTRIES_ITERATOR_VALUE_MUST_BE_AN_OBJECT => "Object.fromEntries iterator value must be an object",
    OBJECT_GETOWNPROPERTYDESCRIPTOR_CALLED_ON_NULL_OR_UNDEFINED => "Object.getOwnPropertyDescriptor called on null or undefined",
    OBJECT_GETOWNPROPERTYDESCRIPTORS_CALLED_ON_NULL_OR_UNDEFINED => "Object.getOwnPropertyDescriptors called on null or undefined",
    OBJECT_GETOWNPROPERTYNAMES_CALLED_ON_NULL_OR_UNDEFINED => "Object.getOwnPropertyNames called on null or undefined",
    OBJECT_GETOWNPROPERTYSYMBOLS_CALLED_ON_NULL_OR_UNDEFINED => "Object.getOwnPropertySymbols called on null or undefined",
    OBJECT_GROUPBY_CALLBACK_MUST_BE_CALLABLE => "Object.groupBy callback must be callable",
    OBJECT_GROUPBY_ITEMS_CANNOT_BE_NULL_OR_UNDEFINED => "Object.groupBy items cannot be null or undefined",
    OBJECT_GROUPBY_ITERATOR_METHOD_MUST_BE_CALLABLE => "Object.groupBy iterator method must be callable",
    OBJECT_GROUPBY_ITERATOR_METHOD_MUST_RETURN_AN_OBJECT => "Object.groupBy iterator method must return an object",
    OBJECT_GROUPBY_ITERATOR_NEXT_METHOD_MUST_BE_CALLABLE => "Object.groupBy iterator next method must be callable",
    OBJECT_GROUPBY_ITERATOR_NEXT_RESULT_MUST_BE_AN_OBJECT => "Object.groupBy iterator next result must be an object",
    OBJECT_GROUPBY_ITERATOR_PRODUCED_TOO_MANY_VALUES => "Object.groupBy iterator produced too many values",
    OBJECT_HASOWN_CALLED_ON_NULL_OR_UNDEFINED => "Object.hasOwn called on null or undefined",
    OBJECT_KEYS_CALLED_ON_NULL_OR_UNDEFINED => "Object.keys called on null or undefined",
    OBJECT_PROTOTYPE_PROTO_SETTER_CALLED_ON_NULL_OR_UNDEFINED => "Object.prototype.__proto__ setter called on null or undefined",
    OBJECT_PROTOTYPE_PROTO_SETTER_COULD_NOT_SET_PROTOTYPE => "Object.prototype.__proto__ setter could not set prototype",
    OBJECT_PROTOTYPE_HASOWNPROPERTY_CALLED_ON_NULL_OR_UNDEFINED => "Object.prototype.hasOwnProperty called on null or undefined",
    OBJECT_PROTOTYPE_PROPERTYISENUMERABLE_CALLED_ON_NULL_OR_UNDEFINED => "Object.prototype.propertyIsEnumerable called on null or undefined",
    OBJECT_PROTOTYPE_TOLOCALESTRING_CALLED_ON_NULL_OR_UNDEFINED => "Object.prototype.toLocaleString called on null or undefined",
    OBJECT_PROTOTYPE_TOLOCALESTRING_TARGET_IS_NOT_CALLABLE => "Object.prototype.toLocaleString target is not callable",
    OBJECT_SEAL_COULD_NOT_MAKE_AN_OWN_PROPERTY_NON_CONFIGURABLE => "Object.seal could not make an own property non-configurable",
    OBJECT_SEAL_COULD_NOT_PREVENT_EXTENSIONS => "Object.seal could not prevent extensions",
    OBJECT_SETPROTOTYPEOF_PROTOTYPE_MUST_BE_OBJECT_OR_NULL => "Object.setPrototypeOf prototype must be object or null",
    OBJECT_SETPROTOTYPEOF_RETURNED_FALSE => "Object.setPrototypeOf returned false",
    OBJECT_SETPROTOTYPEOF_TARGET_MUST_BE_OBJECT => "Object.setPrototypeOf target must be object",
    OBJECT_VALUES_CALLED_ON_NULL_OR_UNDEFINED => "Object.values called on null or undefined",
    PROMISE_CANNOT_RESOLVE_TO_ITSELF => "Promise cannot resolve to itself",
    PROMISE_CAPABILITY_CONSTRUCTOR_IS_NOT_A_CONSTRUCTOR => "Promise capability constructor is not a constructor",
    PROMISE_CAPABILITY_DID_NOT_INITIALIZE_CALLABLE_RESOLVING_FUNCTIONS => "Promise capability did not initialize callable resolving functions",
    PROMISE_CAPABILITY_EXECUTOR_CALLED_MORE_THAN_ONCE => "Promise capability executor called more than once",
    PROMISE_CONSTRUCTOR_PROPERTY_IS_NOT_AN_OBJECT => "Promise constructor property is not an object",
    PROMISE_CONSTRUCTOR_REQUIRES_NEW => "Promise constructor requires new",
    PROMISE_EXECUTOR_IS_NOT_CALLABLE => "Promise executor is not callable",
    PROMISE_KEYED_CONSTRUCTOR_RESOLVE_PROPERTY_IS_NOT_CALLABLE => "Promise keyed constructor resolve property is not callable",
    PROMISE_KEYED_INPUT_MUST_BE_AN_OBJECT => "Promise keyed input must be an object",
    PROMISE_SPECIES_IS_NOT_A_CONSTRUCTOR => "Promise species is not a constructor",
    PROMISE_ALL_CONSTRUCTOR_RESOLVE_PROPERTY_IS_NOT_CALLABLE => "Promise.all constructor resolve property is not callable",
    PROMISE_ALL_INPUT_IS_NOT_ITERABLE => "Promise.all input is not iterable",
    PROMISE_ALL_ITERABLE_CONTAINS_TOO_MANY_VALUES => "Promise.all iterable contains too many values",
    PROMISE_ALL_ITERATOR_METHOD_IS_NOT_CALLABLE => "Promise.all iterator method is not callable",
    PROMISE_ALL_ITERATOR_METHOD_MUST_RETURN_AN_OBJECT => "Promise.all iterator method must return an object",
    PROMISE_ALL_ITERATOR_NEXT_METHOD_IS_NOT_CALLABLE => "Promise.all iterator next method is not callable",
    PROMISE_ALL_ITERATOR_NEXT_RESULT_MUST_BE_AN_OBJECT => "Promise.all iterator next result must be an object",
    PROMISE_PROTOTYPE_FINALLY_CALLED_ON_NON_OBJECT_RECEIVER => "Promise.prototype.finally called on non-object receiver",
    PROMISE_PROTOTYPE_THEN_CALLED_ON_INCOMPATIBLE_RECEIVER => "Promise.prototype.then called on incompatible receiver",
    PROMISE_RACE_CONSTRUCTOR_RESOLVE_PROPERTY_IS_NOT_CALLABLE => "Promise.race constructor resolve property is not callable",
    PROMISE_RACE_INPUT_IS_NOT_ITERABLE => "Promise.race input is not iterable",
    PROMISE_RACE_ITERATOR_METHOD_IS_NOT_CALLABLE => "Promise.race iterator method is not callable",
    PROMISE_RACE_ITERATOR_METHOD_MUST_RETURN_AN_OBJECT => "Promise.race iterator method must return an object",
    PROMISE_RACE_ITERATOR_NEXT_METHOD_IS_NOT_CALLABLE => "Promise.race iterator next method is not callable",
    PROMISE_RACE_ITERATOR_NEXT_RESULT_MUST_BE_AN_OBJECT => "Promise.race iterator next result must be an object",
    PROMISE_RESOLVE_RECEIVER_IS_NOT_AN_OBJECT => "Promise.resolve receiver is not an object",
    PROMISE_TRY_RECEIVER_IS_NOT_AN_OBJECT => "Promise.try receiver is not an object",
    PROPERTY_DESCRIPTOR_CANNOT_BE_BOTH_ACCESSOR_AND_DATA => "Property descriptor cannot be both accessor and data",
    PROPERTY_DESCRIPTOR_GETTER_SETTER_MUST_BE_CALLABLE_OR_UNDEFINED => "Property descriptor getter/setter must be callable or undefined",
    PROXY_APPLY_TRAP_IS_NOT_CALLABLE => "Proxy apply trap is not callable",
    PROXY_CONSTRUCT_TRAP_IS_NOT_CALLABLE => "Proxy construct trap is not callable",
    PROXY_CONSTRUCT_TRAP_RETURNED_NON_OBJECT => "Proxy construct trap returned non-object",
    PROXY_DEFINEPROPERTY_TRAP_CANNOT_ADD_PROPERTY_TO_NON_EXTENSIBLE_TARGET => "Proxy defineProperty trap cannot add property to non-extensible target",
    PROXY_DEFINEPROPERTY_TRAP_CANNOT_DEFINE_NON_CONFIGURABLE_TARGET_PROPERTY => "Proxy defineProperty trap cannot define non-configurable target property",
    PROXY_DEFINEPROPERTY_TRAP_CANNOT_REPORT_A_WRITABLE_TARGET_PROPERTY_AS_NON_WRITABLE => "Proxy defineProperty trap cannot report a writable target property as non-writable",
    PROXY_DEFINEPROPERTY_TRAP_IS_NOT_CALLABLE => "Proxy defineProperty trap is not callable",
    PROXY_DEFINEPROPERTY_TRAP_RESULT_IS_INCOMPATIBLE_WITH_TARGET_DESCRIPTOR => "Proxy defineProperty trap result is incompatible with target descriptor",
    PROXY_DEFINEPROPERTY_TRAP_RETURNED_FALSE => "Proxy defineProperty trap returned false",
    PROXY_DELETEPROPERTY_TRAP_IS_NOT_CALLABLE => "Proxy deleteProperty trap is not callable",
    PROXY_DELETEPROPERTY_TRAP_RETURNED_TRUE_FOR_NON_CONFIGURABLE_TARGET_PROPERTY => "Proxy deleteProperty trap returned true for non-configurable target property",
    PROXY_DELETEPROPERTY_TRAP_RETURNED_TRUE_FOR_NON_EXTENSIBLE_TARGET_PROPERTY => "Proxy deleteProperty trap returned true for non-extensible target property",
    PROXY_GET_TRAP_IS_NOT_CALLABLE => "Proxy get trap is not callable",
    PROXY_GET_TRAP_RETURNED_INCONSISTENT_FROZEN_DATA_PROPERTY => "Proxy get trap returned inconsistent frozen data property",
    PROXY_GET_TRAP_RETURNED_VALUE_FOR_ACCESSOR_WITHOUT_GETTER => "Proxy get trap returned value for accessor without getter",
    PROXY_GETOWNPROPERTYDESCRIPTOR_TRAP_IS_NOT_CALLABLE => "Proxy getOwnPropertyDescriptor trap is not callable",
    PROXY_GETOWNPROPERTYDESCRIPTOR_TRAP_RESULT_CANNOT_REPORT_CONFIGURABLE_FOR_NON_CONFIGURABLE_TARGET_PROPERTY => "Proxy getOwnPropertyDescriptor trap result cannot report configurable for non-configurable target property",
    PROXY_GETOWNPROPERTYDESCRIPTOR_TRAP_RESULT_CANNOT_REPORT_NON_CONFIGURABLE_TARGET_PROPERTY => "Proxy getOwnPropertyDescriptor trap result cannot report non-configurable target property",
    PROXY_GETOWNPROPERTYDESCRIPTOR_TRAP_RESULT_CANNOT_REPORT_NON_WRITABLE_TARGET_PROPERTY => "Proxy getOwnPropertyDescriptor trap result cannot report non-writable target property",
    PROXY_GETOWNPROPERTYDESCRIPTOR_TRAP_RESULT_INCOMPATIBLE_WITH_NON_EXTENSIBLE_TARGET => "Proxy getOwnPropertyDescriptor trap result incompatible with non-extensible target",
    PROXY_GETOWNPROPERTYDESCRIPTOR_TRAP_RESULT_IS_INCOMPATIBLE_WITH_TARGET_PROPERTY => "Proxy getOwnPropertyDescriptor trap result is incompatible with target property",
    PROXY_GETOWNPROPERTYDESCRIPTOR_TRAP_RESULT_MUST_BE_OBJECT_OR_UNDEFINED => "Proxy getOwnPropertyDescriptor trap result must be object or undefined",
    PROXY_GETOWNPROPERTYDESCRIPTOR_TRAP_RETURNED_UNDEFINED_FOR_NON_CONFIGURABLE_TARGET_PROPERTY => "Proxy getOwnPropertyDescriptor trap returned undefined for non-configurable target property",
    PROXY_GETOWNPROPERTYDESCRIPTOR_TRAP_RETURNED_UNDEFINED_FOR_NON_EXTENSIBLE_TARGET => "Proxy getOwnPropertyDescriptor trap returned undefined for non-extensible target",
    PROXY_GETPROTOTYPEOF_TRAP_IS_NOT_CALLABLE => "Proxy getPrototypeOf trap is not callable",
    PROXY_GETPROTOTYPEOF_TRAP_RESULT_DOES_NOT_MATCH_TARGET => "Proxy getPrototypeOf trap result does not match target",
    PROXY_GETPROTOTYPEOF_TRAP_RESULT_MUST_BE_OBJECT_OR_NULL => "Proxy getPrototypeOf trap result must be object or null",
    PROXY_HANDLER_IS_NULL => "Proxy handler is null",
    PROXY_HANDLER_MUST_BE_OBJECT => "Proxy handler must be object",
    PROXY_HAS_TRAP_IS_NOT_CALLABLE => "Proxy has trap is not callable",
    PROXY_HAS_TRAP_RETURNED_FALSE_FOR_NON_CONFIGURABLE_TARGET_PROPERTY => "Proxy has trap returned false for non-configurable target property",
    PROXY_HAS_TRAP_RETURNED_FALSE_FOR_NON_EXTENSIBLE_TARGET_PROPERTY => "Proxy has trap returned false for non-extensible target property",
    PROXY_ISEXTENSIBLE_TRAP_IS_NOT_CALLABLE => "Proxy isExtensible trap is not callable",
    PROXY_ISEXTENSIBLE_TRAP_RESULT_DOES_NOT_MATCH_TARGET => "Proxy isExtensible trap result does not match target",
    PROXY_OWNKEYS_TRAP_IS_NOT_CALLABLE => "Proxy ownKeys trap is not callable",
    PROXY_OWNKEYS_TRAP_RESULT_CONTAINED_A_DUPLICATE_KEY => "Proxy ownKeys trap result contained a duplicate key",
    PROXY_OWNKEYS_TRAP_RESULT_CONTAINED_A_NON_PROPERTY_KEY => "Proxy ownKeys trap result contained a non-property key",
    PROXY_OWNKEYS_TRAP_RESULT_CONTAINS_AN_EXTRA_KEY_FOR_A_NON_EXTENSIBLE_TARGET => "Proxy ownKeys trap result contains an extra key for a non-extensible target",
    PROXY_OWNKEYS_TRAP_RESULT_DOES_NOT_MATCH_NON_EXTENSIBLE_TARGET => "Proxy ownKeys trap result does not match non-extensible target",
    PROXY_OWNKEYS_TRAP_RESULT_MUST_BE_AN_OBJECT => "Proxy ownKeys trap result must be an object",
    PROXY_OWNKEYS_TRAP_RESULT_OMITTED_TARGET_PROPERTY => "Proxy ownKeys trap result omitted target property",
    PROXY_PREVENTEXTENSIONS_TRAP_IS_NOT_CALLABLE => "Proxy preventExtensions trap is not callable",
    PROXY_PREVENTEXTENSIONS_TRAP_RETURNED_FALSE => "Proxy preventExtensions trap returned false",
    PROXY_PREVENTEXTENSIONS_TRAP_RETURNED_TRUE_FOR_EXTENSIBLE_TARGET => "Proxy preventExtensions trap returned true for extensible target",
    PROXY_SET_TRAP_IS_NOT_CALLABLE => "Proxy set trap is not callable",
    PROXY_SET_TRAP_RESULT_IS_INCOMPATIBLE_WITH_TARGET_DESCRIPTOR => "Proxy set trap result is incompatible with target descriptor",
    PROXY_SET_TRAP_RETURNED_FALSE => "Proxy set trap returned false",
    PROXY_SETPROTOTYPEOF_TRAP_IS_NOT_CALLABLE => "Proxy setPrototypeOf trap is not callable",
    PROXY_SETPROTOTYPEOF_TRAP_RESULT_INCOMPATIBLE_WITH_NON_EXTENSIBLE_TARGET => "Proxy setPrototypeOf trap result incompatible with non-extensible target",
    PROXY_TARGET_MUST_BE_OBJECT => "Proxy target must be object",
    REDUCE_OF_EMPTY_ARRAY_WITH_NO_INITIAL_VALUE => "Reduce of empty array with no initial value",
    REDUCE_OF_EMPTY_TYPED_ARRAY_WITH_NO_INITIAL_VALUE => "Reduce of empty typed array with no initial value",
    REFLECT_APPLY_ARGUMENTSLIST_MUST_BE_AN_ARRAY => "Reflect.apply argumentsList must be an array",
    REFLECT_APPLY_ARGUMENTSLIST_MUST_BE_ARRAY_LIKE => "Reflect.apply argumentsList must be array-like",
    REFLECT_APPLY_TARGET_MUST_BE_CALLABLE => "Reflect.apply target must be callable",
    REFLECT_CONSTRUCT_ARGUMENTSLIST_MUST_BE_AN_ARRAY => "Reflect.construct argumentsList must be an array",
    REFLECT_CONSTRUCT_ARGUMENTSLIST_MUST_BE_ARRAY_LIKE => "Reflect.construct argumentsList must be array-like",
    REFLECT_CONSTRUCT_NEWTARGET_IS_NOT_A_CONSTRUCTOR => "Reflect.construct newTarget is not a constructor",
    REFLECT_CONSTRUCT_TARGET_IS_NOT_A_CONSTRUCTOR => "Reflect.construct target is not a constructor",
    REFLECT_DEFINEPROPERTY_ATTRIBUTES_MUST_BE_OBJECT => "Reflect.defineProperty attributes must be object",
    REFLECT_DEFINEPROPERTY_TARGET_MUST_BE_OBJECT => "Reflect.defineProperty target must be object",
    REFLECT_DELETEPROPERTY_TARGET_MUST_BE_OBJECT => "Reflect.deleteProperty target must be object",
    REFLECT_GET_TARGET_MUST_BE_OBJECT => "Reflect.get target must be object",
    REFLECT_GETOWNPROPERTYDESCRIPTOR_TARGET_MUST_BE_OBJECT => "Reflect.getOwnPropertyDescriptor target must be object",
    REFLECT_GETPROTOTYPEOF_TARGET_MUST_BE_OBJECT => "Reflect.getPrototypeOf target must be object",
    REFLECT_HAS_TARGET_MUST_BE_OBJECT => "Reflect.has target must be object",
    REFLECT_ISEXTENSIBLE_TARGET_MUST_BE_OBJECT => "Reflect.isExtensible target must be object",
    REFLECT_OWNKEYS_TARGET_MUST_BE_OBJECT => "Reflect.ownKeys target must be object",
    REFLECT_PREVENTEXTENSIONS_TARGET_MUST_BE_OBJECT => "Reflect.preventExtensions target must be object",
    REFLECT_SET_TARGET_MUST_BE_OBJECT => "Reflect.set target must be object",
    REGEXP_STRING_ITERATOR_EXEC_RETURNED_NON_OBJECT => "RegExp String Iterator exec returned non-object",
    REGEXP_STRING_ITERATOR_NEXT_CALLED_ON_INCOMPATIBLE_RECEIVER => "RegExp String Iterator next called on incompatible receiver",
    REGEXP_COMPILED_PROGRAM_MATCHER_FAILED => "RegExp compiled program matcher failed",
    REGEXP_LEGACY_STATIC_ACCESSOR_RECEIVER_MUST_BE_REGEXP => "RegExp legacy static accessor receiver must be RegExp",
    REGEXP_LEGACY_STATIC_STATE_IS_UNAVAILABLE => "RegExp legacy static state is unavailable",
    REGEXP_LEGACY_COMPILE_REQUIRES_ORIGINAL_REALM_AND_ENABLED_RECEIVER => "RegExp.prototype.compile requires its original Realm and a legacy-enabled receiver",
    REGEXP_MATCHER_SCRATCH_ARENA_EXCEEDS_THE_ENGINE_ADDRESSABLE_RESOURCE_LIMIT => "RegExp matcher scratch arena exceeds the engine addressable resource limit",
    REGEXP_RUNTIME_COMPILER_EXCEEDED_ITS_ADDRESSABLE_RESOURCE_LIMIT => "RegExp runtime compiler exceeded its addressable resource limit",
    REGEXP_RUNTIME_COMPILER_PRODUCED_AN_INVALID_PROGRAM => "RegExp runtime compiler produced an invalid program",
    REGEXP_ESCAPE_INPUT_MUST_BE_A_STRING => "RegExp.escape input must be a string",
    REGEXP_PROTOTYPE_COMPILE_FLAGS_MUST_BE_UNDEFINED_WHEN_PATTERN_IS_REGEXP => "RegExp.prototype.compile flags must be undefined when pattern is RegExp",
    REGEXP_PROTOTYPE_COMPILE_RECEIVER_IS_NOT_A_DIRECT_REGEXP_INSTANCE => "RegExp.prototype.compile receiver is not a direct RegExp instance",
    REGEXP_PROTOTYPE_EXEC_RECEIVER_IS_NOT_REGEXP => "RegExp.prototype.exec receiver is not RegExp",
    REGEXP_PROTOTYPE_FLAGS_GETTER_RECEIVER_IS_NOT_AN_OBJECT => "RegExp.prototype.flags getter receiver is not an object",
    REGEXP_PROTOTYPE_TEST_EXEC_RESULT_IS_NOT_AN_OBJECT_OR_NULL => "RegExp.prototype.test exec result is not an object or null",
    REGEXP_PROTOTYPE_TEST_RECEIVER_IS_NOT_AN_OBJECT => "RegExp.prototype.test receiver is not an object",
    REGEXP_PROTOTYPE_SYMBOL_MATCHALL_IS_UNSUPPORTED_IN_WASM_AOT => "RegExp.prototype[Symbol.matchAll] is unsupported in wasm-aot",
    REGEXP_PROTOTYPE_SYMBOL_MATCHALL_RECEIVER_IS_NOT_OBJECT => "RegExp.prototype[Symbol.matchAll] receiver is not object",
    REGEXP_PROTOTYPE_SYMBOL_MATCHALL_SPECIES_IS_NOT_A_CONSTRUCTOR => "RegExp.prototype[Symbol.matchAll] species is not a constructor",
    REGEXP_PROTOTYPE_SYMBOL_MATCH_EXEC_RESULT_IS_NOT_OBJECT_OR_NULL => "RegExp.prototype[Symbol.match] exec result is not object or null",
    REGEXP_PROTOTYPE_SYMBOL_REPLACE_EXEC_RESULT_IS_NOT_AN_OBJECT_OR_NULL => "RegExp.prototype[Symbol.replace] exec result is not an object or null",
    REGEXP_PROTOTYPE_SYMBOL_REPLACE_RECEIVER_IS_NOT_AN_OBJECT => "RegExp.prototype[Symbol.replace] receiver is not an object",
    REGEXP_PROTOTYPE_SYMBOL_SEARCH_EXEC_RESULT_IS_NOT_OBJECT_OR_NULL => "RegExp.prototype[Symbol.search] exec result is not object or null",
    REGEXP_PROTOTYPE_SYMBOL_SEARCH_IS_UNSUPPORTED_IN_WASM_AOT => "RegExp.prototype[Symbol.search] is unsupported in wasm-aot",
    REGEXP_PROTOTYPE_SYMBOL_SEARCH_RECEIVER_IS_NOT_REGEXP => "RegExp.prototype[Symbol.search] receiver is not RegExp",
    REGEXP_PROTOTYPE_SYMBOL_SPLIT_CONSTRUCTOR_IS_NOT_AN_OBJECT => "RegExp.prototype[Symbol.split] constructor is not an object",
    REGEXP_PROTOTYPE_SYMBOL_SPLIT_EXEC_RESULT_IS_NOT_AN_OBJECT_OR_NULL => "RegExp.prototype[Symbol.split] exec result is not an object or null",
    REGEXP_PROTOTYPE_SYMBOL_SPLIT_RECEIVER_MUST_BE_AN_OBJECT => "RegExp.prototype[Symbol.split] receiver must be an object",
    REGEXP_PROTOTYPE_SYMBOL_SPLIT_SPECIES_IS_NOT_A_CONSTRUCTOR => "RegExp.prototype[Symbol.split] species is not a constructor",
    RIGHT_HAND_SIDE_OF_INSTANCEOF_IS_NOT_CALLABLE => "Right-hand side of 'instanceof' is not callable",
    ROUNDING_INCREMENT_REQUIRES_EQUAL_FRACTION_DIGITS => "Rounding increment requires equal fraction digits",
    ROUNDING_INCREMENT_REQUIRES_FRACTION_PRECISION => "Rounding increment requires fraction precision",
    SEGMENT_ITERATOR_NEXT_REQUIRES_A_SEGMENT_ITERATOR_RECEIVER => "Segment iterator next requires a Segment iterator receiver",
    SEGMENTS_METHOD_REQUIRES_A_SEGMENTS_RECEIVER => "Segments method requires a Segments receiver",
    SET_ITERATOR_PROTOTYPE_NEXT_RECEIVER_DOES_NOT_HAVE_SET => "Set Iterator.prototype.next receiver does not have [[Set]]",
    SET_ITERATOR_PROTOTYPE_NEXT_RECEIVER_IS_NOT_AN_OBJECT => "Set Iterator.prototype.next receiver is not an object",
    SET_CONSTRUCTOR_ADD_METHOD_IS_NOT_CALLABLE => "Set constructor add method is not callable",
    SET_CONSTRUCTOR_ITERATOR_METHOD_IS_NOT_CALLABLE => "Set constructor iterator method is not callable",
    SET_CONSTRUCTOR_ITERATOR_METHOD_MUST_RETURN_AN_OBJECT => "Set constructor iterator method must return an object",
    SET_CONSTRUCTOR_ITERATOR_NEXT_METHOD_IS_NOT_CALLABLE => "Set constructor iterator next method is not callable",
    SET_CONSTRUCTOR_ITERATOR_NEXT_RESULT_MUST_BE_AN_OBJECT => "Set constructor iterator next result must be an object",
    SET_CONSTRUCTOR_REQUIRES_NEW => "Set constructor requires new",
    SET_METHOD_ARGUMENT_IS_NOT_A_SET_LIKE_OBJECT => "Set method argument is not a set-like object",
    SET_METHOD_RECEIVER_DOES_NOT_HAVE_SETDATA => "Set method receiver does not have [[SetData]]",
    SET_METHOD_RECEIVER_IS_NOT_AN_OBJECT => "Set method receiver is not an object",
    SET_TARGET_IS_NOT_AN_OBJECT => "Set target is not an object",
    SET_LIKE_HAS_METHOD_IS_NOT_CALLABLE => "Set-like has method is not callable",
    SET_LIKE_ITERATOR_NEXT_METHOD_IS_NOT_CALLABLE => "Set-like iterator next method is not callable",
    SET_LIKE_ITERATOR_NEXT_RESULT_MUST_BE_AN_OBJECT => "Set-like iterator next result must be an object",
    SET_LIKE_KEYS_METHOD_IS_NOT_CALLABLE => "Set-like keys method is not callable",
    SET_LIKE_KEYS_METHOD_MUST_RETURN_AN_OBJECT => "Set-like keys method must return an object",
    SET_LIKE_SIZE_IS_NAN => "Set-like size is NaN",
    SET_LIKE_SIZE_IS_NEGATIVE => "Set-like size is negative",
    SET_PROTOTYPE_FOREACH_CALLBACK_MUST_BE_CALLABLE => "Set.prototype.forEach callback must be callable",
    SHAREDARRAYBUFFER_GETTER_REQUIRES_SHAREDARRAYBUFFER => "SharedArrayBuffer getter requires SharedArrayBuffer",
    SHAREDARRAYBUFFER_GROW_LENGTH_IS_OUT_OF_RANGE => "SharedArrayBuffer grow length is out of range",
    SHAREDARRAYBUFFER_GROW_LENGTH_IS_SMALLER_THAN_ITS_CURRENT_BYTE_LENGTH => "SharedArrayBuffer grow length is smaller than its current byte length",
    SHAREDARRAYBUFFER_GROW_RECEIVER_IS_NOT_GROWABLE_SHAREDARRAYBUFFER => "SharedArrayBuffer grow receiver is not growable SharedArrayBuffer",
    SHAREDARRAYBUFFER_SLICE_RECEIVER_IS_NOT_SHAREDARRAYBUFFER => "SharedArrayBuffer slice receiver is not SharedArrayBuffer",
    SHAREDARRAYBUFFER_SPECIES_CONSTRUCTOR_RETURNED_INVALID_SHAREDARRAYBUFFER => "SharedArrayBuffer species constructor returned invalid SharedArrayBuffer",
    SPREAD_ARGUMENT_IS_NOT_ITERABLE => "Spread argument is not iterable",
    SPREAD_ITERATOR_METHOD_MUST_RETURN_OBJECT => "Spread iterator method must return object",
    SPREAD_ITERATOR_NEXT_MUST_BE_CALLABLE => "Spread iterator next must be callable",
    SPREAD_ITERATOR_NEXT_RESULT_MUST_BE_OBJECT => "Spread iterator next result must be object",
    STRING_ITERATOR_NEXT_CALLED_ON_INCOMPATIBLE_RECEIVER => "String Iterator next called on incompatible receiver",
    STRING_METHOD_REGEXP_FLAGS_MUST_CONTAIN_G => "String method RegExp flags must contain g",
    STRING_FROMCODEPOINT_ARGUMENT_MUST_BE_AN_INTEGER_FROM_0_THROUGH_0X10FFFF => "String.fromCodePoint argument must be an integer from 0 through 0x10FFFF",
    STRING_PROTOTYPE_HTML_METHOD_RECEIVER_IS_NULL_OR_UNDEFINED => "String.prototype HTML method receiver is null or undefined",
    STRING_PROTOTYPE_METHOD_RECEIVER_IS_NULL_OR_UNDEFINED => "String.prototype method receiver is null or undefined",
    STRING_PROTOTYPE_METHOD_REQUIRES_A_STRING_RECEIVER => "String.prototype method requires a String receiver",
    STRING_PROTOTYPE_SYMBOL_HOOK_IS_NOT_CALLABLE => "String.prototype symbol hook is not callable",
    STRING_PROTOTYPE_LOCALECOMPARE_CALLED_ON_NULL_OR_UNDEFINED => "String.prototype.localeCompare called on null or undefined",
    STRING_PROTOTYPE_MATCH_REGEXP_MATCH_IS_NOT_CALLABLE => "String.prototype.match RegExp @@match is not callable",
    STRING_PROTOTYPE_MATCHALL_REGEXP_MATCHALL_IS_NOT_CALLABLE => "String.prototype.matchAll RegExp @@matchAll is not callable",
    STRING_PROTOTYPE_NORMALIZE_FORM_MUST_BE_NFC_NFD_NFKC_OR_NFKD => "String.prototype.normalize form must be NFC, NFD, NFKC, or NFKD",
    STRING_PROTOTYPE_NORMALIZE_RECEIVER_IS_NULL_OR_UNDEFINED => "String.prototype.normalize receiver is null or undefined",
    SYMBOL_IS_NOT_A_CONSTRUCTOR => "Symbol is not a constructor",
    SYMBOL_KEYFOR_ARGUMENT_MUST_BE_A_SYMBOL => "Symbol.keyFor argument must be a symbol",
    SYMBOL_PROTOTYPE_DESCRIPTION_REQUIRES_THAT_THIS_BE_A_SYMBOL => "Symbol.prototype.description requires that 'this' be a Symbol",
    SYMBOL_PROTOTYPE_TOSTRING_REQUIRES_THAT_THIS_BE_A_SYMBOL => "Symbol.prototype.toString requires that 'this' be a Symbol",
    SYMBOL_PROTOTYPE_VALUEOF_REQUIRES_THAT_THIS_BE_A_SYMBOL => "Symbol.prototype.valueOf requires that 'this' be a Symbol",
    SYMBOL_PROTOTYPE_SYMBOL_TOPRIMITIVE_REQUIRES_THAT_THIS_BE_A_SYMBOL => "Symbol.prototype[Symbol.toPrimitive] requires that 'this' be a Symbol",
    TEMPORAL_CALENDAR_DOES_NOT_MATCH_THE_FORMATTER_CALENDAR => "Temporal calendar does not match the formatter calendar",
    TEMPORAL_ERA_AND_ERAYEAR_MUST_BE_PROVIDED_TOGETHER => "Temporal era and eraYear must be provided together",
    TEMPORAL_ERA_AND_YEAR_MUST_AGREE => "Temporal era and year must agree",
    TEMPORAL_ERA_MUST_BE_A_STRING => "Temporal era must be a string",
    TEMPORAL_ERAYEAR_MUST_BE_FINITE => "Temporal eraYear must be finite",
    TEMPORAL_PARTIAL_DATE_STRINGS_MUST_NOT_CARRY_A_UTC_DESIGNATOR => "Temporal partial-date strings must not carry a UTC designator",
    TEMPORAL_TIME_ZONE_OFFSET_MUST_USE_MINUTE_PRECISION => "Temporal time zone offset must use minute precision",
    TEMPORAL_TIME_ZONE_STRING_REQUIRES_AN_OFFSET_OR_BRACKETED_TIME_ZONE => "Temporal time zone string requires an offset or bracketed time zone",
    TEMPORAL_DURATION_CONSTRUCTOR_REQUIRES_NEW => "Temporal.Duration constructor requires new",
    TEMPORAL_DURATION_DOES_NOT_SUPPORT_IMPLICIT_CONVERSION_USE_COMPARE => "Temporal.Duration does not support implicit conversion; use compare()",
    TEMPORAL_DURATION_EXPECTS_A_STRING_A_PROPERTY_BAG_OR_A_TEMPORAL_DURATION => "Temporal.Duration expects a string, a property bag, or a Temporal.Duration",
    TEMPORAL_DURATION_FIELD_MUST_BE_AN_INTEGER => "Temporal.Duration field must be an integer",
    TEMPORAL_DURATION_OPERATION_REQUIRES_RELATIVETO_FOR_CALENDAR_UNITS => "Temporal.Duration operation requires relativeTo for calendar units",
    TEMPORAL_DURATION_OPTIONS_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Temporal.Duration options must be an object or undefined",
    TEMPORAL_DURATION_RECEIVER_DOES_NOT_HAVE_INITIALIZEDTEMPORALDURATION => "Temporal.Duration receiver does not have [[InitializedTemporalDuration]]",
    TEMPORAL_DURATION_RELATIVETO_FIELD_MUST_BE_FINITE => "Temporal.Duration relativeTo field must be finite",
    TEMPORAL_DURATION_RELATIVETO_IS_OUTSIDE_THE_REPRESENTABLE_DATE_TIME_RANGE => "Temporal.Duration relativeTo is outside the representable date time range",
    TEMPORAL_DURATION_RELATIVETO_MONTH_AND_DAY_MUST_BE_POSITIVE => "Temporal.Duration relativeTo month and day must be positive",
    TEMPORAL_DURATION_RELATIVETO_MONTHCODE_MUST_BE_A_STRING => "Temporal.Duration relativeTo monthCode must be a string",
    TEMPORAL_DURATION_RELATIVETO_OFFSET_MUST_BE_A_STRING => "Temporal.Duration relativeTo offset must be a string",
    TEMPORAL_DURATION_REQUIRES_AT_LEAST_ONE_DURATION_FIELD => "Temporal.Duration requires at least one duration field",
    TEMPORAL_DURATION_PROTOTYPE_ROUND_CANNOT_BALANCE_DATE_UNITS_WITH_A_ROUNDING_INCREMENT_ABOVE_1 => "Temporal.Duration.prototype.round cannot balance date units with a rounding increment above 1",
    TEMPORAL_DURATION_PROTOTYPE_ROUND_REQUIRES_LARGESTUNIT_SMALLESTUNIT_OR_BOTH => "Temporal.Duration.prototype.round requires largestUnit, smallestUnit, or both",
    TEMPORAL_DURATION_PROTOTYPE_TOTAL_REQUIRES_A_UNIT => "Temporal.Duration.prototype.total requires a unit",
    TEMPORAL_DURATION_PROTOTYPE_WITH_DOES_NOT_ACCEPT_A_TEMPORAL_DURATION => "Temporal.Duration.prototype.with does not accept a Temporal.Duration",
    TEMPORAL_DURATION_PROTOTYPE_WITH_REQUIRES_AN_OBJECT => "Temporal.Duration.prototype.with requires an object",
    TEMPORAL_INSTANT_ARITHMETIC_DOES_NOT_ACCEPT_DATE_UNITS => "Temporal.Instant arithmetic does not accept date units",
    TEMPORAL_INSTANT_CONSTRUCTOR_REQUIRES_NEW => "Temporal.Instant constructor requires new",
    TEMPORAL_INSTANT_DOES_NOT_SUPPORT_IMPLICIT_CONVERSION_USE_COMPARE_OR_EQUALS => "Temporal.Instant does not support implicit conversion; use compare() or equals()",
    TEMPORAL_INSTANT_EPOCH_NANOSECONDS_ARE_OUTSIDE_THE_SUPPORTED_RANGE => "Temporal.Instant epoch nanoseconds are outside the supported range",
    TEMPORAL_INSTANT_RECEIVER_DOES_NOT_HAVE_INITIALIZEDTEMPORALINSTANT => "Temporal.Instant receiver does not have [[InitializedTemporalInstant]]",
    TEMPORAL_INSTANT_FROM_REQUIRES_A_STRING_OR_TEMPORAL_INSTANT => "Temporal.Instant.from requires a string or Temporal.Instant",
    TEMPORAL_INSTANT_FROMEPOCHMILLISECONDS_REQUIRES_AN_INTEGRAL_NUMBER => "Temporal.Instant.fromEpochMilliseconds requires an integral Number",
    TEMPORAL_INSTANT_PROTOTYPE_ROUND_REQUIRES_A_ROUNDTO_ARGUMENT => "Temporal.Instant.prototype.round requires a roundTo argument",
    TEMPORAL_INSTANT_PROTOTYPE_ROUND_REQUIRES_SMALLESTUNIT => "Temporal.Instant.prototype.round requires smallestUnit",
    TEMPORAL_INSTANT_PROTOTYPE_TOZONEDDATETIMEISO_REQUIRES_A_TIME_ZONE => "Temporal.Instant.prototype.toZonedDateTimeISO requires a time zone",
    TEMPORAL_PLAINDATE_CALENDAR_MUST_BE_A_STRING => "Temporal.PlainDate calendar must be a string",
    TEMPORAL_PLAINDATE_CONSTRUCTOR_REQUIRES_NEW => "Temporal.PlainDate constructor requires new",
    TEMPORAL_PLAINDATE_DAY_MUST_BE_AN_INTEGER => "Temporal.PlainDate day must be an integer",
    TEMPORAL_PLAINDATE_DOES_NOT_SUPPORT_IMPLICIT_CONVERSION_USE_COMPARE_OR_EQUALS => "Temporal.PlainDate does not support implicit conversion; use compare() or equals()",
    TEMPORAL_PLAINDATE_EXPECTS_A_STRING_A_PROPERTY_BAG_OR_A_TEMPORAL_PLAINDATE => "Temporal.PlainDate expects a string, a property bag, or a Temporal.PlainDate",
    TEMPORAL_PLAINDATE_FIELDS_MUST_BE_FINITE => "Temporal.PlainDate fields must be finite",
    TEMPORAL_PLAINDATE_FIELDS_REQUIRE_DAY => "Temporal.PlainDate fields require day",
    TEMPORAL_PLAINDATE_FIELDS_REQUIRE_MONTH_OR_MONTHCODE => "Temporal.PlainDate fields require month or monthCode",
    TEMPORAL_PLAINDATE_FIELDS_REQUIRE_YEAR => "Temporal.PlainDate fields require year",
    TEMPORAL_PLAINDATE_IS_NOT_A_VALID_ISO_DATE => "Temporal.PlainDate is not a valid ISO date",
    TEMPORAL_PLAINDATE_IS_OUTSIDE_THE_SUPPORTED_DATE_RANGE => "Temporal.PlainDate is outside the supported date range",
    TEMPORAL_PLAINDATE_MONTH_AND_DAY_MUST_BE_POSITIVE => "Temporal.PlainDate month and day must be positive",
    TEMPORAL_PLAINDATE_MONTH_AND_MONTHCODE_MUST_AGREE => "Temporal.PlainDate month and monthCode must agree",
    TEMPORAL_PLAINDATE_MONTH_MUST_BE_AN_INTEGER => "Temporal.PlainDate month must be an integer",
    TEMPORAL_PLAINDATE_MONTHCODE_MUST_BE_A_STRING => "Temporal.PlainDate monthCode must be a string",
    TEMPORAL_PLAINDATE_OPTIONS_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Temporal.PlainDate options must be an object or undefined",
    TEMPORAL_PLAINDATE_RECEIVER_DOES_NOT_HAVE_INITIALIZEDTEMPORALDATE => "Temporal.PlainDate receiver does not have [[InitializedTemporalDate]]",
    TEMPORAL_PLAINDATE_STRING_MUST_NOT_USE_THE_UTC_DESIGNATOR => "Temporal.PlainDate string must not use the UTC designator",
    TEMPORAL_PLAINDATE_UNTIL_AND_SINCE_REQUIRE_THE_SAME_CALENDAR => "Temporal.PlainDate until and since require the same calendar",
    TEMPORAL_PLAINDATE_YEAR_MUST_BE_AN_INTEGER => "Temporal.PlainDate year must be an integer",
    TEMPORAL_PLAINDATE_PROTOTYPE_TOLOCALESTRING_DOES_NOT_SUPPORT_THE_TIMESTYLE_OPTION => "Temporal.PlainDate.prototype.toLocaleString does not support the timeStyle option",
    TEMPORAL_PLAINDATE_PROTOTYPE_WITH_DOES_NOT_ACCEPT_A_TEMPORAL_OBJECT => "Temporal.PlainDate.prototype.with does not accept a Temporal object",
    TEMPORAL_PLAINDATE_PROTOTYPE_WITH_DOES_NOT_ACCEPT_CALENDAR_OR_TIMEZONE => "Temporal.PlainDate.prototype.with does not accept calendar or timeZone",
    TEMPORAL_PLAINDATE_PROTOTYPE_WITH_REQUIRES_AN_OBJECT => "Temporal.PlainDate.prototype.with requires an object",
    TEMPORAL_PLAINDATE_PROTOTYPE_WITH_REQUIRES_AT_LEAST_ONE_DATE_FIELD => "Temporal.PlainDate.prototype.with requires at least one date field",
    TEMPORAL_PLAINDATETIME_CALENDAR_MUST_BE_A_STRING => "Temporal.PlainDateTime calendar must be a string",
    TEMPORAL_PLAINDATETIME_CONSTRUCTOR_REQUIRES_NEW => "Temporal.PlainDateTime constructor requires new",
    TEMPORAL_PLAINDATETIME_DOES_NOT_SUPPORT_IMPLICIT_CONVERSION_USE_COMPARE_OR_EQUALS => "Temporal.PlainDateTime does not support implicit conversion; use compare() or equals()",
    TEMPORAL_PLAINDATETIME_EXPECTS_A_STRING_A_PROPERTY_BAG_OR_A_TEMPORAL_PLAINDATETIME => "Temporal.PlainDateTime expects a string, a property bag, or a Temporal.PlainDateTime",
    TEMPORAL_PLAINDATETIME_FIELD_MUST_BE_AN_INTEGER => "Temporal.PlainDateTime field must be an integer",
    TEMPORAL_PLAINDATETIME_FIELDS_MUST_BE_FINITE => "Temporal.PlainDateTime fields must be finite",
    TEMPORAL_PLAINDATETIME_IS_OUTSIDE_THE_SUPPORTED_DATE_RANGE => "Temporal.PlainDateTime is outside the supported date range",
    TEMPORAL_PLAINDATETIME_MONTH_AND_DAY_MUST_BE_POSITIVE => "Temporal.PlainDateTime month and day must be positive",
    TEMPORAL_PLAINDATETIME_OPTIONS_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Temporal.PlainDateTime options must be an object or undefined",
    TEMPORAL_PLAINDATETIME_RECEIVER_DOES_NOT_HAVE_INITIALIZEDTEMPORALDATETIME => "Temporal.PlainDateTime receiver does not have [[InitializedTemporalDateTime]]",
    TEMPORAL_PLAINDATETIME_STRING_MUST_NOT_USE_THE_UTC_DESIGNATOR => "Temporal.PlainDateTime string must not use the UTC designator",
    TEMPORAL_PLAINDATETIME_UNTIL_AND_SINCE_REQUIRE_THE_SAME_CALENDAR => "Temporal.PlainDateTime until and since require the same calendar",
    TEMPORAL_PLAINDATETIME_PROTOTYPE_ROUND_REQUIRES_A_ROUNDTO_ARGUMENT => "Temporal.PlainDateTime.prototype.round requires a roundTo argument",
    TEMPORAL_PLAINDATETIME_PROTOTYPE_ROUND_REQUIRES_SMALLESTUNIT => "Temporal.PlainDateTime.prototype.round requires smallestUnit",
    TEMPORAL_PLAINDATETIME_PROTOTYPE_TOZONEDDATETIME_OPTIONS_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Temporal.PlainDateTime.prototype.toZonedDateTime options must be an object or undefined",
    TEMPORAL_PLAINDATETIME_PROTOTYPE_TOZONEDDATETIME_REQUIRES_A_TIME_ZONE => "Temporal.PlainDateTime.prototype.toZonedDateTime requires a time zone",
    TEMPORAL_PLAINDATETIME_PROTOTYPE_WITH_DOES_NOT_ACCEPT_A_TEMPORAL_OBJECT => "Temporal.PlainDateTime.prototype.with does not accept a Temporal object",
    TEMPORAL_PLAINDATETIME_PROTOTYPE_WITH_DOES_NOT_ACCEPT_CALENDAR_OR_TIMEZONE => "Temporal.PlainDateTime.prototype.with does not accept calendar or timeZone",
    TEMPORAL_PLAINDATETIME_PROTOTYPE_WITH_REQUIRES_AN_OBJECT => "Temporal.PlainDateTime.prototype.with requires an object",
    TEMPORAL_PLAINDATETIME_PROTOTYPE_WITH_REQUIRES_AT_LEAST_ONE_DATE_OR_TIME_FIELD => "Temporal.PlainDateTime.prototype.with requires at least one date or time field",
    TEMPORAL_PLAINMONTHDAY_CONSTRUCTOR_REQUIRES_NEW => "Temporal.PlainMonthDay constructor requires new",
    TEMPORAL_PLAINMONTHDAY_DAY_MUST_BE_AN_INTEGER => "Temporal.PlainMonthDay day must be an integer",
    TEMPORAL_PLAINMONTHDAY_DOES_NOT_SUPPORT_IMPLICIT_CONVERSION_USE_COMPARE_OR_EQUALS => "Temporal.PlainMonthDay does not support implicit conversion; use compare() or equals()",
    TEMPORAL_PLAINMONTHDAY_EXPECTS_A_STRING_A_PROPERTY_BAG_OR_A_TEMPORAL_PLAINMONTHDAY => "Temporal.PlainMonthDay expects a string, a property bag, or a Temporal.PlainMonthDay",
    TEMPORAL_PLAINMONTHDAY_FIELDS_REQUIRE_DAY => "Temporal.PlainMonthDay fields require day",
    TEMPORAL_PLAINMONTHDAY_FIELDS_REQUIRE_MONTH_OR_MONTHCODE => "Temporal.PlainMonthDay fields require month or monthCode",
    TEMPORAL_PLAINMONTHDAY_IS_NOT_A_VALID_ISO_DATE => "Temporal.PlainMonthDay is not a valid ISO date",
    TEMPORAL_PLAINMONTHDAY_IS_OUTSIDE_THE_SUPPORTED_DATE_RANGE => "Temporal.PlainMonthDay is outside the supported date range",
    TEMPORAL_PLAINMONTHDAY_MONTH_AND_DAY_MUST_BE_POSITIVE => "Temporal.PlainMonthDay month and day must be positive",
    TEMPORAL_PLAINMONTHDAY_MONTH_AND_MONTHCODE_MUST_AGREE => "Temporal.PlainMonthDay month and monthCode must agree",
    TEMPORAL_PLAINMONTHDAY_MONTH_MUST_BE_AN_INTEGER => "Temporal.PlainMonthDay month must be an integer",
    TEMPORAL_PLAINMONTHDAY_MONTH_REQUIRES_YEAR_FOR_A_NON_ISO_CALENDAR => "Temporal.PlainMonthDay month requires year for a non-ISO calendar",
    TEMPORAL_PLAINMONTHDAY_MONTH_DAY_STRING_WITH_A_NON_ISO_CALENDAR_REQUIRES_A_YEAR => "Temporal.PlainMonthDay month-day string with a non-ISO calendar requires a year",
    TEMPORAL_PLAINMONTHDAY_OPTIONS_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Temporal.PlainMonthDay options must be an object or undefined",
    TEMPORAL_PLAINMONTHDAY_RECEIVER_DOES_NOT_HAVE_INITIALIZEDTEMPORALMONTHDAY => "Temporal.PlainMonthDay receiver does not have [[InitializedTemporalMonthDay]]",
    TEMPORAL_PLAINMONTHDAY_REFERENCE_YEAR_MUST_BE_AN_INTEGER => "Temporal.PlainMonthDay reference year must be an integer",
    TEMPORAL_PLAINMONTHDAY_YEAR_IS_OUTSIDE_THE_SUPPORTED_RANGE => "Temporal.PlainMonthDay year is outside the supported range",
    TEMPORAL_PLAINMONTHDAY_YEAR_MUST_BE_FINITE => "Temporal.PlainMonthDay year must be finite",
    TEMPORAL_PLAINMONTHDAY_PROTOTYPE_TOLOCALESTRING_DOES_NOT_SUPPORT_THE_TIMESTYLE_OPTION => "Temporal.PlainMonthDay.prototype.toLocaleString does not support the timeStyle option",
    TEMPORAL_PLAINMONTHDAY_PROTOTYPE_TOPLAINDATE_REQUIRES_A_YEAR => "Temporal.PlainMonthDay.prototype.toPlainDate requires a year",
    TEMPORAL_PLAINMONTHDAY_PROTOTYPE_TOPLAINDATE_REQUIRES_AN_OBJECT => "Temporal.PlainMonthDay.prototype.toPlainDate requires an object",
    TEMPORAL_PLAINMONTHDAY_PROTOTYPE_WITH_DOES_NOT_ACCEPT_A_TEMPORAL_OBJECT => "Temporal.PlainMonthDay.prototype.with does not accept a Temporal object",
    TEMPORAL_PLAINMONTHDAY_PROTOTYPE_WITH_DOES_NOT_ACCEPT_CALENDAR_OR_TIMEZONE => "Temporal.PlainMonthDay.prototype.with does not accept calendar or timeZone",
    TEMPORAL_PLAINMONTHDAY_PROTOTYPE_WITH_REQUIRES_AN_OBJECT => "Temporal.PlainMonthDay.prototype.with requires an object",
    TEMPORAL_PLAINMONTHDAY_PROTOTYPE_WITH_REQUIRES_AT_LEAST_ONE_FIELD => "Temporal.PlainMonthDay.prototype.with requires at least one field",
    TEMPORAL_PLAINTIME_CONSTRUCTOR_REQUIRES_NEW => "Temporal.PlainTime constructor requires new",
    TEMPORAL_PLAINTIME_DOES_NOT_SUPPORT_IMPLICIT_CONVERSION_USE_COMPARE_OR_EQUALS => "Temporal.PlainTime does not support implicit conversion; use compare() or equals()",
    TEMPORAL_PLAINTIME_EXPECTS_A_STRING_A_PROPERTY_BAG_OR_A_TEMPORAL_PLAINTIME => "Temporal.PlainTime expects a string, a property bag, or a Temporal.PlainTime",
    TEMPORAL_PLAINTIME_FIELD_IS_OUT_OF_RANGE => "Temporal.PlainTime field is out of range",
    TEMPORAL_PLAINTIME_FIELD_MUST_BE_AN_INTEGER => "Temporal.PlainTime field must be an integer",
    TEMPORAL_PLAINTIME_FIELD_MUST_BE_FINITE => "Temporal.PlainTime field must be finite",
    TEMPORAL_PLAINTIME_RECEIVER_DOES_NOT_HAVE_INITIALIZEDTEMPORALTIME => "Temporal.PlainTime receiver does not have [[InitializedTemporalTime]]",
    TEMPORAL_PLAINTIME_REQUIRES_AT_LEAST_ONE_TIME_FIELD => "Temporal.PlainTime requires at least one time field",
    TEMPORAL_PLAINTIME_STRING_MUST_NOT_USE_THE_UTC_DESIGNATOR => "Temporal.PlainTime string must not use the UTC designator",
    TEMPORAL_PLAINTIME_PROTOTYPE_ROUND_REQUIRES_A_ROUNDTO_ARGUMENT => "Temporal.PlainTime.prototype.round requires a roundTo argument",
    TEMPORAL_PLAINTIME_PROTOTYPE_ROUND_REQUIRES_SMALLESTUNIT => "Temporal.PlainTime.prototype.round requires smallestUnit",
    TEMPORAL_PLAINTIME_PROTOTYPE_TOLOCALESTRING_DOES_NOT_SUPPORT_THE_DATESTYLE_OPTION => "Temporal.PlainTime.prototype.toLocaleString does not support the dateStyle option",
    TEMPORAL_PLAINTIME_PROTOTYPE_WITH_DOES_NOT_ACCEPT_A_TEMPORAL_OBJECT => "Temporal.PlainTime.prototype.with does not accept a Temporal object",
    TEMPORAL_PLAINTIME_PROTOTYPE_WITH_DOES_NOT_ACCEPT_CALENDAR_OR_TIMEZONE => "Temporal.PlainTime.prototype.with does not accept calendar or timeZone",
    TEMPORAL_PLAINTIME_PROTOTYPE_WITH_REQUIRES_AN_OBJECT => "Temporal.PlainTime.prototype.with requires an object",
    TEMPORAL_PLAINYEARMONTH_ARITHMETIC_ACCEPTS_ONLY_YEARS_AND_MONTHS => "Temporal.PlainYearMonth arithmetic accepts only years and months",
    TEMPORAL_PLAINYEARMONTH_CONSTRUCTOR_REQUIRES_NEW => "Temporal.PlainYearMonth constructor requires new",
    TEMPORAL_PLAINYEARMONTH_DAY_MUST_BE_FINITE => "Temporal.PlainYearMonth day must be finite",
    TEMPORAL_PLAINYEARMONTH_DAY_MUST_BE_POSITIVE => "Temporal.PlainYearMonth day must be positive",
    TEMPORAL_PLAINYEARMONTH_DOES_NOT_SUPPORT_IMPLICIT_CONVERSION_USE_COMPARE_OR_EQUALS => "Temporal.PlainYearMonth does not support implicit conversion; use compare() or equals()",
    TEMPORAL_PLAINYEARMONTH_EXPECTS_A_STRING_A_PROPERTY_BAG_OR_A_TEMPORAL_PLAINYEARMONTH => "Temporal.PlainYearMonth expects a string, a property bag, or a Temporal.PlainYearMonth",
    TEMPORAL_PLAINYEARMONTH_FIELDS_MUST_BE_FINITE => "Temporal.PlainYearMonth fields must be finite",
    TEMPORAL_PLAINYEARMONTH_FIELDS_REQUIRE_MONTH_OR_MONTHCODE => "Temporal.PlainYearMonth fields require month or monthCode",
    TEMPORAL_PLAINYEARMONTH_FIELDS_REQUIRE_YEAR => "Temporal.PlainYearMonth fields require year",
    TEMPORAL_PLAINYEARMONTH_IS_NOT_A_VALID_ISO_DATE => "Temporal.PlainYearMonth is not a valid ISO date",
    TEMPORAL_PLAINYEARMONTH_IS_OUTSIDE_THE_SUPPORTED_RANGE => "Temporal.PlainYearMonth is outside the supported range",
    TEMPORAL_PLAINYEARMONTH_MONTH_AND_MONTHCODE_MUST_AGREE => "Temporal.PlainYearMonth month and monthCode must agree",
    TEMPORAL_PLAINYEARMONTH_MONTH_MUST_BE_AN_INTEGER => "Temporal.PlainYearMonth month must be an integer",
    TEMPORAL_PLAINYEARMONTH_MONTH_MUST_BE_POSITIVE => "Temporal.PlainYearMonth month must be positive",
    TEMPORAL_PLAINYEARMONTH_MONTHCODE_MUST_BE_A_STRING => "Temporal.PlainYearMonth monthCode must be a string",
    TEMPORAL_PLAINYEARMONTH_OPTIONS_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Temporal.PlainYearMonth options must be an object or undefined",
    TEMPORAL_PLAINYEARMONTH_RECEIVER_DOES_NOT_HAVE_INITIALIZEDTEMPORALYEARMONTH => "Temporal.PlainYearMonth receiver does not have [[InitializedTemporalYearMonth]]",
    TEMPORAL_PLAINYEARMONTH_REFERENCE_DAY_MUST_BE_AN_INTEGER => "Temporal.PlainYearMonth reference day must be an integer",
    TEMPORAL_PLAINYEARMONTH_UNTIL_AND_SINCE_REQUIRE_THE_SAME_CALENDAR => "Temporal.PlainYearMonth until and since require the same calendar",
    TEMPORAL_PLAINYEARMONTH_YEAR_MUST_BE_AN_INTEGER => "Temporal.PlainYearMonth year must be an integer",
    TEMPORAL_PLAINYEARMONTH_YEAR_MONTH_STRING_WITH_A_NON_ISO_CALENDAR_REQUIRES_A_DAY => "Temporal.PlainYearMonth year-month string with a non-ISO calendar requires a day",
    TEMPORAL_PLAINYEARMONTH_PROTOTYPE_TOLOCALESTRING_DOES_NOT_SUPPORT_THE_TIMESTYLE_OPTION => "Temporal.PlainYearMonth.prototype.toLocaleString does not support the timeStyle option",
    TEMPORAL_PLAINYEARMONTH_PROTOTYPE_TOPLAINDATE_REQUIRES_A_DAY => "Temporal.PlainYearMonth.prototype.toPlainDate requires a day",
    TEMPORAL_PLAINYEARMONTH_PROTOTYPE_TOPLAINDATE_REQUIRES_AN_OBJECT => "Temporal.PlainYearMonth.prototype.toPlainDate requires an object",
    TEMPORAL_PLAINYEARMONTH_PROTOTYPE_WITH_DOES_NOT_ACCEPT_A_TEMPORAL_OBJECT => "Temporal.PlainYearMonth.prototype.with does not accept a Temporal object",
    TEMPORAL_PLAINYEARMONTH_PROTOTYPE_WITH_DOES_NOT_ACCEPT_CALENDAR_OR_TIMEZONE => "Temporal.PlainYearMonth.prototype.with does not accept calendar or timeZone",
    TEMPORAL_PLAINYEARMONTH_PROTOTYPE_WITH_REQUIRES_AN_OBJECT => "Temporal.PlainYearMonth.prototype.with requires an object",
    TEMPORAL_PLAINYEARMONTH_PROTOTYPE_WITH_REQUIRES_AT_LEAST_ONE_FIELD => "Temporal.PlainYearMonth.prototype.with requires at least one field",
    TEMPORAL_ZONEDDATETIME_CALENDAR_MUST_BE_A_STRING => "Temporal.ZonedDateTime calendar must be a string",
    TEMPORAL_ZONEDDATETIME_CONSTRUCTOR_REQUIRES_NEW => "Temporal.ZonedDateTime constructor requires new",
    TEMPORAL_ZONEDDATETIME_DOES_NOT_SUPPORT_IMPLICIT_CONVERSION_USE_COMPARE_OR_EQUALS => "Temporal.ZonedDateTime does not support implicit conversion; use compare() or equals()",
    TEMPORAL_ZONEDDATETIME_MONTH_AND_DAY_MUST_BE_POSITIVE => "Temporal.ZonedDateTime month and day must be positive",
    TEMPORAL_ZONEDDATETIME_MONTH_AND_MONTHCODE_MUST_AGREE => "Temporal.ZonedDateTime month and monthCode must agree",
    TEMPORAL_ZONEDDATETIME_MONTHCODE_MUST_BE_A_STRING => "Temporal.ZonedDateTime monthCode must be a string",
    TEMPORAL_ZONEDDATETIME_OFFSET_MUST_BE_A_STRING => "Temporal.ZonedDateTime offset must be a string",
    TEMPORAL_ZONEDDATETIME_OPTIONS_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Temporal.ZonedDateTime options must be an object or undefined",
    TEMPORAL_ZONEDDATETIME_PROPERTY_BAG_DATE_TIME_FIELD_IS_OUT_OF_RANGE => "Temporal.ZonedDateTime property bag date-time field is out of range",
    TEMPORAL_ZONEDDATETIME_PROPERTY_BAG_FIELD_MUST_BE_FINITE => "Temporal.ZonedDateTime property bag field must be finite",
    TEMPORAL_ZONEDDATETIME_PROPERTY_BAG_MONTH_IS_OUT_OF_RANGE => "Temporal.ZonedDateTime property bag month is out of range",
    TEMPORAL_ZONEDDATETIME_PROPERTY_BAG_REQUIRES_DAY => "Temporal.ZonedDateTime property bag requires day",
    TEMPORAL_ZONEDDATETIME_PROPERTY_BAG_REQUIRES_MONTH_OR_MONTHCODE => "Temporal.ZonedDateTime property bag requires month or monthCode",
    TEMPORAL_ZONEDDATETIME_PROPERTY_BAG_REQUIRES_TIMEZONE => "Temporal.ZonedDateTime property bag requires timeZone",
    TEMPORAL_ZONEDDATETIME_PROPERTY_BAG_REQUIRES_YEAR => "Temporal.ZonedDateTime property bag requires year",
    TEMPORAL_ZONEDDATETIME_PROPERTY_BAG_YEAR_IS_OUTSIDE_THE_SUPPORTED_INSTANT_RANGE => "Temporal.ZonedDateTime property bag year is outside the supported instant range",
    TEMPORAL_ZONEDDATETIME_RECEIVER_DOES_NOT_HAVE_INITIALIZEDTEMPORALZONEDDATETIME => "Temporal.ZonedDateTime receiver does not have [[InitializedTemporalZonedDateTime]]",
    TEMPORAL_ZONEDDATETIME_STRING_REQUIRES_ONE_BRACKETED_TIME_ZONE => "Temporal.ZonedDateTime string requires one bracketed time zone",
    TEMPORAL_ZONEDDATETIME_TIME_ZONE_MUST_BE_A_STRING => "Temporal.ZonedDateTime time zone must be a string",
    TEMPORAL_ZONEDDATETIME_TRANSITION_DIRECTION_MUST_BE_A_STRING_OR_OBJECT => "Temporal.ZonedDateTime transition direction must be a string or object",
    TEMPORAL_ZONEDDATETIME_UNTIL_AND_SINCE_REQUIRE_THE_SAME_CALENDAR => "Temporal.ZonedDateTime until and since require the same calendar",
    TEMPORAL_ZONEDDATETIME_UNTIL_AND_SINCE_REQUIRE_THE_SAME_TIME_ZONE => "Temporal.ZonedDateTime until and since require the same time zone",
    TEMPORAL_ZONEDDATETIME_FROM_OPTIONS_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Temporal.ZonedDateTime.from options must be an object or undefined",
    TEMPORAL_ZONEDDATETIME_FROM_REQUIRES_A_STRING_OR_TEMPORAL_ZONEDDATETIME => "Temporal.ZonedDateTime.from requires a string or Temporal.ZonedDateTime",
    TEMPORAL_ZONEDDATETIME_PROTOTYPE_ROUND_REQUIRES_A_ROUNDTO_ARGUMENT => "Temporal.ZonedDateTime.prototype.round requires a roundTo argument",
    TEMPORAL_ZONEDDATETIME_PROTOTYPE_ROUND_REQUIRES_SMALLESTUNIT => "Temporal.ZonedDateTime.prototype.round requires smallestUnit",
    TEMPORAL_ZONEDDATETIME_PROTOTYPE_TOLOCALESTRING_DOES_NOT_SUPPORT_THE_TIMEZONE_OPTION => "Temporal.ZonedDateTime.prototype.toLocaleString does not support the timeZone option",
    TEMPORAL_ZONEDDATETIME_PROTOTYPE_WITH_DOES_NOT_ACCEPT_A_TEMPORAL_OBJECT => "Temporal.ZonedDateTime.prototype.with does not accept a Temporal object",
    TEMPORAL_ZONEDDATETIME_PROTOTYPE_WITH_DOES_NOT_ACCEPT_CALENDAR_OR_TIMEZONE => "Temporal.ZonedDateTime.prototype.with does not accept calendar or timeZone",
    TEMPORAL_ZONEDDATETIME_PROTOTYPE_WITH_OPTIONS_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Temporal.ZonedDateTime.prototype.with options must be an object or undefined",
    TEMPORAL_ZONEDDATETIME_PROTOTYPE_WITH_REQUIRES_AN_OBJECT => "Temporal.ZonedDateTime.prototype.with requires an object",
    TEMPORAL_ZONEDDATETIME_PROTOTYPE_WITH_REQUIRES_AT_LEAST_ONE_DATE_TIME_OR_OFFSET_FIELD => "Temporal.ZonedDateTime.prototype.with requires at least one date, time, or offset field",
    TEST262_AGENT_STOPPED_BEFORE_RECEIVING_A_BROADCAST => "Test262 agent stopped before receiving a broadcast",
    THE_REQUESTED_FORMAT_HAS_NO_FIELDS_IN_COMMON_WITH_THIS_TEMPORAL_TYPE => "The requested format has no fields in common with this Temporal type",
    TOINDEX_OUT_OF_RANGE => "ToIndex out of range",
    TYPEERROR => "TypeError",
    TYPEDARRAY_ACCESSOR_REQUIRES_TYPEDARRAY => "TypedArray accessor requires TypedArray",
    TYPEDARRAY_ALLOCATION_SIZE_IS_TOO_LARGE => "TypedArray allocation size is too large",
    TYPEDARRAY_BACKING_BUFFER_IS_DETACHED => "TypedArray backing buffer is detached",
    TYPEDARRAY_BYTELENGTH_MUST_BE_ALIGNED => "TypedArray byteLength must be aligned",
    TYPEDARRAY_BYTELENGTH_OUT_OF_BOUNDS => "TypedArray byteLength out of bounds",
    TYPEDARRAY_BYTELENGTH_OUT_OF_RANGE => "TypedArray byteLength out of range",
    TYPEDARRAY_BYTEOFFSET_MUST_BE_ALIGNED => "TypedArray byteOffset must be aligned",
    TYPEDARRAY_BYTEOFFSET_OUT_OF_RANGE => "TypedArray byteOffset out of range",
    TYPEDARRAY_CONSTRUCTOR_REQUIRES_NEW => "TypedArray constructor requires new",
    TYPEDARRAY_CONSTRUCTOR_SOURCE_AND_TARGET_CONTENT_TYPES_DIFFER => "TypedArray constructor source and target content types differ",
    TYPEDARRAY_EVERY_METHOD_REQUIRES_A_TYPEDARRAY => "TypedArray every method requires a TypedArray",
    TYPEDARRAY_FIND_METHOD_REQUIRES_A_TYPEDARRAY => "TypedArray find method requires a TypedArray",
    TYPEDARRAY_ITERATOR_METHOD_MUST_BE_CALLABLE => "TypedArray iterator method must be callable",
    TYPEDARRAY_ITERATOR_METHOD_MUST_RETURN_AN_OBJECT => "TypedArray iterator method must return an object",
    TYPEDARRAY_ITERATOR_METHOD_REQUIRES_A_TYPEDARRAY => "TypedArray iterator method requires a TypedArray",
    TYPEDARRAY_ITERATOR_NEXT_METHOD_MUST_BE_CALLABLE => "TypedArray iterator next method must be callable",
    TYPEDARRAY_ITERATOR_NEXT_RESULT_MUST_BE_AN_OBJECT => "TypedArray iterator next result must be an object",
    TYPEDARRAY_LENGTH_OUT_OF_RANGE => "TypedArray length out of range",
    TYPEDARRAY_SOME_METHOD_REQUIRES_A_TYPEDARRAY => "TypedArray some method requires a TypedArray",
    TYPEDARRAY_FROM_ITERATOR_NEXT_MUST_BE_CALLABLE => "TypedArray.from iterator next must be callable",
    TYPEDARRAY_FROM_ITERATOR_NEXT_RESULT_MUST_BE_OBJECT => "TypedArray.from iterator next result must be object",
    TYPEDARRAY_FROM_MAPPER_IS_NOT_CALLABLE => "TypedArray.from mapper is not callable",
    TYPEDARRAY_FROM_RECEIVER_IS_NOT_A_CONSTRUCTOR => "TypedArray.from receiver is not a constructor",
    TYPEDARRAY_OF_RECEIVER_IS_NOT_A_CONSTRUCTOR => "TypedArray.of receiver is not a constructor",
    TYPEDARRAY_PROTOTYPE_AT_CALLED_ON_INCOMPATIBLE_RECEIVER => "TypedArray.prototype.at called on incompatible receiver",
    TYPEDARRAY_PROTOTYPE_COPYWITHIN_REQUIRES_TYPEDARRAY => "TypedArray.prototype.copyWithin requires TypedArray",
    TYPEDARRAY_PROTOTYPE_EVERY_CALLBACK_IS_NOT_CALLABLE => "TypedArray.prototype.every callback is not callable",
    TYPEDARRAY_PROTOTYPE_FILL_BACKING_BUFFER_IS_IMMUTABLE => "TypedArray.prototype.fill backing buffer is immutable",
    TYPEDARRAY_PROTOTYPE_FILL_REQUIRES_TYPEDARRAY => "TypedArray.prototype.fill requires TypedArray",
    TYPEDARRAY_PROTOTYPE_FILTER_CALLBACK_IS_NOT_CALLABLE => "TypedArray.prototype.filter callback is not callable",
    TYPEDARRAY_PROTOTYPE_FILTER_CONSTRUCTOR_PROPERTY_IS_NOT_AN_OBJECT => "TypedArray.prototype.filter constructor property is not an object",
    TYPEDARRAY_PROTOTYPE_FILTER_HAS_UNKNOWN_ELEMENT_TYPE => "TypedArray.prototype.filter has unknown element type",
    TYPEDARRAY_PROTOTYPE_FILTER_REQUIRES_A_TYPEDARRAY => "TypedArray.prototype.filter requires a TypedArray",
    TYPEDARRAY_PROTOTYPE_FILTER_SPECIES_CONTENT_TYPE_DIFFERS => "TypedArray.prototype.filter species content type differs",
    TYPEDARRAY_PROTOTYPE_FILTER_SPECIES_IS_NOT_A_CONSTRUCTOR => "TypedArray.prototype.filter species is not a constructor",
    TYPEDARRAY_PROTOTYPE_FIND_PREDICATE_IS_NOT_CALLABLE => "TypedArray.prototype.find predicate is not callable",
    TYPEDARRAY_PROTOTYPE_FINDINDEX_PREDICATE_IS_NOT_CALLABLE => "TypedArray.prototype.findIndex predicate is not callable",
    TYPEDARRAY_PROTOTYPE_FINDLAST_PREDICATE_IS_NOT_CALLABLE => "TypedArray.prototype.findLast predicate is not callable",
    TYPEDARRAY_PROTOTYPE_FINDLASTINDEX_PREDICATE_IS_NOT_CALLABLE => "TypedArray.prototype.findLastIndex predicate is not callable",
    TYPEDARRAY_PROTOTYPE_FOREACH_CALLBACK_IS_NOT_CALLABLE => "TypedArray.prototype.forEach callback is not callable",
    TYPEDARRAY_PROTOTYPE_FOREACH_REQUIRES_A_TYPEDARRAY => "TypedArray.prototype.forEach requires a TypedArray",
    TYPEDARRAY_PROTOTYPE_INCLUDES_REQUIRES_A_TYPEDARRAY => "TypedArray.prototype.includes requires a TypedArray",
    TYPEDARRAY_PROTOTYPE_INDEXOF_REQUIRES_A_TYPEDARRAY => "TypedArray.prototype.indexOf requires a TypedArray",
    TYPEDARRAY_PROTOTYPE_JOIN_REQUIRES_A_TYPEDARRAY => "TypedArray.prototype.join requires a TypedArray",
    TYPEDARRAY_PROTOTYPE_LASTINDEXOF_REQUIRES_A_TYPEDARRAY => "TypedArray.prototype.lastIndexOf requires a TypedArray",
    TYPEDARRAY_PROTOTYPE_MAP_CALLBACK_IS_NOT_CALLABLE => "TypedArray.prototype.map callback is not callable",
    TYPEDARRAY_PROTOTYPE_MAP_CONSTRUCTOR_PROPERTY_IS_NOT_AN_OBJECT => "TypedArray.prototype.map constructor property is not an object",
    TYPEDARRAY_PROTOTYPE_MAP_HAS_UNKNOWN_ELEMENT_TYPE => "TypedArray.prototype.map has unknown element type",
    TYPEDARRAY_PROTOTYPE_MAP_REQUIRES_A_TYPEDARRAY => "TypedArray.prototype.map requires a TypedArray",
    TYPEDARRAY_PROTOTYPE_MAP_SPECIES_CONTENT_TYPE_DIFFERS => "TypedArray.prototype.map species content type differs",
    TYPEDARRAY_PROTOTYPE_MAP_SPECIES_IS_NOT_A_CONSTRUCTOR => "TypedArray.prototype.map species is not a constructor",
    TYPEDARRAY_PROTOTYPE_REDUCE_CALLBACK_IS_NOT_CALLABLE => "TypedArray.prototype.reduce callback is not callable",
    TYPEDARRAY_PROTOTYPE_REDUCE_REQUIRES_A_TYPEDARRAY => "TypedArray.prototype.reduce requires a TypedArray",
    TYPEDARRAY_PROTOTYPE_REDUCERIGHT_CALLBACK_IS_NOT_CALLABLE => "TypedArray.prototype.reduceRight callback is not callable",
    TYPEDARRAY_PROTOTYPE_REDUCERIGHT_REQUIRES_A_TYPEDARRAY => "TypedArray.prototype.reduceRight requires a TypedArray",
    TYPEDARRAY_PROTOTYPE_REVERSE_REQUIRES_TYPEDARRAY => "TypedArray.prototype.reverse requires TypedArray",
    TYPEDARRAY_PROTOTYPE_SET_OFFSET_IS_OUT_OF_RANGE => "TypedArray.prototype.set offset is out of range",
    TYPEDARRAY_PROTOTYPE_SET_REQUIRES_TYPEDARRAY => "TypedArray.prototype.set requires TypedArray",
    TYPEDARRAY_PROTOTYPE_SET_SOURCE_AND_TARGET_CONTENT_TYPES_DIFFER => "TypedArray.prototype.set source and target content types differ",
    TYPEDARRAY_PROTOTYPE_SET_SOURCE_IS_TOO_LARGE => "TypedArray.prototype.set source is too large",
    TYPEDARRAY_PROTOTYPE_SLICE_CONSTRUCTOR_PROPERTY_IS_NOT_AN_OBJECT => "TypedArray.prototype.slice constructor property is not an object",
    TYPEDARRAY_PROTOTYPE_SLICE_HAS_UNKNOWN_ELEMENT_TYPE => "TypedArray.prototype.slice has unknown element type",
    TYPEDARRAY_PROTOTYPE_SLICE_REQUIRES_A_TYPEDARRAY => "TypedArray.prototype.slice requires a TypedArray",
    TYPEDARRAY_PROTOTYPE_SLICE_SPECIES_CONTENT_TYPE_DIFFERS => "TypedArray.prototype.slice species content type differs",
    TYPEDARRAY_PROTOTYPE_SLICE_SPECIES_IS_NOT_A_CONSTRUCTOR => "TypedArray.prototype.slice species is not a constructor",
    TYPEDARRAY_PROTOTYPE_SOME_CALLBACK_IS_NOT_CALLABLE => "TypedArray.prototype.some callback is not callable",
    TYPEDARRAY_PROTOTYPE_SORT_REQUIRES_TYPEDARRAY => "TypedArray.prototype.sort requires TypedArray",
    TYPEDARRAY_PROTOTYPE_SUBARRAY_CONSTRUCTOR_PROPERTY_IS_NOT_AN_OBJECT => "TypedArray.prototype.subarray constructor property is not an object",
    TYPEDARRAY_PROTOTYPE_SUBARRAY_HAS_UNKNOWN_ELEMENT_TYPE => "TypedArray.prototype.subarray has unknown element type",
    TYPEDARRAY_PROTOTYPE_SUBARRAY_REQUIRES_TYPEDARRAY => "TypedArray.prototype.subarray requires TypedArray",
    TYPEDARRAY_PROTOTYPE_SUBARRAY_SPECIES_CONTENT_TYPE_DIFFERS => "TypedArray.prototype.subarray species content type differs",
    TYPEDARRAY_PROTOTYPE_SUBARRAY_SPECIES_DID_NOT_RETURN_A_TYPEDARRAY => "TypedArray.prototype.subarray species did not return a TypedArray",
    TYPEDARRAY_PROTOTYPE_SUBARRAY_SPECIES_IS_NOT_A_CONSTRUCTOR => "TypedArray.prototype.subarray species is not a constructor",
    TYPEDARRAY_PROTOTYPE_TOLOCALESTRING_ELEMENT_METHOD_IS_NOT_CALLABLE => "TypedArray.prototype.toLocaleString element method is not callable",
    TYPEDARRAY_PROTOTYPE_TOLOCALESTRING_REQUIRES_TYPEDARRAY => "TypedArray.prototype.toLocaleString requires TypedArray",
    TYPEDARRAY_PROTOTYPE_TOREVERSED_HAS_UNKNOWN_ELEMENT_TYPE => "TypedArray.prototype.toReversed has unknown element type",
    TYPEDARRAY_PROTOTYPE_TOREVERSED_REQUIRES_TYPEDARRAY => "TypedArray.prototype.toReversed requires TypedArray",
    TYPEDARRAY_PROTOTYPE_TOSORTED_HAS_UNKNOWN_ELEMENT_TYPE => "TypedArray.prototype.toSorted has unknown element type",
    TYPEDARRAY_PROTOTYPE_TOSORTED_REQUIRES_TYPEDARRAY => "TypedArray.prototype.toSorted requires TypedArray",
    TYPEDARRAY_PROTOTYPE_WITH_HAS_UNKNOWN_ELEMENT_TYPE => "TypedArray.prototype.with has unknown element type",
    TYPEDARRAY_PROTOTYPE_WITH_INDEX_OUT_OF_RANGE => "TypedArray.prototype.with index out of range",
    TYPEDARRAY_PROTOTYPE_WITH_REQUIRES_TYPEDARRAY => "TypedArray.prototype.with requires TypedArray",
    URI_UTF_8_CONTINUATION_BYTE_IS_NOT_PERCENT_ESCAPED => "URI UTF-8 continuation byte is not percent-escaped",
    URI_CONTAINS_A_HIGH_SURROGATE_WITHOUT_A_FOLLOWING_LOW_SURROGATE => "URI contains a high surrogate without a following low surrogate",
    URI_CONTAINS_A_TRAILING_HIGH_SURROGATE => "URI contains a trailing high surrogate",
    URI_CONTAINS_AN_INCOMPLETE_PERCENT_ESCAPE => "URI contains an incomplete percent escape",
    URI_CONTAINS_AN_UNPAIRED_LOW_SURROGATE => "URI contains an unpaired low surrogate",
    URI_PERCENT_ENCODING_CONTAINS_AN_INVALID_UTF_8_CONTINUATION_BYTE => "URI percent encoding contains an invalid UTF-8 continuation byte",
    URI_PERCENT_ENCODING_IS_NOT_A_SHORTEST_FORM_UNICODE_SCALAR => "URI percent encoding is not a shortest-form Unicode scalar",
    URI_PERCENT_ENCODING_STARTS_WITH_AN_INVALID_UTF_8_BYTE => "URI percent encoding starts with an invalid UTF-8 byte",
    URI_PERCENT_ESCAPE_CONTAINS_A_NON_HEX_DIGIT => "URI percent escape contains a non-hex digit",
    UINT8ARRAY_BASE64_ALPHABET_MUST_BE_BASE64_OR_BASE64URL => "Uint8Array base64 alphabet must be base64 or base64url",
    UINT8ARRAY_BASE64_LASTCHUNKHANDLING_MUST_BE_LOOSE_STRICT_OR_STOP_BEFORE_PARTIAL => "Uint8Array base64 lastChunkHandling must be loose, strict, or stop-before-partial",
    UINT8ARRAY_CODEC_BACKING_BUFFER_IS_IMMUTABLE => "Uint8Array codec backing buffer is immutable",
    UINT8ARRAY_CODEC_INPUT_MUST_BE_A_STRING => "Uint8Array codec input must be a string",
    UINT8ARRAY_CODEC_OPTIONS_MUST_BE_AN_OBJECT_OR_UNDEFINED => "Uint8Array codec options must be an object or undefined",
    UINT8ARRAY_CODEC_REQUIRES_A_UINT8ARRAY_RECEIVER => "Uint8Array codec requires a Uint8Array receiver",
    UNIT_STYLE_REQUIRES_A_UNIT_OPTION => "Unit style requires a unit option",
    UNSUPPORTED_TIMEZONE_OPTION => "Unsupported timeZone option",
    WEAKMAP_CONSTRUCTOR_ITERATOR_METHOD_IS_NOT_CALLABLE => "WeakMap constructor iterator method is not callable",
    WEAKMAP_CONSTRUCTOR_ITERATOR_METHOD_MUST_RETURN_AN_OBJECT => "WeakMap constructor iterator method must return an object",
    WEAKMAP_CONSTRUCTOR_ITERATOR_NEXT_METHOD_IS_NOT_CALLABLE => "WeakMap constructor iterator next method is not callable",
    WEAKMAP_CONSTRUCTOR_ITERATOR_NEXT_RESULT_MUST_BE_AN_OBJECT => "WeakMap constructor iterator next result must be an object",
    WEAKMAP_CONSTRUCTOR_ITERATOR_VALUE_MUST_BE_AN_OBJECT => "WeakMap constructor iterator value must be an object",
    WEAKMAP_CONSTRUCTOR_REQUIRES_NEW => "WeakMap constructor requires new",
    WEAKMAP_CONSTRUCTOR_SET_METHOD_IS_NOT_CALLABLE => "WeakMap constructor set method is not callable",
    WEAKMAP_KEY_MUST_BE_AN_OBJECT_OR_UNREGISTERED_SYMBOL => "WeakMap key must be an object or unregistered symbol",
    WEAKMAP_METHOD_RECEIVER_DOES_NOT_HAVE_WEAKMAPDATA => "WeakMap method receiver does not have [[WeakMapData]]",
    WEAKMAP_METHOD_RECEIVER_IS_NOT_AN_OBJECT => "WeakMap method receiver is not an object",
    WEAKMAP_PROTOTYPE_GETORINSERTCOMPUTED_CALLBACK_MUST_BE_CALLABLE => "WeakMap.prototype.getOrInsertComputed callback must be callable",
    WEAKREF_CONSTRUCTOR_REQUIRES_NEW => "WeakRef constructor requires new",
    WEAKREF_TARGET_CANNOT_BE_HELD_WEAKLY => "WeakRef target cannot be held weakly",
    WEAKREF_PROTOTYPE_DEREF_RECEIVER_DOES_NOT_HAVE_WEAKREFTARGET => "WeakRef.prototype.deref receiver does not have [[WeakRefTarget]]",
    WEAKSET_CONSTRUCTOR_ADD_METHOD_IS_NOT_CALLABLE => "WeakSet constructor add method is not callable",
    WEAKSET_CONSTRUCTOR_ITERATOR_METHOD_IS_NOT_CALLABLE => "WeakSet constructor iterator method is not callable",
    WEAKSET_CONSTRUCTOR_ITERATOR_METHOD_MUST_RETURN_AN_OBJECT => "WeakSet constructor iterator method must return an object",
    WEAKSET_CONSTRUCTOR_ITERATOR_NEXT_METHOD_IS_NOT_CALLABLE => "WeakSet constructor iterator next method is not callable",
    WEAKSET_CONSTRUCTOR_ITERATOR_NEXT_RESULT_MUST_BE_AN_OBJECT => "WeakSet constructor iterator next result must be an object",
    WEAKSET_CONSTRUCTOR_REQUIRES_NEW => "WeakSet constructor requires new",
    WEAKSET_METHOD_RECEIVER_DOES_NOT_HAVE_WEAKSETDATA => "WeakSet method receiver does not have [[WeakSetData]]",
    WEAKSET_METHOD_RECEIVER_IS_NOT_AN_OBJECT => "WeakSet method receiver is not an object",
    WEAKSET_VALUE_MUST_BE_AN_OBJECT_OR_UNREGISTERED_SYMBOL => "WeakSet value must be an object or unregistered symbol",
    AGENT_BROADCAST_REQUIRES_SHAREDARRAYBUFFER => "agent.broadcast requires SharedArrayBuffer",
    ARRAY_SPREAD_ITERATOR_METHOD_MUST_RETURN_OBJECT => "array spread iterator method must return object",
    ARRAY_SPREAD_ITERATOR_NEXT_MUST_BE_CALLABLE => "array spread iterator next must be callable",
    ARRAY_SPREAD_ITERATOR_NEXT_RESULT_MUST_BE_OBJECT => "array spread iterator next result must be object",
    ARRAY_SPREAD_VALUE_IS_NOT_ITERABLE => "array spread value is not iterable",
    ASSERT_THROWS_CALLBACK_IS_A_CLASS_CONSTRUCTOR => "assert.throws callback is a class constructor",
    ASSERT_THROWS_EXPECTED_A_THROW => "assert.throws expected a throw",
    ASSERT_THROWS_EXPECTED_AN_ERROR_OBJECT => "assert.throws expected an error object",
    ASSERT_THROWS_RECEIVED_THE_WRONG_ERROR_CONSTRUCTOR => "assert.throws received the wrong error constructor",
    ASSERT_THROWS_REQUIRES_A_FUNCTION_CALLBACK => "assert.throws requires a function callback",
    ASSIGNMENT_TO_CONSTANT_BINDING => "assignment to constant binding",
    AWAIT_USING_DECLARATION_SYMBOL_ASYNCDISPOSE_METHOD_IS_NOT_CALLABLE => "await using declaration [Symbol.asyncDispose] method is not callable",
    AWAIT_USING_DECLARATION_SYMBOL_DISPOSE_METHOD_IS_NOT_CALLABLE => "await using declaration [Symbol.dispose] method is not callable",
    AWAIT_USING_DECLARATION_RESOURCE_HAS_NO_DISPOSAL_METHOD => "await using declaration resource has no disposal method",
    AWAIT_USING_DECLARATION_RESOURCE_IS_NOT_AN_OBJECT => "await using declaration resource is not an object",
    CANNOT_CONVERT_NUMBER_TO_BIGINT => "cannot convert Number to BigInt",
    CANNOT_CONVERT_NON_INTEGER_NUMBER_TO_BIGINT => "cannot convert non-integer Number to BigInt",
    CANNOT_CONVERT_VALUE_TO_BIGINT => "cannot convert value to BigInt",
    CANNOT_GET_FUNCTION_REALM_FROM_A_REVOKED_PROXY => "cannot get function realm from a revoked Proxy",
    CLASS_CONSTRUCTOR_CANNOT_BE_INVOKED_WITHOUT_NEW => "class constructor cannot be invoked without `new`",
    CLASS_EXTENDS_PROTOTYPE_IS_NOT_AN_OBJECT_OR_NULL => "class extends prototype is not an object or null",
    CLASS_EXTENDS_VALUE_IS_NOT_A_CONSTRUCTOR_OR_NULL => "class extends value is not a constructor or null",
    DATESTYLE_AND_TIMESTYLE_MAY_NOT_BE_USED_WITH_EXPLICIT_DATE_TIME_COMPONENTS => "dateStyle and timeStyle may not be used with explicit date-time components",
    DEFERRED_MODULE_IS_NOT_READY_FOR_SYNCHRONOUS_EVALUATION => "deferred module is not ready for synchronous evaluation",
    DERIVED_CONSTRUCTOR_MAY_ONLY_RETURN_OBJECT_OR_UNDEFINED => "derived constructor may only return object or undefined",
    DESTRUCTURING_ITERATOR_METHOD_MUST_RETURN_OBJECT => "destructuring iterator method must return object",
    DESTRUCTURING_ITERATOR_NEXT_MUST_BE_CALLABLE => "destructuring iterator next must be callable",
    DESTRUCTURING_ITERATOR_NEXT_RESULT_MUST_BE_OBJECT => "destructuring iterator next result must be object",
    DESTRUCTURING_VALUE_IS_NOT_ITERABLE => "destructuring value is not iterable",
    DETACHARRAYBUFFER_EXPECTS_AN_ARRAYBUFFER => "detachArrayBuffer expects an ArrayBuffer",
    DETACHARRAYBUFFER_KEY_DOES_NOT_MATCH_THE_ARRAYBUFFER_DETACH_KEY => "detachArrayBuffer key does not match the ArrayBuffer detach key",
    DUPLICATE_REGULAR_EXPRESSION_FLAG => "duplicate regular-expression flag",
    EVAL_DECLARATION_CONFLICTS_WITH_LEXICAL_BINDING => "eval declaration conflicts with lexical binding",
    FAILED_TO_START_TEST262_AGENT => "failed to start Test262 agent",
    FOR_AWAIT_OF_ASYNC_ITERATOR_NEXT_RESULT_MUST_BE_OBJECT => "for-await-of async iterator next result must be object",
    FOR_AWAIT_OF_ASYNC_ITERATOR_RETURN_RESULT_MUST_BE_OBJECT => "for-await-of async iterator return result must be object",
    FOR_AWAIT_OF_ITERATOR_METHOD_MUST_BE_CALLABLE => "for-await-of iterator method must be callable",
    FOR_AWAIT_OF_ITERATOR_METHOD_MUST_RETURN_OBJECT => "for-await-of iterator method must return object",
    FOR_AWAIT_OF_ITERATOR_NEXT_MUST_BE_CALLABLE => "for-await-of iterator next must be callable",
    FOR_AWAIT_OF_ITERATOR_NEXT_RESULT_MUST_BE_OBJECT => "for-await-of iterator next result must be object",
    FOR_AWAIT_OF_ITERATOR_RETURN_MUST_BE_CALLABLE => "for-await-of iterator return must be callable",
    FOR_AWAIT_OF_ITERATOR_RETURN_RESULT_MUST_BE_OBJECT => "for-await-of iterator return result must be object",
    FOR_AWAIT_OF_TARGET_IS_NOT_ITERABLE => "for-await-of target is not iterable",
    FOR_OF_ITERATOR_METHOD_MUST_RETURN_OBJECT => "for-of iterator method must return object",
    FOR_OF_ITERATOR_NEXT_MUST_BE_CALLABLE => "for-of iterator next must be callable",
    FOR_OF_ITERATOR_NEXT_RESULT_MUST_BE_OBJECT => "for-of iterator next result must be object",
    FOR_OF_TARGET_IS_NOT_ITERABLE => "for-of target is not iterable",
    FRACTIONALSECONDDIGITS_MUST_BE_BETWEEN_1_AND_3 => "fractionalSecondDigits must be between 1 and 3",
    GET_INTL_DATETIMEFORMAT_PROTOTYPE_FORMAT_CALLED_ON_A_NON_INTL_DATETIMEFORMAT_OBJECT => "get Intl.DateTimeFormat.prototype.format called on a non-Intl.DateTimeFormat object",
    GLOBAL_DECLARATION_CONFLICTS_WITH_EXISTING_LEXICAL_BINDING => "global declaration conflicts with existing lexical binding",
    GLOBAL_FUNCTION_DECLARATION_IS_NOT_PERMITTED => "global function declaration is not permitted",
    GLOBAL_LEXICAL_DECLARATION_CONFLICTS_WITH_NON_CONFIGURABLE_PROPERTY => "global lexical declaration conflicts with non-configurable property",
    GLOBAL_VARIABLE_DECLARATION_IS_NOT_PERMITTED => "global variable declaration is not permitted",
    INVALID_REGULAR_EXPRESSION_FLAG => "invalid regular-expression flag",
    LEXICAL_BINDING_ACCESSED_BEFORE_INITIALIZATION => "lexical binding accessed before initialization",
    MODULE_BINDING_ACCESSED_BEFORE_INITIALIZATION => "module binding accessed before initialization",
    MODULE_REQUEST_NOT_IN_COMPILED_CATALOG => "module request is not in the compiled host catalog",
    MUST_CALL_SUPER_BEFORE_ACCESSING_THIS => "must call super() before accessing `this`",
    PRIVATE_ACCESSOR_HAS_NO_GETTER => "private accessor has no getter",
    PRIVATE_ELEMENT_ALREADY_INSTALLED_ON_OBJECT => "private element already installed on object",
    PRIVATE_ELEMENT_CANNOT_BE_INSTALLED_ON_NON_EXTENSIBLE_OBJECT => "private element cannot be installed on non-extensible object",
    PRIVATE_ELEMENT_HAS_NO_SETTER => "private element has no setter",
    PRIVATE_ENVIRONMENT_IS_MISSING_ITS_DECLARED_NAME => "private environment is missing its declared name",
    PRIVATE_FIELD_ACCESS_ON_WRONG_OBJECT => "private field access on wrong object",
    REPEAT_COUNT_MUST_BE_NON_NEGATIVE_AND_FINITE => "repeat count must be non-negative and finite",
    RIGHT_HAND_SIDE_OF_IN_IS_NOT_AN_OBJECT => "right-hand side of `in` is not an object",
    RIGHT_HAND_SIDE_OF_PRIVATE_IN_IS_NOT_AN_OBJECT => "right-hand side of private in is not an object",
    SMALLESTUNIT_MUST_BE_SMALLER_THAN_LARGESTUNIT => "smallestUnit must be smaller than largestUnit",
    SUPER_PROPERTY_ACCESS_ON_NULL_BASE => "super property access on null base",
    SUPER_CALLED_TWICE_IN_DERIVED_CONSTRUCTOR => "super() called twice in derived constructor",
    TARGET_IS_NOT_A_CONSTRUCTOR => "target is not a constructor",
    IDENTIFIER_IS_NOT_DEFINED_SUFFIX => " is not defined",
    OBJECT_ENVIRONMENT_BINDING_MISSING => "object environment binding no longer exists",
    USING_DECLARATION_SYMBOL_DISPOSE_METHOD_IS_NOT_CALLABLE => "using declaration [Symbol.dispose] method is not callable",
    USING_DECLARATION_RESOURCE_HAS_NO_SYMBOL_DISPOSE_METHOD => "using declaration resource has no [Symbol.dispose] method",
    USING_DECLARATION_RESOURCE_IS_NOT_AN_OBJECT => "using declaration resource is not an object",
    VALUE_IS_NOT_CALLABLE => "value is not callable",
    YIELD_ITERATOR_HAS_NO_THROW_METHOD => "yield* iterator has no throw method",
    YIELD_ITERATOR_METHOD_MUST_BE_CALLABLE => "yield* iterator method must be callable",
    YIELD_ITERATOR_METHOD_MUST_RETURN_OBJECT => "yield* iterator method must return object",
    YIELD_ITERATOR_RESULT_MUST_BE_OBJECT => "yield* iterator result must be object",
    YIELD_NEXT_METHOD_MUST_BE_CALLABLE => "yield* next method must be callable",
    YIELD_RETURN_METHOD_MUST_BE_CALLABLE => "yield* return method must be callable",
    YIELD_TARGET_IS_NOT_ITERABLE => "yield* target is not iterable",
    YIELD_THROW_METHOD_MUST_BE_CALLABLE => "yield* throw method must be callable",
}

impl RuntimeErrorMessage {
    pub(crate) const fn catalog_text(self) -> Option<&'static str> {
        match self.0 {
            RuntimeErrorMessageValue::Catalog(text) => Some(text),
            RuntimeErrorMessageValue::CollectedSource(..) => None,
        }
    }

    /// The collected slot, only for the pool whose token minted this handle.
    pub(super) fn collected_source_index(self, pool: StringPoolToken) -> Option<PooledStringIndex> {
        match self.0 {
            RuntimeErrorMessageValue::Catalog(_) => None,
            RuntimeErrorMessageValue::CollectedSource(token, index) => {
                (token == pool).then_some(index)
            }
        }
    }
}

/// These owners define all source-dependent compiler-thrown messages. There is
/// no String/&str variant: a caller cannot admit arbitrary uncollected text.
#[derive(Clone, Copy)]
pub(crate) enum SourceRuntimeErrorMessage<'a> {
    Expression(&'a TypedExpr),
    RegExp(&'a StaticRegExpCompilation),
    PreparedScript(&'a PreparedScriptOutcome),
    PreparedFunction(&'a scriptw_ir::PreparedDynamicFunctionOutcome),
    IdentifierWrite(scriptw_ir::IdentifierWriteErrorIr),
}

impl<'a> SourceRuntimeErrorMessage<'a> {
    fn text(self) -> Option<Cow<'a, str>> {
        match self {
            Self::Expression(expression) => match &expression.expr {
                ExprIr::RuntimeThrow { message, .. } => Some(Cow::Borrowed(message)),
                ExprIr::AssertSameValue { message, .. } => Some(Cow::Borrowed(message)),
                _ => None,
            },
            Self::RegExp(compilation) => match compilation {
                StaticRegExpCompilation::InvalidSyntax { message } => Some(Cow::Borrowed(message)),
                StaticRegExpCompilation::Program(_) => None,
            },
            Self::PreparedScript(outcome) => match outcome {
                PreparedScriptOutcome::DeferredSyntaxError { message } => {
                    Some(Cow::Borrowed(message))
                }
                PreparedScriptOutcome::Executable(_) => None,
            },
            Self::PreparedFunction(outcome) => match outcome {
                scriptw_ir::PreparedDynamicFunctionOutcome::SyntaxError { message } => {
                    Some(Cow::Borrowed(message))
                }
                scriptw_ir::PreparedDynamicFunctionOutcome::Compiled { .. } => None,
            },
            Self::IdentifierWrite(error) => Some(Cow::Borrowed(error.message())),
        }
    }
}

impl StringPool {
    pub(super) fn intern_source_runtime_error_message(
        &mut self,
        source: SourceRuntimeErrorMessage<'_>,
    ) {
        let Some(text) = source.text() else {
            return;
        };
        self.intern_string(&text);
        let index = self
            .pooled_string_index(&text)
            .expect("interned source diagnostic has a pooled slot");
        self.source_runtime_error_messages
            .insert(text.into_owned(), index);
    }

    /// Validate a source-owned diagnostic once, while the pool is immutable.
    /// Source handles validate diagnostic text membership in this pool;
    /// unlike static catalog constants they are not portable between pools.
    pub(crate) fn source_runtime_error_message(
        &self,
        source: SourceRuntimeErrorMessage<'_>,
    ) -> Result<RuntimeErrorMessage, EmitError> {
        let text = source.text().ok_or_else(|| {
            EmitError::unsupported("runtime error source does not carry an error message")
        })?;
        let index = self
            .source_runtime_error_messages
            .get(text.as_ref())
            .copied()
            .ok_or_else(|| {
                EmitError::unsupported(format!(
                    "runtime error source message was not collected in this module: `{text}`"
                ))
            })?;
        Ok(RuntimeErrorMessage(
            RuntimeErrorMessageValue::CollectedSource(self.token, index),
        ))
    }

    pub(super) fn intern_runtime_error_catalog(&mut self) {
        for message in RuntimeErrorMessage::CATALOG {
            // CATALOG is generated solely from the literal rows above.
            if let RuntimeErrorMessageValue::Catalog(text) = message.0 {
                self.intern_string(text);
            }
        }
    }

    /// Intern only runtime error messages reachable from `compiled` builtins.
    /// Full runtimes (`compiled.len() == all_functions().len()`) intern the
    /// complete catalog identically so `R.wasm` stays byte-identical.
    pub(super) fn intern_runtime_error_catalog_filtered(
        &mut self,
        compiled: &[scriptw_ir::StandardBuiltinId],
    ) {
        use scriptw_ir::StandardBuiltinId;
        if compiled.len() == StandardBuiltinId::all_functions().len() {
            self.intern_runtime_error_catalog();
            return;
        }
        let has_prefix = |prefix: &str| compiled.iter().any(|b| b.debug_name().starts_with(prefix));
        let has_id = |id: StandardBuiltinId| compiled.contains(&id);
        let has_temporal = has_prefix("Temporal");
        let has_intl = has_prefix("Intl");
        let has_regexp = has_id(StandardBuiltinId::RegExpConstructor);
        let has_date = has_id(StandardBuiltinId::DateConstructor);
        let has_promise = has_id(StandardBuiltinId::PromiseConstructor);
        let has_typed_array = has_id(StandardBuiltinId::TypedArrayConstructor)
            || has_id(StandardBuiltinId::Uint8ArrayConstructor);
        let has_array_buffer = has_id(StandardBuiltinId::ArrayBufferConstructor) || has_typed_array;
        let has_sab = has_id(StandardBuiltinId::SharedArrayBufferConstructor);
        let has_atomics = has_prefix("Atomics.");
        let has_dataview = has_id(StandardBuiltinId::DataViewConstructor);
        let has_bigint = has_id(StandardBuiltinId::BigIntConstructor);
        let has_map = has_id(StandardBuiltinId::MapConstructor);
        let has_set = has_id(StandardBuiltinId::SetConstructor);
        let has_weak = has_id(StandardBuiltinId::WeakMapConstructor)
            || has_id(StandardBuiltinId::WeakSetConstructor)
            || has_id(StandardBuiltinId::WeakRefConstructor)
            || has_id(StandardBuiltinId::FinalizationRegistryConstructor);
        let has_proxy = has_id(StandardBuiltinId::ProxyConstructor);
        let has_reflect = compiled.iter().any(|b| {
            b.debug_name().starts_with("Reflect.") && *b != StandardBuiltinId::ReflectDefineProperty
        });
        let has_disposable = has_id(StandardBuiltinId::DisposableStackConstructor)
            || has_id(StandardBuiltinId::AsyncDisposableStackConstructor);
        let has_shadow_realm = has_id(StandardBuiltinId::ShadowRealmConstructor);
        let has_streams = has_id(StandardBuiltinId::ReadableStreamConstructor)
            || has_id(StandardBuiltinId::AbortControllerConstructor)
            || has_id(StandardBuiltinId::EventTargetConstructor);
        let has_iterator = compiled.iter().any(|b| {
            let name = b.debug_name();
            name.starts_with("Iterator.") || name.starts_with("Iterator ")
        });
        let has_generator = has_prefix("Generator") || has_prefix("AsyncGenerator");
        let has_json =
            has_id(StandardBuiltinId::JsonParse) || has_id(StandardBuiltinId::JsonStringify);
        let has_math = has_prefix("Math.");
        let has_text_decoder = has_id(StandardBuiltinId::TextDecoderConstructor);
        let has_text_encoder = has_id(StandardBuiltinId::TextEncoderConstructor);
        let has_number = has_id(StandardBuiltinId::NumberConstructor);
        let has_boolean = has_id(StandardBuiltinId::BooleanConstructor);
        let has_symbol = has_id(StandardBuiltinId::SymbolConstructor);
        let has_array_from_async = has_id(StandardBuiltinId::ArrayFromAsync);
        let has_string_normalize = has_id(StandardBuiltinId::StringPrototypeNormalize);
        let has_uint8_codec = has_id(StandardBuiltinId::Uint8ArrayFromBase64)
            || has_id(StandardBuiltinId::Uint8ArrayFromHex)
            || has_id(StandardBuiltinId::Uint8ArrayPrototypeToBase64)
            || has_id(StandardBuiltinId::Uint8ArrayPrototypeToHex)
            || has_id(StandardBuiltinId::Uint8ArrayPrototypeSetFromBase64)
            || has_id(StandardBuiltinId::Uint8ArrayPrototypeSetFromHex);
        let has_uri = has_id(StandardBuiltinId::EncodeUri)
            || has_id(StandardBuiltinId::DecodeUri)
            || has_id(StandardBuiltinId::EncodeUriComponent)
            || has_id(StandardBuiltinId::DecodeUriComponent);

        let uses_define_properties =
            crate::builtin_pruning::uses_object_define_properties(compiled);
        let compiled_names: std::collections::BTreeSet<&str> =
            compiled.iter().map(|b| b.debug_name()).collect();
        let method_absent = |text: &str, prefix: &str| -> bool {
            let Some(rest) = text.strip_prefix(prefix) else {
                return false;
            };
            let Some(method) = rest
                .split_whitespace()
                .next()
                .map(|m| m.trim_end_matches(':'))
            else {
                return false;
            };
            if method.is_empty()
                || !method
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            {
                return false;
            }
            let full = format!("{prefix}{method}");
            !compiled_names.contains(full.as_str())
        };

        for message in RuntimeErrorMessage::CATALOG {
            let RuntimeErrorMessageValue::Catalog(text) = message.0 else {
                continue;
            };
            let skip = (!has_temporal && text.contains("Temporal"))
                || (!has_intl
                    && (text.contains("Intl.")
                        || text.contains("RelativeTimeFormat")
                        || text.contains("DateTimeFormat")
                        || text.contains("NumberFormat")
                        || text.contains("PluralRules")
                        || text.contains("ListFormat")
                        || text.contains("Collator")
                        || text.contains("Segmenter")
                        || text.contains("DisplayNames")
                        || text.contains("DurationFormat")
                        || text == "Invalid duration unit style sequence"
                        || text == "Invalid fractional duration display"
                        || text == "Invalid language tag"
                        || text == "Currency style requires a currency option"
                        || text == "FractionalSecondDigits must be between 1 and 3"))
                || (!has_intl
                    && !has_temporal
                    && text.starts_with("Invalid ")
                    && text.ends_with(" option"))
                || (!has_regexp
                    && (text.starts_with("RegExp")
                        || text.starts_with("Invalid RegExp")
                        || text.starts_with("Invalid regular expression")
                        || text.starts_with("invalid regular-expression")
                        || text.starts_with("duplicate regular-expression")))
                || (!has_proxy
                    && (text.starts_with("Proxy ") || text.starts_with("Constructor Proxy")))
                || (!has_atomics
                    && !has_sab
                    && (text.contains("Atomics") || text.contains("SharedArrayBuffer")))
                || (!has_dataview
                    && text.contains("DataView")
                    && (!has_typed_array
                        || (text != "DataView backing buffer is immutable"
                            && text != "DataView constructor requires ArrayBuffer")))
                || (!has_typed_array
                    && (text.starts_with("TypedArray.")
                        || text.starts_with("TypedArray ")
                        || text.starts_with("%TypedArray%")
                        || text.starts_with("Uint8Array")))
                || (!has_uint8_codec
                    && (text.contains("fromBase64")
                        || text.contains("toBase64")
                        || text.contains("fromHex")
                        || text.contains("toHex")
                        || text == "Invalid base64 string"
                        || text == "Invalid hexadecimal digit"
                        || text == "Base64 output is too large"))
                || (!has_array_buffer && text.starts_with("ArrayBuffer"))
                || (has_array_buffer
                    && ((text.starts_with("ArrayBuffer resize ")
                        && !has_id(StandardBuiltinId::ArrayBufferPrototypeResize))
                        || (text.starts_with("ArrayBuffer slice ")
                            && !has_id(StandardBuiltinId::ArrayBufferPrototypeSlice)
                            && !has_id(StandardBuiltinId::ArrayBufferPrototypeSliceToImmutable))
                        || (text.starts_with("ArrayBuffer transfer ")
                            && !has_id(StandardBuiltinId::ArrayBufferPrototypeTransfer)
                            && !has_id(
                                StandardBuiltinId::ArrayBufferPrototypeTransferToFixedLength,
                            )
                            && !has_id(
                                StandardBuiltinId::ArrayBufferPrototypeTransferToImmutable,
                            ))))
                || (!has_disposable
                    && (text.contains("DisposableStack")
                        || text.starts_with("using declaration")
                        || text.starts_with("await using declaration")))
                || (!has_shadow_realm && text.contains("ShadowRealm"))
                || (!has_streams
                    && (text.contains("ReadableStream")
                        || text.contains("ReadableByteStreamController")
                        || text.starts_with("AbortController")
                        || text.starts_with("AbortSignal")
                        || text.starts_with("EventTarget")
                        || text.starts_with("DOMException")
                        || text.starts_with("Stream ")
                        || text.starts_with("Only byte ReadableStream")
                        || text.starts_with("BYOB and auto-allocated")
                        || text.starts_with("A byte stream")
                        || text.starts_with("Byte stream ")
                        || text.starts_with("Web platform ")
                        || text.starts_with("Incompatible Web platform")
                        || text == "Illegal constructor"
                        || text.starts_with("Required Web platform")
                        || text.starts_with("Event listener")
                        || text.starts_with("Listener signal")
                        || text.starts_with("Argument must be an Event")
                        || text.starts_with("Event is already being dispatched")))
                || (!has_weak
                    && (text.contains("WeakMap")
                        || text.contains("WeakSet")
                        || text.contains("WeakRef")
                        || text.contains("FinalizationRegistry")))
                || (!has_promise
                    && (text.starts_with("Promise") || text.starts_with("for-await-of")))
                || (!has_date && (text.starts_with("Date.") || text.starts_with("Date ")))
                || (!has_bigint && (text.starts_with("BigInt.") || text.starts_with("BigInt ")))
                || (!has_map && (text.starts_with("Map.") || text.starts_with("Map ")))
                || (!has_set
                    && (text.starts_with("Set.")
                        || text.starts_with("Set constructor ")
                        || text.starts_with("Set-like ")))
                || (!has_reflect
                    && text.starts_with("Reflect.")
                    && !text.starts_with("Reflect.defineProperty")
                    && !text.starts_with("Reflect.ownKeys"))
                || (!has_iterator
                    && (text.starts_with("Iterator.")
                        || (text.starts_with("Iterator ")
                            && !(has_id(StandardBuiltinId::IteratorConstructor)
                                && text == "Iterator constructor cannot be called"))
                        || text.starts_with("AsyncIterator")))
                || (!has_generator
                    && (text.starts_with("Generator")
                        || text.starts_with("AsyncGenerator")
                        || (text.starts_with("yield* ")
                            && !(has_promise && text == "yield* iterator result must be object"))))
                || (!has_uri && text.starts_with("URI "))
                || (!has_json && (text.starts_with("JSON.") || text.starts_with("Invalid JSON.")))
                || (!has_math && text.starts_with("Math."))
                || (!has_text_decoder && text.starts_with("TextDecoder"))
                || (!has_text_encoder && text.starts_with("TextEncoder"))
                || (!has_number && text.starts_with("Number."))
                || (!has_boolean && text.starts_with("Boolean."))
                || (!has_symbol && text.starts_with("Symbol."))
                || (!has_array_from_async && text.starts_with("Array.fromAsync"))
                || (!has_string_normalize && text.starts_with("String.prototype.normalize"))
                || method_absent(text, "Array.prototype.")
                || method_absent(text, "TypedArray.prototype.")
                // Object.create and Object.defineProperties share the
                // descriptor check even if Object.defineProperty is absent.
                || (method_absent(text, "Object.")
                    && !(uses_define_properties
                        && *message == RuntimeErrorMessage::OBJECT_DEFINEPROPERTY_ATTRIBUTES_MUST_BE_OBJECT))
                || method_absent(text, "String.prototype.")
                || method_absent(
                    text.strip_prefix("First argument to ").unwrap_or(text),
                    "String.prototype.",
                )
                || method_absent(text, "Function.prototype.")
                || (text.starts_with("Array.from ") && !has_id(StandardBuiltinId::ArrayFrom))
                || (text.starts_with("Array.of ") && !has_id(StandardBuiltinId::ArrayOf))
                || (text.starts_with("TypedArray.from ")
                    && !has_id(StandardBuiltinId::TypedArrayFrom)
                    && !(has_typed_array
                        && text == "TypedArray.from iterator next must be callable"));
            if !skip {
                self.intern_string(text);
            }
        }
    }
}

/// The option spelling and its compiler-authored failure share one closed row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IntlErrorOption {
    Calendar,
    CaseFirst,
    CompactDisplay,
    CurrencyDisplay,
    CurrencySign,
    DateStyle,
    Day,
    DayPeriod,
    Days,
    DaysDisplay,
    Era,
    Fallback,
    FormatMatcher,
    FractionalDigits,
    FractionalSecondDigits,
    Granularity,
    Hour,
    HourCycle,
    Hours,
    HoursDisplay,
    LanguageDisplay,
    LocaleMatcher,
    MaximumFractionDigits,
    MaximumSignificantDigits,
    Microseconds,
    MicrosecondsDisplay,
    Milliseconds,
    MillisecondsDisplay,
    MinimumFractionDigits,
    MinimumIntegerDigits,
    MinimumSignificantDigits,
    Minute,
    Minutes,
    MinutesDisplay,
    Month,
    Months,
    MonthsDisplay,
    Nanoseconds,
    NanosecondsDisplay,
    Notation,
    NumberingSystem,
    Numeric,
    RoundingIncrement,
    RoundingMode,
    RoundingPriority,
    Second,
    Seconds,
    SecondsDisplay,
    Sensitivity,
    SignDisplay,
    Style,
    TimeStyle,
    TimeZoneName,
    TrailingZeroDisplay,
    Type,
    UnitDisplay,
    Usage,
    Weekday,
    Weeks,
    WeeksDisplay,
    Year,
    Years,
    YearsDisplay,
}
impl IntlErrorOption {
    pub(crate) const fn property(self) -> &'static str {
        match self {
            Self::Calendar => "calendar",
            Self::CaseFirst => "caseFirst",
            Self::CompactDisplay => "compactDisplay",
            Self::CurrencyDisplay => "currencyDisplay",
            Self::CurrencySign => "currencySign",
            Self::DateStyle => "dateStyle",
            Self::Day => "day",
            Self::DayPeriod => "dayPeriod",
            Self::Days => "days",
            Self::DaysDisplay => "daysDisplay",
            Self::Era => "era",
            Self::Fallback => "fallback",
            Self::FormatMatcher => "formatMatcher",
            Self::FractionalDigits => "fractionalDigits",
            Self::FractionalSecondDigits => "fractionalSecondDigits",
            Self::Granularity => "granularity",
            Self::Hour => "hour",
            Self::HourCycle => "hourCycle",
            Self::Hours => "hours",
            Self::HoursDisplay => "hoursDisplay",
            Self::LanguageDisplay => "languageDisplay",
            Self::LocaleMatcher => "localeMatcher",
            Self::MaximumFractionDigits => "maximumFractionDigits",
            Self::MaximumSignificantDigits => "maximumSignificantDigits",
            Self::Microseconds => "microseconds",
            Self::MicrosecondsDisplay => "microsecondsDisplay",
            Self::Milliseconds => "milliseconds",
            Self::MillisecondsDisplay => "millisecondsDisplay",
            Self::MinimumFractionDigits => "minimumFractionDigits",
            Self::MinimumIntegerDigits => "minimumIntegerDigits",
            Self::MinimumSignificantDigits => "minimumSignificantDigits",
            Self::Minute => "minute",
            Self::Minutes => "minutes",
            Self::MinutesDisplay => "minutesDisplay",
            Self::Month => "month",
            Self::Months => "months",
            Self::MonthsDisplay => "monthsDisplay",
            Self::Nanoseconds => "nanoseconds",
            Self::NanosecondsDisplay => "nanosecondsDisplay",
            Self::Notation => "notation",
            Self::NumberingSystem => "numberingSystem",
            Self::Numeric => "numeric",
            Self::RoundingIncrement => "roundingIncrement",
            Self::RoundingMode => "roundingMode",
            Self::RoundingPriority => "roundingPriority",
            Self::Second => "second",
            Self::Seconds => "seconds",
            Self::SecondsDisplay => "secondsDisplay",
            Self::Sensitivity => "sensitivity",
            Self::SignDisplay => "signDisplay",
            Self::Style => "style",
            Self::TimeStyle => "timeStyle",
            Self::TimeZoneName => "timeZoneName",
            Self::TrailingZeroDisplay => "trailingZeroDisplay",
            Self::Type => "type",
            Self::UnitDisplay => "unitDisplay",
            Self::Usage => "usage",
            Self::Weekday => "weekday",
            Self::Weeks => "weeks",
            Self::WeeksDisplay => "weeksDisplay",
            Self::Year => "year",
            Self::Years => "years",
            Self::YearsDisplay => "yearsDisplay",
        }
    }
    pub(crate) const fn error_message(self) -> RuntimeErrorMessage {
        match self {
            Self::Calendar => RuntimeErrorMessage::INVALID_CALENDAR_OPTION,
            Self::CaseFirst => RuntimeErrorMessage::INVALID_CASEFIRST_OPTION,
            Self::CompactDisplay => RuntimeErrorMessage::INVALID_COMPACTDISPLAY_OPTION,
            Self::CurrencyDisplay => RuntimeErrorMessage::INVALID_CURRENCYDISPLAY_OPTION,
            Self::CurrencySign => RuntimeErrorMessage::INVALID_CURRENCYSIGN_OPTION,
            Self::DateStyle => RuntimeErrorMessage::INVALID_DATESTYLE_OPTION,
            Self::Day => RuntimeErrorMessage::INVALID_DAY_OPTION,
            Self::DayPeriod => RuntimeErrorMessage::INVALID_DAYPERIOD_OPTION,
            Self::Days => RuntimeErrorMessage::INVALID_DAYS_OPTION,
            Self::DaysDisplay => RuntimeErrorMessage::INVALID_DAYSDISPLAY_OPTION,
            Self::Era => RuntimeErrorMessage::INVALID_ERA_OPTION,
            Self::Fallback => RuntimeErrorMessage::INVALID_FALLBACK_OPTION,
            Self::FormatMatcher => RuntimeErrorMessage::INVALID_FORMATMATCHER_OPTION,
            Self::FractionalDigits => RuntimeErrorMessage::INVALID_FRACTIONALDIGITS_OPTION,
            Self::FractionalSecondDigits => {
                RuntimeErrorMessage::FRACTIONALSECONDDIGITS_MUST_BE_BETWEEN_1_AND_3
            }
            Self::Granularity => RuntimeErrorMessage::INVALID_GRANULARITY_OPTION,
            Self::Hour => RuntimeErrorMessage::INVALID_HOUR_OPTION,
            Self::HourCycle => RuntimeErrorMessage::INVALID_HOURCYCLE_OPTION,
            Self::Hours => RuntimeErrorMessage::INVALID_HOURS_OPTION,
            Self::HoursDisplay => RuntimeErrorMessage::INVALID_HOURSDISPLAY_OPTION,
            Self::LanguageDisplay => RuntimeErrorMessage::INVALID_LANGUAGEDISPLAY_OPTION,
            Self::LocaleMatcher => RuntimeErrorMessage::INVALID_LOCALEMATCHER_OPTION,
            Self::MaximumFractionDigits => {
                RuntimeErrorMessage::INVALID_MAXIMUMFRACTIONDIGITS_OPTION
            }
            Self::MaximumSignificantDigits => {
                RuntimeErrorMessage::INVALID_MAXIMUMSIGNIFICANTDIGITS_OPTION
            }
            Self::Microseconds => RuntimeErrorMessage::INVALID_MICROSECONDS_OPTION,
            Self::MicrosecondsDisplay => RuntimeErrorMessage::INVALID_MICROSECONDSDISPLAY_OPTION,
            Self::Milliseconds => RuntimeErrorMessage::INVALID_MILLISECONDS_OPTION,
            Self::MillisecondsDisplay => RuntimeErrorMessage::INVALID_MILLISECONDSDISPLAY_OPTION,
            Self::MinimumFractionDigits => {
                RuntimeErrorMessage::INVALID_MINIMUMFRACTIONDIGITS_OPTION
            }
            Self::MinimumIntegerDigits => RuntimeErrorMessage::INVALID_MINIMUMINTEGERDIGITS_OPTION,
            Self::MinimumSignificantDigits => {
                RuntimeErrorMessage::INVALID_MINIMUMSIGNIFICANTDIGITS_OPTION
            }
            Self::Minute => RuntimeErrorMessage::INVALID_MINUTE_OPTION,
            Self::Minutes => RuntimeErrorMessage::INVALID_MINUTES_OPTION,
            Self::MinutesDisplay => RuntimeErrorMessage::INVALID_MINUTESDISPLAY_OPTION,
            Self::Month => RuntimeErrorMessage::INVALID_MONTH_OPTION,
            Self::Months => RuntimeErrorMessage::INVALID_MONTHS_OPTION,
            Self::MonthsDisplay => RuntimeErrorMessage::INVALID_MONTHSDISPLAY_OPTION,
            Self::Nanoseconds => RuntimeErrorMessage::INVALID_NANOSECONDS_OPTION,
            Self::NanosecondsDisplay => RuntimeErrorMessage::INVALID_NANOSECONDSDISPLAY_OPTION,
            Self::Notation => RuntimeErrorMessage::INVALID_NOTATION_OPTION,
            Self::NumberingSystem => RuntimeErrorMessage::INVALID_NUMBERINGSYSTEM_OPTION,
            Self::Numeric => RuntimeErrorMessage::INVALID_NUMERIC_OPTION,
            Self::RoundingIncrement => RuntimeErrorMessage::INVALID_ROUNDINGINCREMENT_OPTION,
            Self::RoundingMode => RuntimeErrorMessage::INVALID_ROUNDINGMODE_OPTION,
            Self::RoundingPriority => RuntimeErrorMessage::INVALID_ROUNDINGPRIORITY_OPTION,
            Self::Second => RuntimeErrorMessage::INVALID_SECOND_OPTION,
            Self::Seconds => RuntimeErrorMessage::INVALID_SECONDS_OPTION,
            Self::SecondsDisplay => RuntimeErrorMessage::INVALID_SECONDSDISPLAY_OPTION,
            Self::Sensitivity => RuntimeErrorMessage::INVALID_SENSITIVITY_OPTION,
            Self::SignDisplay => RuntimeErrorMessage::INVALID_SIGNDISPLAY_OPTION,
            Self::Style => RuntimeErrorMessage::INVALID_STYLE_OPTION,
            Self::TimeStyle => RuntimeErrorMessage::INVALID_TIMESTYLE_OPTION,
            Self::TimeZoneName => RuntimeErrorMessage::INVALID_TIMEZONENAME_OPTION,
            Self::TrailingZeroDisplay => RuntimeErrorMessage::INVALID_TRAILINGZERODISPLAY_OPTION,
            Self::Type => RuntimeErrorMessage::INVALID_TYPE_OPTION,
            Self::UnitDisplay => RuntimeErrorMessage::INVALID_UNITDISPLAY_OPTION,
            Self::Usage => RuntimeErrorMessage::INVALID_USAGE_OPTION,
            Self::Weekday => RuntimeErrorMessage::INVALID_WEEKDAY_OPTION,
            Self::Weeks => RuntimeErrorMessage::INVALID_WEEKS_OPTION,
            Self::WeeksDisplay => RuntimeErrorMessage::INVALID_WEEKSDISPLAY_OPTION,
            Self::Year => RuntimeErrorMessage::INVALID_YEAR_OPTION,
            Self::Years => RuntimeErrorMessage::INVALID_YEARS_OPTION,
            Self::YearsDisplay => RuntimeErrorMessage::INVALID_YEARSDISPLAY_OPTION,
        }
    }
}
