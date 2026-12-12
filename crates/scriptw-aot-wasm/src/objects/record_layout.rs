//! An escaped record may change at any call. Predict the layout from the
//! fields read together, then require identity with the constructor's
//! immutable shape before using a constant slot.
use super::*;
use std::sync::Arc;

// Two common names can easily belong to an unrelated small literal. A
// false prediction would replace its cheap inline probe with a helper call.
const MIN_DISTINCT_FIELDS: usize = 3;

#[derive(Default)]
pub(crate) struct RecordLayouts {
    by_function: BTreeMap<FunctionId, BTreeMap<String, Arc<[String]>>>,
}

fn receiver_name(target: &TypedExpr) -> Option<&str> {
    match &target.expr {
        ExprIr::Identifier(name) => Some(name),
        ExprIr::EnvironmentIdentifier(read) => Some(&read.name),
        _ => None,
    }
}

impl RecordLayouts {
    pub(crate) fn infer(program: &[&FunctionIr]) -> Self {
        let mut layouts = Vec::new();
        let mut by_key: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for function in program {
            let body = &function.body.statements;
            if !(6..=MAX_COMPACT_SHAPE_KEYS as usize).contains(&body.len()) {
                continue;
            }
            let Some(keys) = body
                .iter()
                .map(|stmt| constructor_record::record_assignment(stmt).map(|(key, _)| key))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            if keys.iter().collect::<BTreeSet<_>>().len() != keys.len() {
                continue;
            }
            for key in &keys {
                by_key.entry(key).or_default().push(layouts.len());
            }
            layouts.push(Arc::<[String]>::from_iter(
                keys.into_iter().map(str::to_owned),
            ));
        }
        let mut plans = Self::default();
        if layouts.is_empty() {
            return plans;
        }
        for function in program {
            let mut reads: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            function.visit_static_member_reads(|target, key| {
                if by_key.contains_key(key) {
                    if let Some(name) = receiver_name(target) {
                        reads
                            .entry(name.to_owned())
                            .or_default()
                            .insert(key.to_owned());
                    }
                }
            });
            for (name, keys) in reads {
                if keys.len() < MIN_DISTINCT_FIELDS {
                    continue;
                }
                let mut scores = BTreeMap::new();
                for key in keys {
                    for &index in &by_key[key.as_str()] {
                        *scores.entry(index).or_insert(0usize) += 1;
                    }
                }
                // Require multiple independent signals. Prefer the smaller
                // record if two constructors share a common prefix.
                let best = scores
                    .into_iter()
                    .filter(|(_, hits)| *hits >= MIN_DISTINCT_FIELDS)
                    .max_by_key(|&(index, hits)| (hits, std::cmp::Reverse(layouts[index].len())));
                if let Some((index, _)) = best {
                    plans
                        .by_function
                        .entry(function.id.clone())
                        .or_default()
                        .insert(name, layouts[index].clone());
                }
            }
        }
        plans
    }

    pub(super) fn field(
        &self,
        function: Option<&FunctionId>,
        target: &TypedExpr,
        key: &str,
    ) -> Option<(&[String], u32)> {
        let layout = self
            .by_function
            .get(function?)?
            .get(receiver_name(target)?)?;
        let slot = layout.iter().position(|name| name == key)?;
        Some((layout, slot as u32))
    }
}
