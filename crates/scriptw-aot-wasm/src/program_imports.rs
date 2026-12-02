//! Final producer-P compaction. Structural references seed a reachability
//! walk over the code sink's recorded call, ref.func and global operands.
//! Name maps and declarative lists do not make an otherwise dead body live.
//! Host source-compiler imports carry the compilation profile and stay rooted.
use crate::{
    code_sink::{IndexOperand, IndexSpace},
    emitted_function::ModuleFunctionTable,
    module::EmitError,
};
use std::collections::BTreeSet;
use wasm_encoder::{
    reencode::{self, Reencode},
    Module,
};
use wasmparser::{ElementItems, ElementKind, Payload, TypeRef};
mod body_metadata;
mod index_map;
mod names;
mod reachability;
mod trailing_types;
use index_map::{FunctionIndex, GlobalIndex, IndexMap};

fn user(message: impl Into<String>) -> reencode::Error<String> {
    reencode::Error::UserError(message.into())
}
fn invalid(message: impl std::fmt::Display) -> EmitError {
    EmitError::unsupported(format!(
        "compiler program import compaction failed: {message}"
    ))
}
fn parser() -> wasmparser::Parser {
    let mut parser = wasmparser::Parser::new(0);
    parser.set_features(crate::runtime_artifact::program_validation_features());
    parser
}
/// Only the listed producer metadata has audited index semantics. Profile
/// sites use IR function ids, not physical Wasm indices. Native context and
/// literal rows for stripped code are removed by body_metadata.
fn check_custom(section: &wasmparser::CustomSectionReader<'_>) -> Result<(), String> {
    match section.name() {
        "name" => Ok(()),
        crate::RUNTIME_SOURCE_COMPILATION_PROFILE_CUSTOM_SECTION
        | crate::FOREIGN_MODULES_CUSTOM_SECTION
        | crate::profile::PROFILE_SITES_SECTION => Ok(()),
        crate::native_program_contexts::SECTION_NAME => {
            crate::native_program_contexts::read(section.data())
                .map(|_| ())
                .map_err(str::to_owned)
        }
        crate::program_literal_operands::SECTION_NAME => {
            crate::program_literal_operands::read(section.data())
                .map(|_| ())
                .map_err(str::to_owned)
        }
        unknown => Err(format!("unreviewed compiler P custom section {unknown:?}")),
    }
}
#[derive(Default)]
struct References {
    functions: BTreeSet<u32>,
    globals: BTreeSet<u32>,
}
impl Reencode for References {
    type Error = String;
    /// Body references were taken from the recorded index operands.
    fn parse_code_section(
        &mut self,
        _: &mut wasm_encoder::CodeSection,
        _: wasmparser::CodeSectionReader<'_>,
    ) -> Result<(), reencode::Error<String>> {
        Ok(())
    }
    fn function_index(&mut self, index: u32) -> Result<u32, reencode::Error<String>> {
        self.functions.insert(index);
        Ok(index)
    }
    fn global_index(&mut self, index: u32) -> Result<u32, reencode::Error<String>> {
        self.globals.insert(index);
        Ok(index)
    }
    fn parse_custom_section(
        &mut self,
        _: &mut Module,
        section: wasmparser::CustomSectionReader<'_>,
    ) -> Result<(), reencode::Error<String>> {
        check_custom(&section).map_err(user)
    }
    fn parse_element(
        &mut self,
        elements: &mut wasm_encoder::ElementSection,
        element: wasmparser::Element<'_>,
    ) -> Result<(), reencode::Error<String>> {
        match (&element.kind, &element.items) {
            (ElementKind::Declared, ElementItems::Functions(_)) => Ok(()),
            _ => reencode::utils::parse_element(self, elements, element),
        }
    }
}
/// Whether an unreferenced function import may be dropped. A source-compiler
/// import (`GcHostImport::SOURCE_COMPILERS`) is kept even when no body calls
/// it: `RuntimeSourceCompilationProfile::from_module` reads the P's profile
/// from their presence, and the engine selects its native compiler by them.
fn removable_function_import(import: &wasmparser::Import<'_>) -> bool {
    match import.module {
        crate::RUNTIME_IMPORT_NAMESPACE => true,
        crate::module::HOST_IMPORT_MODULE => !crate::gc_types::GcHostImport::SOURCE_COMPILERS
            .iter()
            .any(|row| row.name() == import.name),
        _ => false,
    }
}
struct Maps {
    functions: IndexMap<FunctionIndex>,
    globals: IndexMap<GlobalIndex>,
    first_defined: u32,
    live_bodies: Vec<bool>,
    body_ordinals: Vec<Option<u32>>,
    live_globals: Vec<bool>,
}
fn is_mutable_null_global(global: &wasmparser::Global<'_>) -> Result<bool, EmitError> {
    if !global.ty.mutable {
        return Ok(false);
    }
    let mut ops = global.init_expr.get_operators_reader();
    let first = ops.read().map_err(invalid)?;
    let second = ops.read().map_err(invalid)?;
    Ok(matches!(first, wasmparser::Operator::RefNull { .. })
        && matches!(second, wasmparser::Operator::End))
}
impl Maps {
    fn collect(bytes: &[u8], refs: &References) -> Result<Self, EmitError> {
        let (mut funcs, mut globals) = (Vec::new(), Vec::new());
        let mut defined_functions = 0u32;
        let mut defined_mutable_null_globals = Vec::new();
        for payload in parser().parse_all(bytes) {
            match payload.map_err(invalid)? {
                Payload::ImportSection(reader) => {
                    for import in reader.into_imports() {
                        let import = import.map_err(invalid)?;
                        let runtime = import.module == crate::RUNTIME_IMPORT_NAMESPACE;
                        match import.ty {
                            TypeRef::Func(_) | TypeRef::FuncExact(_) => {
                                let index = u32::try_from(funcs.len()).map_err(invalid)?;
                                funcs.push(
                                    !removable_function_import(&import)
                                        || refs.functions.contains(&index),
                                );
                            }
                            TypeRef::Global(_) => {
                                let index = u32::try_from(globals.len()).map_err(invalid)?;
                                globals.push(!runtime || refs.globals.contains(&index));
                            }
                            TypeRef::Memory(_) | TypeRef::Table(_) | TypeRef::Tag(_) => {}
                        }
                    }
                }
                Payload::FunctionSection(reader) => defined_functions = reader.count(),
                Payload::GlobalSection(reader) => {
                    for global in reader {
                        let global = global.map_err(invalid)?;
                        defined_mutable_null_globals.push(is_mutable_null_global(&global)?);
                    }
                }
                _ => {}
            }
        }
        let first_defined = u32::try_from(funcs.len()).map_err(invalid)?;
        let keep_bodies = (0..defined_functions)
            .map(|ordinal| refs.functions.contains(&(first_defined + ordinal)))
            .collect::<Vec<_>>();
        let mut next_body = 0u32;
        let body_ordinals = keep_bodies
            .iter()
            .map(|&keep| {
                if keep {
                    let ordinal = next_body;
                    next_body += 1;
                    Some(ordinal)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        let first_defined_global = u32::try_from(globals.len()).map_err(invalid)?;
        let keep_globals = defined_mutable_null_globals
            .iter()
            .enumerate()
            .map(|(ordinal, &mutable_null)| {
                !mutable_null
                    || refs
                        .globals
                        .contains(&(first_defined_global + ordinal as u32))
            })
            .collect::<Vec<_>>();

        Ok(Self {
            first_defined,
            functions: IndexMap::new(&funcs, &keep_bodies).map_err(invalid)?,
            globals: IndexMap::new(&globals, &keep_globals).map_err(invalid)?,
            live_bodies: keep_bodies,
            body_ordinals,
            live_globals: keep_globals,
        })
    }
}
struct Rewrite<'a> {
    maps: &'a Maps,
    bytes: &'a [u8],
    index_operands: &'a [Vec<IndexOperand>],
    seen_bodies: usize,
    /// Final size of each surviving body rewritten so far, in code-section order.
    body_sizes: Vec<usize>,
    /// Per surviving body rewritten so far: the offset of each operand whose
    /// encoding became shorter, and by how many bytes.
    removed: Vec<Vec<(u32, u32)>>,
    body: Vec<u8>,
    hints: Vec<crate::branch_hints::BodySites>,
}
impl Rewrite<'_> {
    /// `raw` (one body as emitted) with each index operand renumbered.
    fn rewrite_body(&mut self, raw: &[u8], operands: &[IndexOperand]) -> Result<(), String> {
        self.body.clear();
        let mut removed = Vec::new();
        let mut copied = 0;
        for operand in operands {
            let at = operand.offset() as usize;
            if at < copied || at >= raw.len() {
                return Err("index operands are not in body order".into());
            }
            let mut reader = wasmparser::BinaryReader::new(&raw[at..], 0);
            let encoded = reader.read_var_u32().map_err(|error| error.to_string())?;
            if encoded != operand.index() {
                return Err(format!(
                    "recorded index operand {} does not match the body's {encoded}",
                    operand.index()
                ));
            }
            let index = match operand.space() {
                IndexSpace::Function => self.maps.functions.require(FunctionIndex(encoded))?.0,
                IndexSpace::Global => self.maps.globals.require(GlobalIndex(encoded))?.0,
            };
            self.body.extend_from_slice(&raw[copied..at]);
            let written = self.body.len();
            wasm_encoder::Encode::encode(&index, &mut self.body);
            let width = reader.current_position();
            let shorter = width - (self.body.len() - written);
            if shorter != 0 {
                removed.push((operand.offset(), shorter as u32));
            }
            copied = at + width;
        }
        self.body.extend_from_slice(&raw[copied..]);
        self.removed.push(removed);
        Ok(())
    }
}
impl Reencode for Rewrite<'_> {
    type Error = String;
    fn parse_function_section(
        &mut self,
        functions: &mut wasm_encoder::FunctionSection,
        reader: wasmparser::FunctionSectionReader<'_>,
    ) -> Result<(), reencode::Error<String>> {
        for (ordinal, ty) in reader.into_iter().enumerate() {
            let ty = ty?;
            let live = self
                .maps
                .live_bodies
                .get(ordinal)
                .ok_or_else(|| user("a function declaration has no reachability entry"))?;
            if *live {
                functions.function(self.type_index(ty)?);
            }
        }
        Ok(())
    }
    fn parse_global_section(
        &mut self,
        globals: &mut wasm_encoder::GlobalSection,
        reader: wasmparser::GlobalSectionReader<'_>,
    ) -> Result<(), reencode::Error<String>> {
        for (ordinal, global) in reader.into_iter().enumerate() {
            let global = global?;
            let live = self
                .maps
                .live_globals
                .get(ordinal)
                .ok_or_else(|| user("a global declaration has no reachability entry"))?;
            if *live {
                self.parse_global(globals, global)?;
            }
        }
        Ok(())
    }
    fn parse_function_body(
        &mut self,
        code: &mut wasm_encoder::CodeSection,
        func: wasmparser::FunctionBody<'_>,
    ) -> Result<(), reencode::Error<String>> {
        let ordinal = self.seen_bodies;
        self.seen_bodies += 1;
        let index_operands = self.index_operands;
        let operands = index_operands
            .get(ordinal)
            .ok_or_else(|| user("a code body has no recorded index operands"))?;
        let bytes = self.bytes;
        let live = self
            .maps
            .live_bodies
            .get(ordinal)
            .ok_or_else(|| user("a code body has no function declaration"))?;
        if *live {
            self.rewrite_body(&bytes[func.range()], operands)
                .map_err(user)?;
            code.raw(&self.body);
            self.body_sizes.push(self.body.len());
        }
        Ok(())
    }
    fn function_index(&mut self, index: u32) -> Result<u32, reencode::Error<String>> {
        self.maps
            .functions
            .require(FunctionIndex(index))
            .map(|i| i.0)
            .map_err(user)
    }
    fn global_index(&mut self, index: u32) -> Result<u32, reencode::Error<String>> {
        self.maps
            .globals
            .require(GlobalIndex(index))
            .map(|i| i.0)
            .map_err(user)
    }
    fn parse_import_section(
        &mut self,
        imports: &mut wasm_encoder::ImportSection,
        reader: wasmparser::ImportSectionReader<'_>,
    ) -> Result<(), reencode::Error<String>> {
        let (mut functions, mut globals) = (0, 0);
        for import in reader.into_imports() {
            let import = import?;
            let keep = match import.ty {
                TypeRef::Func(_) | TypeRef::FuncExact(_) => {
                    let keep = self
                        .maps
                        .functions
                        .get(FunctionIndex(functions))
                        .map_err(user)?
                        .is_some();
                    functions += 1;
                    keep
                }
                TypeRef::Global(_) => {
                    let keep = self
                        .maps
                        .globals
                        .get(GlobalIndex(globals))
                        .map_err(user)?
                        .is_some();
                    globals += 1;
                    keep
                }
                TypeRef::Memory(_) | TypeRef::Table(_) | TypeRef::Tag(_) => true,
            };
            if keep {
                imports.import(import.module, import.name, self.entity_type(import.ty)?);
            }
        }
        Ok(())
    }
    fn parse_element(
        &mut self,
        elements: &mut wasm_encoder::ElementSection,
        element: wasmparser::Element<'_>,
    ) -> Result<(), reencode::Error<String>> {
        if matches!(element.kind, ElementKind::Declared) {
            if let ElementItems::Functions(indices) = element.items {
                let mut kept = Vec::new();
                for index in indices {
                    if let Some(index) = self
                        .maps
                        .functions
                        .get(FunctionIndex(index?))
                        .map_err(user)?
                    {
                        kept.push(index.0);
                    }
                }
                // Keep the segment, even when empty: element indices do not move.
                elements.declared(wasm_encoder::Elements::Functions(kept.into()));
                return Ok(());
            }
        }
        reencode::utils::parse_element(self, elements, element)
    }
    fn parse_custom_section(
        &mut self,
        module: &mut Module,
        section: wasmparser::CustomSectionReader<'_>,
    ) -> Result<(), reencode::Error<String>> {
        if section.name() == crate::branch_hints::SECTION_NAME {
            self.hints = body_metadata::live_hints(self.maps, &section)?;
            return Ok(());
        }
        if self.maps.live_bodies.contains(&false)
            && body_metadata::rewrite(&self.maps.body_ordinals, module, &section)?
        {
            return Ok(());
        }
        check_custom(&section).map_err(user)?;
        reencode::utils::parse_custom_section(self, module, section)
    }
    fn parse_custom_name_subsection(
        &mut self,
        names: &mut wasm_encoder::NameSection,
        name: wasmparser::Name<'_>,
    ) -> Result<(), reencode::Error<String>> {
        names::rewrite(self, names, name)
    }
}

/// The only extraction path also refreshes the source-owned function table.
/// Compiler/native execution facts must consume these exact returned bytes.
pub(crate) fn compact(
    bytes: Vec<u8>,
    table: &mut ModuleFunctionTable,
) -> Result<Vec<u8>, EmitError> {
    let mut references = References::default();
    references
        .parse_core_module(&mut Module::new(), parser(), &bytes)
        .map_err(invalid)?;
    references.include_reachable_bodies(table)?;
    let maps = Maps::collect(&bytes, &references)?;
    let has_dead_bodies = maps.live_bodies.contains(&false);
    if !has_dead_bodies && maps.functions.removed() == 0 && maps.globals.removed() == 0 {
        return table.with_branch_hints(compact_types_and_validate(bytes)?);
    }
    // Before erasing a body, bind hints to their original offsets. Retired
    // hints are omitted, and the final inserter checks each live hint again.
    let bytes = if has_dead_bodies {
        table.with_branch_hints(bytes)?
    } else {
        bytes
    };
    let mut module = Module::new();
    let mut rewrite = Rewrite {
        maps: &maps,
        bytes: &bytes,
        index_operands: table.index_operands(),
        seen_bodies: 0,
        body_sizes: Vec::new(),
        removed: Vec::new(),
        body: Vec::new(),
        hints: Vec::new(),
    };
    rewrite
        .parse_core_module(&mut module, parser(), &bytes)
        .map_err(invalid)?;
    let Rewrite {
        body_sizes,
        removed,
        mut hints,
        ..
    } = rewrite;
    let output = compact_types_and_validate(module.finish())?;
    table.rebind_compacted(&maps.live_bodies, &body_sizes, &removed, |index| {
        maps.functions
            .require(FunctionIndex(index))
            .map(|i| i.0)
            .map_err(invalid)
    })?;
    if has_dead_bodies {
        for body in &mut hints {
            body.compact(removed[body.body() as usize].iter().copied());
        }
        crate::branch_hints::insert(output, &hints)
    } else {
        table.with_branch_hints(output)
    }
}

/// Retire unused signatures in place. Bodies, function indices, and all
/// body-relative metadata keep their original coordinates.
pub(crate) fn compact_types_and_validate(bytes: Vec<u8>) -> Result<Vec<u8>, EmitError> {
    let output = trailing_types::compact(bytes)?;
    wasmparser::Validator::new_with_features(crate::runtime_artifact::program_validation_features())
        .validate_all(&output)
        .map_err(invalid)?;
    Ok(output)
}

#[cfg(test)]
mod tests;
