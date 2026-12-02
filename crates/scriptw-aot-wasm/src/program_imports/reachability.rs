//! Reachability in the executable P graph. Ordinary declarations and debug
//! names are not references. Each callback that escapes through a GC object
//! is materialized by ref.func, recorded alongside calls by the code sink.
use super::*;
use crate::emitted_function::FunctionIdentity;

impl References {
    pub(super) fn include_reachable_bodies(
        &mut self,
        table: &ModuleFunctionTable,
    ) -> Result<(), EmitError> {
        let records = table.records();
        let Some(first) = records.first().map(|record| record.wasm_index) else {
            return Ok(());
        };
        // Embedding helpers are exported, and the initializer takes ref.func
        // for every provided ProgramInstance hook. Both edges enter this walk.
        if matches!(&records[0].identity, FunctionIdentity::Main) {
            self.functions.insert(first);
        }
        self.functions.extend(records.iter().filter_map(|record| {
            matches!(&record.identity, FunctionIdentity::ProgramInitialize)
                .then_some(record.wasm_index)
        }));
        let mut pending = self.functions.iter().copied().collect::<Vec<_>>();
        while let Some(index) = pending.pop() {
            let Some(ordinal) = index.checked_sub(first) else {
                continue;
            };
            let operands = table
                .index_operands()
                .get(ordinal as usize)
                .ok_or_else(|| invalid("referenced body outside the function table"))?;
            for operand in operands {
                match operand.space() {
                    IndexSpace::Function => {
                        if self.functions.insert(operand.index()) {
                            pending.push(operand.index());
                        }
                    }
                    IndexSpace::Global => {
                        self.globals.insert(operand.index());
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
