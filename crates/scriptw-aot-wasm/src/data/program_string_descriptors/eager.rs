//! Assign the bounded, publication-time prefix before P code sees any ordinal.
use super::*;
use crate::data::compact_array_recipes::CompactArrayRecipes;

const MAX_LITERAL_UNITS: u32 = 256;
const MAX_EAGER_UNITS: u32 = 32 * 1024;
const MAX_EAGER_SLOTS: u32 = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProgramLiteralCount(u32);

impl ProgramLiteralCount {
    pub(crate) const ZERO: Self = Self(0);

    pub(crate) fn eager_prefix(pool: &StringPool) -> Self {
        Self(pool.eager_program_literal_count())
    }

    pub(crate) fn full_program(pool: &StringPool) -> Result<Self, EmitError> {
        pool.pooled_string_count()
            .checked_sub(pool.compiler_owned.strings)
            .map(Self)
            .ok_or_else(|| EmitError::unsupported("P literals do not retain the runtime prefix"))
    }

    pub(crate) const fn value(self) -> u32 {
        self.0
    }

    #[cfg(test)]
    pub(crate) const fn for_test(value: u32) -> Self {
        Self(value)
    }
}

impl StringPool {
    pub(crate) fn eager_program_literal_count(&self) -> u32 {
        self.eager_program_literals
    }

    pub(in crate::data) fn partition_program_literals<'a>(
        &mut self,
        source_texts: impl Iterator<Item = &'a str> + Clone,
    ) {
        let base = self.compiler_owned.strings;
        // A text shared with an ordinary JS string still belongs to the lazy
        // group. Text-only entries are interned after all code-read candidates.
        let count = (self.pooled_string_count() - base) as usize;
        let mut lengths = vec![None; count];
        for entry in self.refs.program_values() {
            if let Some(slot) = entry.index.ordinal().checked_sub(base) {
                lengths[slot as usize] = Some(entry.code_units.length);
            }
        }
        for slot in std::mem::take(&mut self.recipe_only_literals) {
            lengths[(slot - base) as usize] = None;
        }
        for text in source_texts.clone() {
            if let Some(slot) = self
                .refs
                .get(text)
                .and_then(|r| r.index.ordinal().checked_sub(base))
            {
                lengths[slot as usize] = None;
            }
        }
        let mut remaining = MAX_EAGER_UNITS;
        let mut eager = 0;
        // Preserve first-use order within each half. A large string leaves
        // the budget available for short names collected later.
        let mut ordinals = vec![u32::MAX; count];
        for (index, length) in ordinals.iter_mut().zip(lengths) {
            if let Some(units) = length
                .filter(|n| *n <= MAX_LITERAL_UNITS && *n <= remaining && eager < MAX_EAGER_SLOTS)
            {
                remaining -= units;
                *index = eager;
                eager += 1;
            }
        }
        self.eager_program_literals = eager;
        let mut lazy = eager;
        for index in &mut ordinals {
            if *index == u32::MAX {
                *index = lazy;
                lazy += 1;
            }
        }
        if ordinals.iter().enumerate().any(|(i, &n)| i != n as usize) {
            for entry in self.refs.program_values_mut() {
                if let Some(local) = entry.index.ordinal().checked_sub(base) {
                    entry.index = PooledStringIndex(base + ordinals[local as usize]);
                }
            }
            for index in self.source_runtime_error_messages.values_mut() {
                if let Some(local) = index.ordinal().checked_sub(base) {
                    *index = PooledStringIndex(base + ordinals[local as usize]);
                }
            }
            self.compact_array_recipes.partition(base, &ordinals);
        }
        for text in source_texts {
            self.intern_string(text);
        }
    }
}

/// Pure Array recipes are collected during the IR walk, before literal
/// admission. Their compiler lookup uses the original slots; the passive
/// image carries final P ordinals. All other metadata is encoded after admission.
#[derive(Debug, Default)]
pub(in crate::data) struct ProgramArrayRecipes {
    collected: CompactArrayRecipes,
    relocated: Option<RelocatedRecipes>,
}

#[derive(Debug)]
struct RelocatedRecipes {
    bytes: Vec<u8>,
    original_ordinals: Vec<u32>,
    runtime_count: u32,
}

impl ProgramArrayRecipes {
    pub(in crate::data) fn collect(
        &mut self,
        plan: &CompactArrayPlan<'_>,
        string_index: impl FnMut(&str) -> Result<PooledLiteralOperand, EmitError>,
    ) {
        self.collected.collect(plan, string_index);
    }

    fn partition(&mut self, base: u32, ordinals: &[u32]) {
        let source = self.collected.bytes();
        let stride = COMPACT_ARRAY_RECIPE_ROW_BYTES as usize;
        let mut relocated = None;
        for (i, row) in source.chunks_exact(stride).enumerate() {
            if u32::from_le_bytes(row[0..4].try_into().unwrap())
                == CompactArrayOpcode::String.word()
                && u32::from_le_bytes(row[12..16].try_into().unwrap())
                    == POOLED_LITERAL_PROGRAM_DOMAIN
            {
                let slot = u32::from_le_bytes(row[8..12].try_into().unwrap());
                let new = ordinals[slot as usize];
                if slot != new {
                    let bytes = relocated.get_or_insert_with(|| source.to_vec());
                    let start = i * stride + 8;
                    bytes[start..start + 4].copy_from_slice(&new.to_le_bytes());
                }
            }
        }
        if let Some(bytes) = relocated {
            let mut original_ordinals = vec![0; ordinals.len()];
            for (old, &new) in ordinals.iter().enumerate() {
                original_ordinals[new as usize] = old as u32;
            }
            self.relocated = Some(RelocatedRecipes {
                bytes,
                original_ordinals,
                runtime_count: base,
            });
        }
    }

    pub(in crate::data) fn bytes(&self) -> &[u8] {
        self.relocated.as_ref().map_or_else(
            || self.collected.bytes(),
            |relocated| relocated.bytes.as_slice(),
        )
    }

    pub(in crate::data) fn has_recipes(&self) -> bool {
        self.collected.has_recipes()
    }

    pub(in crate::data) fn find(
        &self,
        plan: &CompactArrayPlan<'_>,
        mut string_index: impl FnMut(&str) -> Result<PooledLiteralOperand, EmitError>,
    ) -> Result<CompactArrayRecipe, EmitError> {
        self.collected.find(plan, |text| {
            let operand = string_index(text)?;
            let Some(relocated) = &self.relocated else {
                return Ok(operand);
            };
            if (operand.word() >> 32) as u32 != POOLED_LITERAL_PROGRAM_DOMAIN {
                return Ok(operand);
            }
            let old = relocated
                .original_ordinals
                .get(operand.word() as u32 as usize)
                .ok_or_else(|| EmitError::unsupported("compact Array literal was not collected"))?;
            let base = relocated.runtime_count;
            PooledLiteralOperand::for_collected(
                PooledStringIndex(base + old),
                base,
                base + relocated.original_ordinals.len() as u32,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eager_partition_relocates_recipe_strings_and_preserves_lazy_only_entries() {
        let mut pool = StringPool::default();
        pool.intern_string("runtime");
        pool.compiler_owned = pool.boundary();
        let large = "x".repeat(MAX_LITERAL_UNITS as usize + 1);
        pool.intern_string(&large);
        let names = ["runtime", "recipe only", "also in code", &large];
        let elements: Vec<_> = names
            .iter()
            .cycle()
            .take(128)
            .map(|name| {
                TypedExpr::from_info(
                    scriptw_ir::ValueInfo::new(scriptw_ir::ValueKind::String),
                    ExprIr::String((*name).to_owned()),
                )
            })
            .collect();
        pool.collect_expr(&TypedExpr::from_info(
            scriptw_ir::ValueInfo::new(scriptw_ir::ValueKind::Dynamic),
            ExprIr::ArrayLiteral(elements.clone()),
        ));
        pool.intern_string("also in code");
        pool.intern_string("function overlap() {}");
        pool.partition_program_literals(
            ["function overlap() {}", "function sourceOnly() {}"].into_iter(),
        );
        let overlap = pool.pooled_string_index("function overlap() {}").unwrap();
        assert!(
            ProgramLiteralIndex::for_pool(&pool, overlap)
                .unwrap()
                .ordinal()
                >= pool.eager_program_literal_count()
        );
        assert!(pool.pooled_string_index("function sourceOnly() {}").is_ok());
        assert_eq!(pool.eager_program_literal_count(), 1);
        assert_eq!(
            pool.pooled_string_index("also in code").unwrap().ordinal(),
            1
        );
        let recipe = pool.compact_array_recipe(&elements).unwrap().unwrap();
        let rows = &pool.program_recipe_bytes()
            [recipe.offset() as usize..(recipe.offset() + recipe.bytes()) as usize];
        for (text, row) in names.iter().cycle().take(128).zip(
            rows.chunks_exact(COMPACT_ARRAY_RECIPE_ROW_BYTES as usize)
                .skip(1),
        ) {
            let expected =
                PooledLiteralOperand::for_pool(&pool, pool.pooled_string_index(text).unwrap())
                    .unwrap();
            assert_eq!(
                u64::from_le_bytes(row[8..16].try_into().unwrap()),
                expected.word()
            );
        }
        let pool = pool.with_packed_program_literals(true);
        assert_eq!(pool.eager_program_literal_count(), 0);
    }
}
