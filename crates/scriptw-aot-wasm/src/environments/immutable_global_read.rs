//! Resolved immutable global DATA reads need no runtime lookup.
use super::*;
use scriptw_ir::{GlobalBindingPlan, GlobalPropertyInitializerIr};

pub(crate) enum ImmutableGlobalValue {
    Undefined,
    NaN,
    Infinity,
}

impl ImmutableGlobalValue {
    // Bootstrap publishes these exact own DATA initializers before source runs.
    // Their attributes cannot change, and RealmBuilder cannot replace the global
    // object. Global declaration instantiation rejects lexical declarations of
    // restricted global names before publishing any corresponding binding.
    fn new(bindings: &GlobalBindingPlan, name: &str) -> Option<Self> {
        let binding = bindings.get(name)?;
        if binding.initializer.writable() || binding.initializer.configurable() {
            return None;
        }
        match (name, &binding.initializer) {
            ("undefined", GlobalPropertyInitializerIr::Undefined) => Some(Self::Undefined),
            ("NaN", GlobalPropertyInitializerIr::NaN) => Some(Self::NaN),
            ("Infinity", GlobalPropertyInitializerIr::Infinity) => Some(Self::Infinity),
            _ => None,
        }
    }

    pub(crate) fn emit(self, output: &ValueLocals, function: &mut Function) {
        match self {
            Self::Undefined => output.set_undefined(function),
            Self::NaN => {
                output.set_scalar(ScalarValue::NumberBits(f64::NAN.to_bits() as i64), function)
            }
            Self::Infinity => output.set_scalar(
                ScalarValue::NumberBits(f64::INFINITY.to_bits() as i64),
                function,
            ),
        }
    }

    pub(crate) fn emit_packed_eq(
        self,
        destination: &crate::gc_types::EqRefLocal,
        schema: &crate::gc_types::RuntimeSchema,
        function: &mut Function,
    ) {
        match self {
            Self::Undefined => destination.set_undefined(schema, function),
            Self::NaN => {
                let _ = schema
                    .struct_type::<crate::gc_types::BoxedNumber>()
                    .construct(
                        (crate::gc_types::GcOperand::i64(f64::NAN.to_bits() as i64),),
                        function,
                    );
                destination.store(function);
            }
            Self::Infinity => {
                let _ = schema
                    .struct_type::<crate::gc_types::BoxedNumber>()
                    .construct(
                        (crate::gc_types::GcOperand::i64(
                            f64::INFINITY.to_bits() as i64
                        ),),
                        function,
                    );
                destination.store(function);
            }
        }
    }
}

impl FunctionBuilder<'_> {
    pub(crate) fn immutable_global_value(&self, name: &str) -> Option<ImmutableGlobalValue> {
        if !self.has_source_execution_environment() {
            return None;
        }
        ImmutableGlobalValue::new(self.script_global_bindings?, name)
    }

    pub(super) fn emit_immutable_global_read(
        &mut self,
        name: &str,
        output: &ValueLocals,
        function: &mut Function,
    ) -> bool {
        let Some(value) = self.immutable_global_value(name) else {
            return false;
        };
        // GlobalPropertyRead has resolved its binding before calling here.
        value.emit(output, function);
        true
    }
}
