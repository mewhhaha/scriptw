//! Pack only after the final operator has been admitted. All non-local
//! instruction bytes (including branch labels and literal sites) are copied.
use super::{leb128_len, Function, IndexOperand, LocalDeclarations};
use crate::native_program_contexts::FunctionContext;
use std::cmp::Reverse;
use wasm_encoder::{Encode, Instruction};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct LocalUse {
    offset: u32,
    local: u32,
}

impl Function {
    pub(super) fn encode_instruction(&mut self, instruction: &Instruction<'_>) {
        match *instruction {
            Instruction::LocalGet(local)
            | Instruction::LocalSet(local)
            | Instruction::LocalTee(local)
                if local as usize >= self.parameters.len() =>
            {
                self.local_uses.push(LocalUse {
                    // Each local operator has a single-byte opcode.
                    offset: u32::try_from(self.body.byte_len() + 1).expect("Wasm body exceeds u32"),
                    local,
                });
            }
            _ => {}
        }
        self.body.instruction(instruction);
    }

    pub(super) fn close_local_layout(&mut self) {
        let base = u32::try_from(self.parameters.len()).expect("parameter count exceeds u32");
        let layout = Layout::new(base, &self.locals, &self.local_uses);
        if let Some(FunctionContext::Program { local, .. }) = &mut self.native_program_context {
            if *local >= base {
                // A program owner is initialized by an emitted set or tee.
                *local = layout.index(*local);
            }
        }
        self.packed = Some(layout);
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Layout {
    base: u32,
    indices: Vec<u32>,
    // Store the coalesced prefix once, including concrete reference types.
    header: wasm_encoder::Function,
    count: u32,
}

impl Layout {
    fn new(base: u32, locals: &LocalDeclarations, uses: &[LocalUse]) -> Self {
        // Grow with referenced indices. A large unused declaration tail need
        // not be expanded to discard it.
        let mut indices = Vec::<u32>::new();
        for site in uses {
            let relative = (site.local - base) as usize;
            if relative >= indices.len() {
                indices.resize(relative + 1, 0);
            }
            indices[relative] += 1;
        }
        let mut live = indices
            .iter()
            .enumerate()
            .filter(|(_, count)| **count != 0)
            .map(|(i, count)| (Reverse(*count), i as u32, locals.type_at(i as u32).unwrap()))
            .collect::<Vec<_>>();
        live.sort_unstable_by_key(|&(frequency, original, _)| (frequency, original));
        let count = u32::try_from(live.len()).unwrap();
        let mut declarations = LocalDeclarations::from_types([]);
        let mut next = u64::from(base);
        let mut remaining = live.as_mut_slice();
        while !remaining.is_empty() {
            let width = leb128_len(next as u32);
            let capacity = (1u64 << (7 * width)) - next;
            let take = capacity.min(remaining.len() as u64) as usize;
            let (bucket, rest) = remaining.split_at_mut(take);
            // The encoder's full ValType order includes reference nullability
            // and heap type. Descending order puts references before scalars.
            bucket.sort_unstable_by_key(|&(_, original, ty)| (Reverse(ty), original));
            for &mut (_, original, ty) in bucket {
                indices[original as usize] = u32::try_from(next).expect("local index overflow");
                declarations.push(ty);
                next += 1;
            }
            remaining = rest;
        }
        Self {
            base,
            indices,
            header: declarations.encode_body(),
            count,
        }
    }

    pub(super) fn count(&self) -> u32 {
        self.count
    }

    fn index(&self, local: u32) -> u32 {
        self.indices[(local - self.base) as usize]
    }

    pub(super) fn encode(
        self,
        raw: Vec<u8>,
        initial_prefix: usize,
        uses: &[LocalUse],
        operands: &mut [IndexOperand],
        branches: &mut [(u32, u32)],
    ) -> wasm_encoder::Function {
        let mut moved = Vec::new();
        let mut cursor = initial_prefix;
        let mut bytes = self.header;
        let mut leb = Vec::new();
        // Each entry anchors a region of verbatim bytes at its new offset.
        moved.push((cursor, bytes.byte_len()));
        for site in uses {
            let new = self.indices[(site.local - self.base) as usize];
            if new == site.local {
                continue;
            }
            let at = site.offset as usize;
            bytes.raw(raw[cursor..at].iter().copied());
            leb.clear();
            new.encode(&mut leb);
            bytes.raw(leb.iter().copied());
            let old_width = leb128_len(site.local) as usize;
            cursor = at + old_width;
            if old_width != leb.len() {
                moved.push((cursor, bytes.byte_len()));
            }
        }
        bytes.raw(raw[cursor..].iter().copied());
        let relocate = |offset: u32| {
            let at = offset as usize;
            let (old, new) = moved[moved.partition_point(|&(old, _)| old <= at) - 1];
            u32::try_from(new + (at - old)).expect("Wasm body exceeds u32")
        };
        for operand in operands {
            operand.offset = relocate(operand.offset);
        }
        for (_, offset) in branches {
            *offset = relocate(*offset);
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasm_encoder::{BlockType, HeapType, RefType, ValType};
    use wasmparser::{BinaryReader, FunctionBody, Operator};

    #[test]
    fn only_referenced_locals_survive_and_parameters_keep_their_indices() {
        let locals = LocalDeclarations::from_types([ValType::I64, ValType::I32, ValType::F32]);
        let mut f = Function::with_parameters(locals, vec![ValType::I32; 2]);
        for instruction in [
            Instruction::LocalGet(1),
            Instruction::LocalSet(3),
            Instruction::LocalGet(3),
            Instruction::Drop,
            Instruction::LocalGet(0),
            Instruction::LocalSet(3),
            Instruction::LocalGet(1),
            Instruction::Drop,
            Instruction::LocalGet(3),
            Instruction::Drop,
            Instruction::End,
        ] {
            f.instruction(&instruction);
        }
        let bytes = f.into_body().into_raw_body();
        let body = FunctionBody::new(BinaryReader::new(&bytes, 0));
        assert_eq!(
            body.get_locals_reader()
                .unwrap()
                .into_iter()
                .collect::<Result<Vec<_>, _>>()
                .unwrap(),
            [(1, wasmparser::ValType::I32)]
        );
        let uses: Vec<_> = body
            .get_operators_reader()
            .unwrap()
            .into_iter()
            .filter_map(|op| match op.unwrap() {
                Operator::LocalGet { local_index } => Some(("get", local_index)),
                Operator::LocalTee { local_index } => Some(("tee", local_index)),
                Operator::LocalSet { local_index } => Some(("set", local_index)),
                _ => None,
            })
            .collect();
        assert_eq!(
            uses,
            [
                ("get", 1),
                ("tee", 2),
                ("get", 0),
                ("set", 2),
                ("get", 1),
                ("get", 2)
            ]
        );
    }

    #[test]
    fn hot_wide_local_displaces_cold_local_with_original_index_breaking_ties() {
        let locals = LocalDeclarations::from_types([ValType::I32; 130]);
        for base in [0, 16384 - 128] {
            let uses: Vec<_> = (0..130)
                .chain([129, 129])
                .map(|relative| LocalUse {
                    offset: 0,
                    local: base + relative,
                })
                .collect();
            let layout = Layout::new(base, &locals, &uses);
            assert_eq!(layout.index(base + 129), base + 127);
            assert_eq!(layout.index(base + 126), base + 126);
            assert_eq!(layout.index(base + 127), base + 128);
            assert_eq!(layout.index(base + 128), base + 129);
        }
    }

    #[test]
    fn both_width_buckets_group_by_exact_reference_type() {
        let reference = |nullable, index| {
            ValType::Ref(RefType {
                nullable,
                heap_type: HeapType::Concrete(index),
            })
        };
        let (a, b, c) = (reference(true, 3), reference(false, 3), reference(true, 4));
        let types = [a, b, c, a, b, c, a, b, c, a, b, c];
        let base = 122;
        let locals = LocalDeclarations::from_types(types);
        let uses: Vec<_> = (base..base + 12)
            .map(|local| LocalUse { offset: 0, local })
            .collect();
        let layout = Layout::new(base, &locals, &uses);
        let mut sorted = [a, b, c];
        sorted.sort_by_key(|ty| Reverse(*ty));
        let expected = wasm_encoder::Function::new((0..6).map(|i| (2, sorted[i % 3])));
        assert_eq!(layout.header, expected);
        for (i, ty) in types.into_iter().enumerate() {
            let packed = (layout.index(base + i as u32) - base) as usize;
            assert_eq!(i / 6, packed / 6);
            assert_eq!(ty, sorted[packed % 6 / 2]);
        }
    }

    #[test]
    fn native_owner_and_literal_metadata_name_the_final_operands() {
        let locals = LocalDeclarations::from_types([ValType::I32; 129]);
        let mut f = Function::new(locals);
        f.instruction(&Instruction::I32Const(100));
        f.instruction(&Instruction::LocalSet(128));
        let schema = crate::native_program_contexts::Schema {
            program_type: 1,
            payload_type: 2,
            payload_field: 0,
        };
        f.bind_native_program_context(schema, 128);
        let count = crate::gc_types::ProgramLiteralCount::for_test(7);
        f.program_literal_count(count);
        f.instruction(&Instruction::Drop);
        f.instruction(&Instruction::End);
        assert_eq!(
            f.native_program_context(),
            Some(FunctionContext::Program {
                schema,
                local: 0,
                ready: 2
            })
        );
        assert_eq!(
            f.literal_operands(),
            &[crate::program_literal_operands::FunctionSite::count(
                2, count
            )]
        );
        let bytes = f.into_body().into_raw_body();
        let body = FunctionBody::new(BinaryReader::new(&bytes, 0));
        let ops = body
            .get_operators_reader()
            .unwrap()
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(matches!(ops[1], Operator::LocalSet { local_index: 0 }));
        assert!(matches!(ops[2], Operator::I32Const { value: 7 }));
    }

    #[test]
    fn branch_and_import_offsets_follow_packed_header_and_local_widths() {
        let locals = LocalDeclarations::from_types((0..130).map(|i| {
            if i % 2 == 0 {
                ValType::I32
            } else {
                ValType::I64
            }
        }));
        let mut f = Function::new(locals);
        f.instruction(&Instruction::LocalGet(128));
        f.unlikely(&Instruction::If(BlockType::Empty));
        f.instruction(&Instruction::Call(300));
        f.instruction(&Instruction::LocalGet(128));
        f.likely(&Instruction::BrIf(0));
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
        let finished = f.finish_named(&"packed offsets");
        let bytes = finished.body.into_raw_body();
        let body = FunctionBody::new(BinaryReader::new(&bytes, 0));
        let mut hints = Vec::new();
        let mut calls = Vec::new();
        for entry in body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
        {
            let (op, offset) = entry.unwrap();
            match op {
                Operator::If { .. } | Operator::BrIf { .. } => {
                    hints.push(crate::branch_hints::FunctionSite::new(
                        offset as u32,
                        matches!(op, Operator::BrIf { .. }),
                    ))
                }
                Operator::Call { function_index } => {
                    calls.push((offset as u32 + 1, function_index))
                }
                Operator::LocalGet { local_index } => assert_eq!(local_index, 0),
                _ => {}
            }
        }
        assert_eq!(hints.len(), 2);
        assert_eq!(finished.branch_hints, hints);
        assert_eq!(calls, [(finished.index_operands[0].offset(), 300)]);
    }
}
