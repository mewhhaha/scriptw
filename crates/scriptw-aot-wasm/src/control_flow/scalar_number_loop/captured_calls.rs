//! Guarded source calls belong to the surrounding closed Number region.
//! The numeric tree, row projection and publication tail remain the ordinary
//! scalar-loop owners. This module authenticates callable/cell inputs only.
use super::dense_array::{ReadKey, RegionInputSource};
use super::*;
use crate::arguments_protocol::ArgumentsProjectionRead;
use scriptw_ir::{
    CapturedBindingIr, EnvironmentIdentifierOperationIr as EnvOp,
    EnvironmentIdentifierResolutionStart, FunctionIr, ProvenBindingCellOrigin,
};
use std::sync::Arc;

mod source;
pub(crate) use source::CapturedCallSource;
mod roots;
pub(super) use roots::CapturedCallRoots;
mod switch;
use switch::{IndexedMethod, SourceResult};

const MAX_CALLS: usize = 5;
const MAX_CANDIDATES: usize = 4;
const MAX_SLOTS: usize = 32;

enum Target {
    Input(RegionInputSource),
    CapturedArray {
        parent: usize,
        capture: CapturedBindingIr,
        index: u32,
    },
}

struct Case {
    source_id: i64,
    body: Vec<NumberStatement>,
    result: SourceResult,
    captures: Vec<usize>,
}

struct Call {
    target: Target,
    cases: Vec<Case>,
}

#[derive(Clone, Copy)]
enum CallResultRepresentation {
    Number,
    /// Only requested for a result proven to fit its signed or unsigned
    /// 32-bit domain. Signedness is supplied by the consuming expression.
    Bits,
}

enum CallResultLocal {
    Number(F64Local),
    Bits(I32Local),
}

impl CallResultRepresentation {
    fn reserve(self, schema: &RuntimeSchema, function: &mut Function) -> CallResultLocal {
        match self {
            Self::Number => CallResultLocal::Number(schema.reserve_f64_local(function)),
            Self::Bits => CallResultLocal::Bits(schema.reserve_i32_local(function)),
        }
    }

    fn emit_expression(
        self,
        expression: &NumberExpression,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        function: &mut Function,
    ) {
        match self {
            Self::Number => expression.emit(builder, locals, function),
            Self::Bits => expression.emit_uint32(builder, locals, function),
        }
    }
}

impl CallResultLocal {
    fn store(&self, function: &mut Function) {
        match self {
            Self::Number(local) => local.store(function),
            Self::Bits(local) => local.store(function),
        }
    }

    fn load_and_release(self, schema: &RuntimeSchema, function: &mut Function) {
        match self {
            Self::Number(local) => {
                local.load(function);
                schema.release_f64_local(local, function);
            }
            Self::Bits(local) => {
                local.load(function);
                schema.release_i32_local(local, function);
            }
        }
    }
}

enum Slot {
    Temporary,
    Capture {
        binding: CapturedBindingIr,
        written: bool,
    },
}

#[derive(Default)]
pub(super) struct CapturedCalls {
    calls: Vec<Call>,
    slots: Vec<Slot>,
    /// Outer scalar bindings read by the initial argument expressions. The
    /// source compiler resolves the callee's own bindings to slots instead.
    local_reads: BTreeSet<usize>,
    /// Per slot, whether it keeps int32 bits rather than a binary64 Number;
    /// set once by `type_int32_slots` after the whole region is proven.
    int32: Vec<bool>,
    depth: u32,
}

enum Argument {
    Row,
    Number(NumberExpression),
}

#[derive(Clone)]
enum Binding {
    Row,
    Number(usize),
    Array(CapturedBindingIr),
}

struct SourceCompiler<'a, 'b, 'c> {
    proof: &'a mut LoopProof<'b, 'c>,
    source: Arc<CapturedCallSource>,
    call: usize,
    bindings: BTreeMap<String, Binding>,
    /// Each actual argument as passed, before any formal assignment: the
    /// values projected arguments reads observe. Empty without a projection.
    positional: Vec<Binding>,
    captures: Vec<usize>,
    domains: BTreeMap<usize, NumberDomain>,
    depth: usize,
    in_branch: bool,
}

pub(super) fn is_call(value: &TypedExpr) -> bool {
    match &value.expr {
        ExprIr::CallIndirect { .. } => true,
        ExprIr::EnvironmentIdentifier(reference) => {
            matches!(reference.operation, EnvOp::Call { .. })
        }
        _ => false,
    }
}

fn arguments(value: &TypedExpr) -> Option<&[TypedExpr]> {
    match &value.expr {
        ExprIr::CallIndirect {
            args,
            direct_eval: None,
            ..
        } => Some(args),
        ExprIr::EnvironmentIdentifier(reference) => match &reference.operation {
            EnvOp::Call {
                args,
                direct_eval: None,
                ..
            } => Some(args),
            _ => None,
        },
        _ => None,
    }
}

// Actual argument evaluation stays ordered; the first region only substitutes
// private numeric reads/arithmetic and the separately guarded row reference.
fn pure_argument(value: &TypedExpr) -> bool {
    match &value.expr {
        ExprIr::Number(_) | ExprIr::Identifier(_) => true,
        ExprIr::UnaryPlus { expr } | ExprIr::UnaryMinusNumeric { expr } => pure_argument(expr),
        ExprIr::BinaryNumber { lhs, rhs, .. }
        | ExprIr::CoerciveBinaryNumber { lhs, rhs, .. }
        | ExprIr::CoerciveAdd { lhs, rhs }
        | ExprIr::BitwiseNumeric { lhs, rhs, .. } => pure_argument(lhs) && pure_argument(rhs),
        _ => false,
    }
}

pub(super) fn row_argument(value: &TypedExpr) -> Option<PropertyReadView<'_>> {
    let mut reads = arguments(value)?
        .iter()
        .filter_map(PropertyReadView::of)
        .filter(|read| matches!(read.key, ReadKey::Computed(_)));
    let read = reads.next()?;
    if reads.next().is_some() {
        return None;
    }
    Some(read)
}

fn input_for_reference(
    builder: &FunctionBuilder<'_>,
    reference: &scriptw_ir::EnvironmentIdentifierIr,
) -> Option<RegionInputSource> {
    let EnvironmentIdentifierResolutionStart::Cell(proof) = reference.resolution_start() else {
        return None;
    };
    if !matches!(proof.origin(), ProvenBindingCellOrigin::Captured { .. }) {
        return None;
    }
    builder.module_cell_storage(&proof, &reference.name).ok()?;
    Some(RegionInputSource::Cell(proof))
}

pub(super) fn compile(
    proof: &mut LoopProof<'_, '_>,
    value: &TypedExpr,
    depth: usize,
) -> Option<NumberExpression> {
    let (target, hints, arguments) = match &value.expr {
        ExprIr::EnvironmentIdentifier(reference) => {
            let EnvOp::Call {
                args,
                direct_eval: None,
                callee_targets,
            } = &reference.operation
            else {
                return None;
            };
            (
                input_for_reference(proof.builder, reference)?,
                callee_targets,
                args,
            )
        }
        ExprIr::CallIndirect {
            callee,
            this_arg: None,
            args,
            direct_eval: None,
            ..
        } => (
            RegionInputSource::of(proof.builder, callee)?,
            &callee.function_targets,
            args,
        ),
        _ => return None,
    };
    let mut values = Vec::new();
    for argument in arguments {
        if matches!(&proof.invariant, Some(RegionInvariant::ArrayReads(array)) if array.is_row(proof.builder, argument))
        {
            values.push(Argument::Row);
        } else {
            if !pure_argument(argument) {
                return None;
            }
            let mut value = proof.expression(argument, depth)?;
            value.visit_mut(&mut |expression| {
                if let NumberExpression::Binding(index) = expression {
                    proof.calls.local_reads.insert(*index);
                }
            });
            values.push(Argument::Number(value));
        }
    }
    let candidates = candidates(proof.builder, values.len(), hints.known_targets())?;
    let call = compile_site(proof, Target::Input(target), &values, candidates, 1, depth)?;
    Some(NumberExpression::Call(
        call,
        proof.calls.result_domain(call),
    ))
}

fn candidates(
    builder: &FunctionBuilder<'_>,
    arity: usize,
    hints: &BTreeSet<FunctionId>,
) -> Option<Vec<Arc<CapturedCallSource>>> {
    let sources: Vec<_> = builder
        .functions
        .metas()
        .iter()
        .filter_map(|(id, meta)| {
            if !hints.is_empty() && !hints.contains(id) {
                return None;
            }
            meta.captured_call
                .as_ref()
                .filter(|source| source.function.params.len() == arity)
                .cloned()
        })
        .collect();
    if sources.is_empty() || sources.len() > MAX_CANDIDATES {
        return None;
    }
    Some(sources)
}

fn compile_site(
    proof: &mut LoopProof<'_, '_>,
    target: Target,
    arguments: &[Argument],
    sources: Vec<Arc<CapturedCallSource>>,
    nesting: u32,
    depth: usize,
) -> Option<usize> {
    if proof.calls.calls.len() == MAX_CALLS || nesting > 2 {
        return None;
    }
    // Forwarding is admitted only for one guarded source; inactive alternative
    // contexts must never authorize preparation of nested callable roots.
    if sources.len() > 1 && sources.iter().any(|source| source.forwarding) {
        return None;
    }
    let call = proof.calls.calls.len();
    proof.calls.calls.push(Call {
        target,
        cases: Vec::new(),
    });
    proof.calls.depth = proof.calls.depth.max(nesting);
    for source in sources {
        if nesting == 2 && source.forwarding {
            return None;
        }
        let source_id = proof
            .builder
            .functions
            .get(&source.function.id)?
            .entry
            .source_id();
        // Every source must be called with exactly its arity, not only one
        // whose `arguments` the proof projects (`positional` answers
        // `arguments.length` with the call's count). This also refuses an
        // extra argument to a source without a projection, which this proof
        // inlined before; such a call takes the ordinary call path.
        if source.function.params.len() != arguments.len() {
            return None;
        }
        let mut compiler = SourceCompiler {
            proof,
            source: source.clone(),
            call,
            bindings: BTreeMap::new(),
            positional: Vec::new(),
            captures: Vec::new(),
            domains: BTreeMap::new(),
            depth,
            in_branch: false,
        };
        let mut body = Vec::new();
        for (parameter, argument) in source.function.params.iter().zip(arguments) {
            let binding = match argument {
                Argument::Row => Binding::Row,
                Argument::Number(value) => {
                    let slot = compiler.temporary()?;
                    compiler.domains.insert(slot, value.intrinsic_domain());
                    body.push(NumberStatement::Initialize(
                        NumberExpression::AssignCallSlot(slot, Box::new(value.clone())),
                    ));
                    Binding::Number(slot)
                }
            };
            if source.arguments.is_some() {
                // A formal assignment rewrites its own slot; the snapshot
                // keeps the passed value in another one.
                let snapshot = match &binding {
                    Binding::Number(slot) => {
                        let copy = compiler.temporary()?;
                        let value = compiler.read_slot(*slot);
                        compiler.domains.insert(copy, value.intrinsic_domain());
                        body.push(NumberStatement::Initialize(
                            NumberExpression::AssignCallSlot(copy, Box::new(value)),
                        ));
                        Binding::Number(copy)
                    }
                    other => other.clone(),
                };
                compiler.positional.push(snapshot);
            }
            compiler.bindings.insert(parameter.name.clone(), binding);
        }
        let (last, statements) = source.function.body.statements.split_last()?;
        for statement in statements {
            compiler.statement(statement, &mut body, true)?;
        }
        let result = match (last, &source.switch) {
            (StatementIr::Return(result), None) => {
                SourceResult::Expression(compiler.expression(result)?)
            }
            (
                StatementIr::Switch {
                    discriminant,
                    cases,
                    ..
                },
                Some(switch),
            ) => SourceResult::Switch(compiler.compile_switch(switch, discriminant, cases)?),
            _ => return None,
        };
        let captures = compiler.captures;
        proof.calls.calls[call].cases.push(Case {
            source_id,
            body,
            result,
            captures,
        });
    }
    Some(call)
}

impl SourceCompiler<'_, '_, '_> {
    /// The passed value an admitted own read with a literal index below the
    /// actual count observes.
    fn projected_argument(&self, value: &TypedExpr) -> Option<&Binding> {
        let index = self.source.arguments.as_ref()?.literal_index(value)?;
        self.positional.get(usize::try_from(index).ok()?)
    }

    fn projected_row(&self, value: &TypedExpr) -> bool {
        matches!(self.projected_argument(value), Some(Binding::Row))
    }

    fn read_slot(&self, slot: usize) -> NumberExpression {
        NumberExpression::CallSlot(
            slot,
            self.domains
                .get(&slot)
                .copied()
                .unwrap_or(NumberDomain::Number),
        )
    }

    fn forget_captures(&mut self) {
        // Different source bindings and callable instances may reach the same
        // physical cell. Only a write's own result establishes its new range.
        for slot in &self.captures {
            self.domains.remove(slot);
        }
    }

    fn visit(&mut self) -> Option<()> {
        self.proof.remaining = self.proof.remaining.checked_sub(1)?;
        Some(())
    }
    fn temporary(&mut self) -> Option<usize> {
        if self.proof.calls.slots.len() == MAX_SLOTS {
            return None;
        }
        let slot = self.proof.calls.slots.len();
        self.proof.calls.slots.push(Slot::Temporary);
        Some(slot)
    }
    fn capture_binding(
        &self,
        reference: &scriptw_ir::EnvironmentIdentifierIr,
    ) -> Option<CapturedBindingIr> {
        let EnvironmentIdentifierResolutionStart::Cell(proof) = reference.resolution_start() else {
            return None;
        };
        let ProvenBindingCellOrigin::Captured { entry_hops } = proof.origin() else {
            return None;
        };
        if proof.owner() != self.source.function.binding_cell_proof_owner()
            || proof.source_name() != reference.name
        {
            return None;
        }
        self.source
            .function
            .captured_bindings
            .iter()
            .find(|binding| {
                binding.name == proof.storage_name()
                    && binding.source_name == reference.name
                    && binding.slot == proof.slot()
                    && binding.hops == entry_hops
            })
            .cloned()
    }
    fn capture(
        &mut self,
        reference: &scriptw_ir::EnvironmentIdentifierIr,
        written: bool,
    ) -> Option<usize> {
        let binding = self.capture_binding(reference)?;
        if let Some(index) = self.captures.iter().copied().find(|index| matches!(&self.proof.calls.slots[*index], Slot::Capture { binding: old, .. } if old == &binding)) {
            let Slot::Capture { written: old, .. } = &mut self.proof.calls.slots[index] else { unreachable!() };
            *old |= written;
            return Some(index);
        }
        if self.proof.calls.slots.len() == MAX_SLOTS {
            return None;
        }
        let index = self.proof.calls.slots.len();
        self.proof
            .calls
            .slots
            .push(Slot::Capture { binding, written });
        self.captures.push(index);
        Some(index)
    }
    fn assign(
        &mut self,
        name: &str,
        value: &TypedExpr,
        declaration: bool,
    ) -> Option<NumberExpression> {
        let expression = self.expression(value)?;
        let slot = match self.bindings.get(name) {
            Some(Binding::Number(index)) => *index,
            Some(_) | None
                if declaration
                    || (!self.in_branch
                        && self
                            .source
                            .function
                            .params
                            .iter()
                            .any(|parameter| parameter.name == name)) =>
            {
                let slot = self.temporary()?;
                self.bindings.insert(name.to_owned(), Binding::Number(slot));
                slot
            }
            _ => return None,
        };
        self.domains.insert(slot, expression.intrinsic_domain());
        Some(NumberExpression::AssignCallSlot(slot, Box::new(expression)))
    }
    fn statement(
        &mut self,
        statement: &StatementIr,
        out: &mut Vec<NumberStatement>,
        declarations: bool,
    ) -> Option<()> {
        self.visit()?;
        match statement {
            StatementIr::Empty
            | StatementIr::Expression(TypedExpr {
                expr: ExprIr::String(_),
                ..
            }) => {}
            StatementIr::Expression(value) => {
                out.push(NumberStatement::Expression(self.expression(value)?))
            }
            StatementIr::Var(values) if declarations => {
                for value in values {
                    let init = value.init.as_ref()?;
                    if self.projected_row(init) {
                        self.bindings.insert(value.name.clone(), Binding::Row);
                        continue;
                    }
                    if let ExprIr::Identifier(other) = &init.expr {
                        if let Some(Binding::Row) = self.bindings.get(other) {
                            self.bindings.insert(value.name.clone(), Binding::Row);
                            continue;
                        }
                    }
                    out.push(NumberStatement::Initialize(self.assign(
                        &value.name,
                        init,
                        true,
                    )?));
                }
            }
            StatementIr::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let test = self.predicate(condition)?;
                let mut consequent = Vec::new();
                let mut alternate = Vec::new();
                let before = self.domains.clone();
                let previous = self.in_branch;
                self.in_branch = true;
                self.statement(then_branch, &mut consequent, false)?;
                let then_domains = std::mem::replace(&mut self.domains, before);
                if let Some(branch) = else_branch {
                    self.statement(branch, &mut alternate, false)?;
                }
                self.domains = then_domains
                    .into_iter()
                    .map(|(slot, domain)| {
                        let other = self
                            .domains
                            .get(&slot)
                            .copied()
                            .unwrap_or(NumberDomain::Number);
                        (slot, domain.join(other))
                    })
                    .collect();
                self.in_branch = previous;
                out.push(NumberStatement::If {
                    test,
                    consequent,
                    alternate,
                });
            }
            StatementIr::Block(block) if block.lexical_environment.is_none() => {
                for statement in &block.statements {
                    self.statement(statement, out, declarations)?;
                }
            }
            _ => return None,
        }
        Some(())
    }
    fn predicate(&mut self, value: &TypedExpr) -> Option<NumberPredicate> {
        Some(match &value.expr {
            ExprIr::Boolean(value) => NumberPredicate::Boolean(*value),
            ExprIr::LogicalNot { expr } => NumberPredicate::Not(Box::new(self.predicate(expr)?)),
            ExprIr::CompareNumber { op, lhs, rhs } | ExprIr::CompareValue { op, lhs, rhs } => {
                NumberPredicate::Compare(*op, self.expression(lhs)?, self.expression(rhs)?)
            }
            _ => NumberPredicate::Truthy(self.expression(value)?),
        })
    }
    fn expression(&mut self, value: &TypedExpr) -> Option<NumberExpression> {
        self.visit()?;
        if let Some(projection) = &self.source.arguments {
            if let Some(read) = projection.read(value) {
                if matches!(read, ArgumentsProjectionRead::Length) {
                    return Some(NumberExpression::Constant(
                        (self.positional.len() as f64).to_bits(),
                    ));
                }
                let Binding::Number(slot) = self.projected_argument(value)? else {
                    return None;
                };
                return Some(self.read_slot(*slot));
            }
        }
        if let Some(read) = PropertyReadView::of(value) {
            let row = match &read.target.expr {
                ExprIr::Identifier(target) => {
                    matches!(self.bindings.get(target), Some(Binding::Row))
                }
                _ => self.projected_row(read.target),
            };
            if !row {
                return None;
            }
            let ReadKey::StaticString(name) = read.key else {
                return None;
            };
            let Some(RegionInvariant::ArrayReads(array)) = &mut self.proof.invariant else {
                return None;
            };
            return Some(NumberExpression::CompactPath(
                array.capture_field(self.proof.builder, name)?,
            ));
        }
        Some(match &value.expr {
            ExprIr::Number(bits) => NumberExpression::Constant(*bits),
            ExprIr::Identifier(name) => {
                let Binding::Number(index) = self.bindings.get(name)? else {
                    return None;
                };
                self.read_slot(*index)
            }
            ExprIr::EnvironmentIdentifier(reference) => match &reference.operation {
                EnvOp::Read => {
                    let slot = self.capture(reference, false)?;
                    self.read_slot(slot)
                }
                EnvOp::Assign { value } => {
                    let slot = self.capture(reference, true)?;
                    let value = self.expression(value)?;
                    self.forget_captures();
                    self.domains.insert(slot, value.intrinsic_domain());
                    NumberExpression::AssignCallSlot(slot, Box::new(value))
                }
                _ => return None,
            },
            ExprIr::AssignIdentifier { name, value } => return self.assign(name, value, false),
            ExprIr::CoerciveAdd { lhs, rhs } => NumberExpression::Arithmetic(
                NumberArithmetic::Add,
                Box::new(self.expression(lhs)?),
                Box::new(self.expression(rhs)?),
            ),
            ExprIr::BinaryNumber { op, lhs, rhs }
            | ExprIr::CoerciveBinaryNumber { op, lhs, rhs } => NumberExpression::Arithmetic(
                NumberArithmetic::new(*op)?,
                Box::new(self.expression(lhs)?),
                Box::new(self.expression(rhs)?),
            ),
            ExprIr::BitwiseNumeric { op, lhs, rhs } => NumberExpression::Bitwise(
                *op,
                Box::new(self.expression(lhs)?),
                Box::new(self.expression(rhs)?),
            ),
            ExprIr::UnaryPlus { expr } => return self.expression(expr),
            ExprIr::UnaryMinusNumeric { expr } => {
                NumberExpression::Negate(Box::new(self.expression(expr)?))
            }
            ExprIr::MaterializeBinding { name, value, body } if self.source.forwarding => {
                let ExprIr::EnvironmentIdentifier(reference) = &value.expr else {
                    return None;
                };
                if !matches!(reference.operation, EnvOp::Read) || self.bindings.contains_key(name) {
                    return None;
                }
                self.bindings.insert(
                    name.clone(),
                    Binding::Array(self.capture_binding(reference)?),
                );
                let result = self.expression(body)?;
                self.bindings.remove(name);
                result
            }
            ExprIr::CallIndirect {
                callee,
                args,
                this_arg,
                direct_eval: None,
                ..
            } if self.source.forwarding => {
                if let Some(receiver) = this_arg {
                    if receiver.expr != forwarding_read(callee)?.target.expr {
                        return None;
                    }
                }
                self.forward(callee, args)?
            }
            _ => return None,
        })
    }
    fn forward(&mut self, callee: &TypedExpr, args: &[TypedExpr]) -> Option<NumberExpression> {
        let read = forwarding_read(callee)?;
        let ExprIr::Identifier(name) = &read.target.expr else {
            return None;
        };
        let Binding::Array(binding) = self.bindings.get(name)?.clone() else {
            return None;
        };
        let (index, slots) = if let Some((_, method)) = IndexedMethod::of(callee, args) {
            (None, method.index..=method.index)
        } else {
            let ReadKey::Computed(index) = read.key else {
                return None;
            };
            let mask = switch::index_mask(index)?;
            if mask > 3 || !(mask + 1).is_power_of_two() {
                return None;
            }
            (Some(self.expression(index)?), 0..=mask)
        };
        let mut arguments = Vec::new();
        for argument in args {
            if matches!(&argument.expr, ExprIr::Identifier(name) if matches!(self.bindings.get(name), Some(Binding::Row)))
            {
                arguments.push(Argument::Row);
            } else {
                if !pure_argument(argument) {
                    return None;
                }
                arguments.push(Argument::Number(self.expression(argument)?));
            }
        }
        let sources = candidates(
            self.proof.builder,
            arguments.len(),
            callee.function_targets.known_targets(),
        )?;
        let mut sites = Vec::new();
        for index in slots {
            sites.push(compile_site(
                self.proof,
                Target::CapturedArray {
                    parent: self.call,
                    capture: binding.clone(),
                    index,
                },
                &arguments,
                sources.clone(),
                2,
                self.depth,
            )?);
        }
        self.forget_captures();
        let domain = sites
            .iter()
            .map(|site| self.proof.calls.result_domain(*site))
            .reduce(NumberDomain::join)?;
        Some(match index {
            Some(index) => NumberExpression::SelectCall(Box::new(index), sites, domain),
            None => NumberExpression::Call(sites[0], domain),
        })
    }
}

fn forwarding_read(value: &TypedExpr) -> Option<PropertyReadView<'_>> {
    if let Some(read) = PropertyReadView::of(value) {
        return Some(read);
    }
    let ExprIr::SpecOperation {
        operation: SpecOperationIr::GetV,
        operands,
    } = &value.expr
    else {
        return None;
    };
    let [target, key] = operands.as_slice() else {
        return None;
    };
    Some(PropertyReadView {
        target,
        key: ReadKey::Computed(key),
    })
}

impl CapturedCalls {
    /// A temporary has no source owner. Use an integer register only if all
    /// of its writes are exact on the admitted row path. The pass discovers
    /// dependencies across arguments and inlined forwarding in either order.
    pub(super) fn integer_temporary_ranges(
        &mut self,
        bindings: &[NumberBinding],
    ) -> Vec<Option<IntegerRange>> {
        let mut ranges = vec![None; self.slots.len()];
        loop {
            let mut writes: Vec<Option<Option<IntegerRange>>> = vec![None; self.slots.len()];
            let mut record = |expression: &mut NumberExpression| {
                if let NumberExpression::AssignCallSlot(slot, rhs) = expression {
                    if matches!(self.slots[*slot], Slot::Temporary) && ranges[*slot].is_none() {
                        let new = rhs.projected_range(bindings, &|index| ranges[index]);
                        writes[*slot] = Some(match writes[*slot] {
                            None => new,
                            Some(old) => old.zip(new).map(|(old, new)| old.join(new)),
                        });
                    }
                }
            };
            for case in self.calls.iter_mut().flat_map(|call| &mut call.cases) {
                for statement in &mut case.body {
                    statement.visit_mut(&mut record);
                }
                case.result.visit_mut(&mut record);
            }
            let mut added = false;
            for (range, writes) in ranges.iter_mut().zip(writes) {
                if let Some(Some(proven)) = writes {
                    *range = Some(proven);
                    added = true;
                }
            }
            if !added {
                return ranges;
            }
        }
    }

    /// Types a written captured slot int32 when every write to it in the
    /// region is an int32-domain value (`tick = (tick + 1) & 255`): its
    /// entry value is then admitted only as an exact int32 that is not -0,
    /// so every value the slot holds is an int32 Number. Slots that may
    /// alias at run time copy each other's values, so a slot that may alias
    /// a binary64 slot keeps binary64 too. Reads of an int32 slot then carry
    /// the Signed32 domain their values have.
    pub(super) fn type_int32_slots(&mut self) {
        let mut writes = vec![None; self.slots.len()];
        for case in self.calls.iter_mut().flat_map(|call| &mut call.cases) {
            let mut record = |value: &mut NumberExpression| {
                if let NumberExpression::AssignCallSlot(slot, written) = value {
                    let domain = written.intrinsic_domain();
                    writes[*slot] = Some(match writes[*slot] {
                        None => domain,
                        Some(old) if old == domain => domain,
                        Some(_) => NumberDomain::Number,
                    });
                }
            };
            for statement in &mut case.body {
                statement.visit_mut(&mut record);
            }
            case.result.visit_mut(&mut record);
        }
        let mut int32: Vec<bool> = self
            .slots
            .iter()
            .zip(&writes)
            .map(|(slot, domain)| {
                matches!(slot, Slot::Capture { written: true, .. })
                    && *domain == Some(NumberDomain::Signed32)
            })
            .collect();
        loop {
            let mut changed = false;
            for index in 0..int32.len() {
                if int32[index]
                    && (0..self.slots.len()).any(|other| {
                        other != index
                            && matches!(self.slots[other], Slot::Capture { .. })
                            && !int32[other]
                            && self.may_alias(index, other)
                    })
                {
                    int32[index] = false;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        for case in self.calls.iter_mut().flat_map(|call| &mut call.cases) {
            let mut retype = |value: &mut NumberExpression| {
                if let NumberExpression::CallSlot(slot, domain) = value {
                    if int32[*slot] {
                        *domain = NumberDomain::Signed32;
                    }
                }
            };
            for statement in &mut case.body {
                statement.visit_mut(&mut retype);
            }
            case.result.visit_mut(&mut retype);
        }
        self.int32 = int32;
    }

    pub(super) fn slot_is_int32(&self, index: usize) -> bool {
        self.int32.get(index).copied().unwrap_or(false)
    }

    fn may_alias(&self, left: usize, right: usize) -> bool {
        // Only one source alternative at a call site is authenticated. Its
        // other alternatives retain null roots and cannot observe this write.
        !self.calls.iter().any(|call| {
            let owner = |slot| {
                call.cases
                    .iter()
                    .position(|case| case.captures.contains(&slot))
            };
            matches!((owner(left), owner(right)), (Some(left), Some(right)) if left != right)
        })
    }

    fn result_domain(&self, index: usize) -> NumberDomain {
        self.calls[index]
            .cases
            .iter()
            .map(|case| case.result.intrinsic_domain())
            .reduce(NumberDomain::join)
            .expect("a captured call has at least one authenticated source")
    }

    pub(super) fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }

    pub(super) fn uses_local_target(&self, id: LocalBindingId) -> bool {
        self.calls
            .iter()
            .any(|call| matches!(&call.target, Target::Input(source) if source.is_local(id)))
    }

    pub(super) fn reads_local_binding(&self, index: usize) -> bool {
        self.local_reads.contains(&index)
    }

    pub(super) fn emit_call(
        &self,
        index: usize,
        roots: &CapturedCallRoots,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        function: &mut Function,
    ) {
        self.emit_call_as(
            index,
            roots,
            CallResultRepresentation::Number,
            builder,
            locals,
            function,
        );
    }

    pub(super) fn emit_call_bits(
        &self,
        index: usize,
        roots: &CapturedCallRoots,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        function: &mut Function,
    ) {
        self.emit_call_as(
            index,
            roots,
            CallResultRepresentation::Bits,
            builder,
            locals,
            function,
        );
    }

    fn emit_call_as(
        &self,
        index: usize,
        roots: &CapturedCallRoots,
        representation: CallResultRepresentation,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        function: &mut Function,
    ) {
        if let [case] = self.calls[index].cases.as_slice() {
            // Entry has already authenticated this sole source. Its selected
            // index cannot change inside the closed region.
            NumberStatement::emit_list(&case.body, builder, locals, None, function);
            case.result.emit(representation, builder, locals, function);
            return;
        }
        let schema = builder.runtime_schema();
        let result = representation.reserve(schema, function);
        for (case_index, case) in self.calls[index].cases.iter().enumerate() {
            roots.selected(index, function);
            function.instruction(&Instruction::I32Const(case_index as i32));
            function.instruction(&Instruction::I32Eq);
            builder.open_frame(ControlFrameKind::If, function);
            NumberStatement::emit_list(&case.body, builder, locals, None, function);
            case.result.emit(representation, builder, locals, function);
            result.store(function);
            builder.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        result.load_and_release(schema, function);
    }

    pub(super) fn emit_selection(
        &self,
        sites: &[usize],
        roots: &CapturedCallRoots,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        function: &mut Function,
    ) {
        self.emit_selection_as(
            sites,
            roots,
            CallResultRepresentation::Number,
            builder,
            locals,
            function,
        );
    }

    pub(super) fn emit_selection_bits(
        &self,
        sites: &[usize],
        roots: &CapturedCallRoots,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        function: &mut Function,
    ) {
        self.emit_selection_as(
            sites,
            roots,
            CallResultRepresentation::Bits,
            builder,
            locals,
            function,
        );
    }

    fn emit_selection_as(
        &self,
        sites: &[usize],
        roots: &CapturedCallRoots,
        representation: CallResultRepresentation,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        function: &mut Function,
    ) {
        let s = builder.runtime_schema();
        let index = s.reserve_i32_local(function);
        index.store(function);
        let result = representation.reserve(s, function);
        for (slot, site) in sites.iter().enumerate() {
            index.load(function);
            function.instruction(&Instruction::I32Const(slot as i32));
            function.instruction(&Instruction::I32Eq);
            builder.open_frame(ControlFrameKind::If, function);
            self.emit_call_as(*site, roots, representation, builder, locals, function);
            result.store(function);
            builder.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        result.load_and_release(s, function);
        s.release_i32_local(index, function);
    }
}
