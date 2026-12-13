//! Optional sidecar for the stripped command. Reuse the linker's indices,
//! then measure the actual final bytes, including compacted locals.
use super::compact::scan_operators;
use crate::EmitError;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;
use wasmparser::{ExternalKind, KnownCustom, Name, Parser, Payload, TypeRef};

#[derive(Default)]
pub(super) struct FunctionNames(BTreeMap<u32, String>);

fn error(err: impl std::fmt::Display) -> EmitError {
    EmitError::unsupported(format!("WASI size map: {err}"))
}

impl FunctionNames {
    pub(super) fn insert(&mut self, index: u32, name: String) {
        self.0.insert(index, name);
    }

    pub(super) fn record(
        &mut self,
        bytes: &[u8],
        owner: &str,
        imports: u32,
        first: u32,
    ) -> Result<(), EmitError> {
        for payload in Parser::new(0).parse_all(bytes) {
            let Payload::CustomSection(section) = payload.map_err(error)? else {
                continue;
            };
            let KnownCustom::Name(names) = section.as_known() else {
                continue;
            };
            for subsection in names {
                if let Name::Function(functions) = subsection.map_err(error)? {
                    for function in functions {
                        let f = function.map_err(error)?;
                        if let Some(offset) = f.index.checked_sub(imports) {
                            self.insert(first + offset, format!("{owner}::{}", f.name));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn remap(&mut self, indices: &BTreeMap<u32, u32>) {
        self.0 = std::mem::take(&mut self.0)
            .into_iter()
            .filter_map(|(old, name)| Some((*indices.get(&old)?, name)))
            .collect();
    }

    pub(super) fn write(mut self, bytes: &[u8], path: &Path) -> Result<(), EmitError> {
        let mut report = String::from("kind\tindex\toffset\tbytes\tname\tcalls_or_refs\tdata\n");
        let mut index = 0;
        let mut counted = 0;
        let mut types = Vec::new();
        for payload in Parser::new(0).parse_all(bytes) {
            match payload.map_err(error)? {
                Payload::ImportSection(reader) => {
                    for import in reader.into_imports() {
                        let imp = import.map_err(error)?;
                        if matches!(imp.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
                            writeln!(
                                report,
                                "import\t{index}\t0\t0\t{}.{}\t\t",
                                imp.module, imp.name
                            )
                            .unwrap();
                            index += 1;
                        }
                    }
                }
                Payload::ExportSection(exports) => {
                    for e in exports {
                        let e = e.map_err(error)?;
                        if e.kind == ExternalKind::Func && e.name == "_start" {
                            self.insert(e.index, "_start".into());
                        }
                    }
                }
                Payload::TypeSection(reader) => {
                    let range = reader.range();
                    counted += range.len();
                    writeln!(
                        report,
                        "types\t0\t{}\t{}\ttypes\t\t",
                        range.start,
                        range.len()
                    )
                    .unwrap();
                }
                Payload::FunctionSection(reader) => {
                    for ty in reader {
                        types.push(ty.map_err(error)?);
                    }
                    types.reverse();
                }
                Payload::CodeSectionEntry(body) => {
                    let edges = scan_operators(&body)?;
                    let range = body.range();
                    counted += range.len();
                    let ty = types
                        .pop()
                        .ok_or_else(|| error("missing function signature"))?;
                    let name = self
                        .0
                        .remove(&index)
                        .unwrap_or_else(|| format!("generated::{index}"));
                    writeln!(
                        report,
                        "function\t{index}\t{}\t{}\t{} [type {ty}]\t{:?}\t{:?}",
                        range.start,
                        range.len(),
                        name.escape_default(),
                        edges.funcs,
                        edges.data
                    )
                    .unwrap();
                    index += 1;
                }
                Payload::DataSection(reader) => {
                    for (id, segment) in reader.into_iter().enumerate() {
                        let range = segment.map_err(error)?.range;
                        counted += range.len();
                        writeln!(
                            report,
                            "data\t{id}\t{}\t{}\tsegment\t\t",
                            range.start,
                            range.len()
                        )
                        .unwrap();
                    }
                }
                _ => {}
            }
        }
        writeln!(
            report,
            "other\t0\t0\t{}\tframing and other sections\t\t",
            bytes.len() - counted
        )
        .unwrap();
        std::fs::write(path, report).map_err(error)
    }
}
