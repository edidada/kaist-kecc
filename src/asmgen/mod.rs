use crate::ir::HasDtype;
use crate::{Translate, asm, ir};
use asm::{DataSize as S, IType as Imm, Instruction as A, Pseudo as P, RType as Op, Register as R};
use core::ops::Deref;
use lang_c::ast;
use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct Asmgen {}

fn unary(out: &mut Vec<A>, instr: Op, rd: R, rs1: R) {
    out.push(A::RType {
        instr,
        rd,
        rs1,
        rs2: None,
    });
}
fn float(dtype: &ir::Dtype) -> bool {
    matches!(dtype, ir::Dtype::Float { .. })
}
fn float_in(out: &mut Vec<A>, dtype: &ir::Dtype, rd: R, rs: R) {
    unary(out, Op::fmv_int_to_float(dtype.clone()), rd, rs);
}
fn float_out(out: &mut Vec<A>, dtype: &ir::Dtype, rd: R, rs: R) {
    unary(out, Op::fmv_float_to_int(dtype.clone()), rd, rs);
}
fn locations(types: impl IntoIterator<Item = ir::Dtype>) -> Vec<Option<R>> {
    let mut integer = 0;
    let mut floating = 0;
    types
        .into_iter()
        .map(|dtype| {
            if float(&dtype) && floating < 8 {
                let result = R::arg(asm::RegisterType::FloatingPoint, floating);
                floating += 1;
                Some(result)
            } else if integer < 8 {
                let result = R::arg(asm::RegisterType::Integer, integer);
                integer += 1;
                Some(result)
            } else {
                None
            }
        })
        .collect()
}
fn scalar(dtype: &ir::Dtype) -> bool {
    matches!(
        dtype,
        ir::Dtype::Unit { .. }
            | ir::Dtype::Pointer { .. }
            | ir::Dtype::Int { width: 1..=64, .. }
            | ir::Dtype::Float { width: 32 | 64, .. }
    )
}
fn li(out: &mut Vec<A>, rd: R, value: u64) {
    out.push(A::Pseudo(P::Li { rd, imm: value }));
}
fn binary(out: &mut Vec<A>, instr: Op, rd: R, rs1: R, rs2: R) {
    out.push(A::RType {
        instr,
        rd,
        rs1,
        rs2: Some(rs2),
    });
}
fn immediate(out: &mut Vec<A>, instr: Imm, rd: R, rs1: R, value: usize) {
    out.push(A::IType {
        instr,
        rd,
        rs1,
        imm: asm::Immediate::Value(value as u64),
    });
}
fn address(out: &mut Vec<A>, rd: R, offset: usize) {
    li(out, rd, offset as u64);
    binary(out, Op::Add(S::Double), rd, R::Sp, rd);
}
fn read_slot(out: &mut Vec<A>, rd: R, offset: usize) {
    address(out, R::T6, offset);
    immediate(out, Imm::LD, rd, R::T6, 0);
}
fn write_slot(out: &mut Vec<A>, rs: R, offset: usize) {
    address(out, R::T6, offset);
    out.push(A::SType {
        instr: asm::SType::SD,
        rs1: R::T6,
        rs2: rs,
        imm: asm::Immediate::Value(0),
    });
}
fn normalize(out: &mut Vec<A>, rd: R, dtype: &ir::Dtype) {
    if let ir::Dtype::Int {
        width, is_signed, ..
    } = dtype
    {
        if *width < 64 {
            immediate(out, Imm::Slli(S::Double), rd, rd, 64 - width);
            immediate(
                out,
                if *is_signed {
                    Imm::Srai(S::Double)
                } else {
                    Imm::Srli(S::Double)
                },
                rd,
                rd,
                64 - width,
            );
        }
    }
}

fn abi_integer(out: &mut Vec<A>, register: R, dtype: &ir::Dtype) {
    // Scalar values have already been normalized to their C type. RV64 then
    // sign-extends the low 32 bits at an ABI boundary, including unsigned int.
    if matches!(dtype, ir::Dtype::Int { width: 1..=32, .. }) {
        immediate(out, Imm::Slli(S::Double), register, register, 32);
        immediate(out, Imm::Srai(S::Double), register, register, 32);
    }
}

fn copy_bytes(out: &mut Vec<A>, destination: R, source: R, size: usize) {
    // Every memory operand stays within the signed 12-bit immediate range.
    // Keep source/destination unchanged so a copy cannot invalidate later uses.
    for base in (0..size).step_by(2048) {
        li(out, R::T4, base as u64);
        binary(out, Op::Add(S::Double), R::T4, source, R::T4);
        li(out, R::T5, base as u64);
        binary(out, Op::Add(S::Double), R::T5, destination, R::T5);
        for offset in 0..(size - base).min(2048) {
            immediate(
                out,
                Imm::Load {
                    data_size: S::Byte,
                    is_signed: false,
                },
                R::T2,
                R::T4,
                offset,
            );
            out.push(A::SType {
                instr: asm::SType::Store(S::Byte),
                rs1: R::T5,
                rs2: R::T2,
                imm: asm::Immediate::Value(offset as u64),
            });
        }
    }
}
fn zero_bytes(out: &mut Vec<A>, destination: R, size: usize) {
    for base in (0..size).step_by(2048) {
        li(out, R::T5, base as u64);
        binary(out, Op::Add(S::Double), R::T5, destination, R::T5);
        for offset in 0..(size - base).min(2048) {
            out.push(A::SType {
                instr: asm::SType::Store(S::Byte),
                rs1: R::T5,
                rs2: R::Zero,
                imm: asm::Immediate::Value(offset as u64),
            });
        }
    }
}
fn span(dtype: &ir::Dtype, structs: &HashMap<String, Option<ir::Dtype>>) -> Result<usize, ()> {
    Ok(dtype
        .size_align_of(structs)
        .map_err(|_| ())?
        .0
        .max(8)
        .div_ceil(8)
        * 8)
}
fn parts(
    dtype: &ir::Dtype,
    structs: &HashMap<String, Option<ir::Dtype>>,
) -> Result<Vec<(usize, ir::Dtype)>, ()> {
    if scalar(dtype) {
        return Ok(vec![(0, dtype.clone())]);
    }
    let size = dtype.size_align_of(structs).map_err(|_| ())?.0;
    if size > 16 {
        return Ok(vec![(0, ir::Dtype::pointer(dtype.clone()))]);
    }
    Ok((0..size.div_ceil(8))
        .map(|index| (index * 8, ir::Dtype::int(64).set_signed(false)))
        .collect())
}

fn flatten_fields(
    dtype: &ir::Dtype,
    structs: &HashMap<String, Option<ir::Dtype>>,
    base: usize,
    fields: &mut Vec<(usize, ir::Dtype)>,
) -> Result<(), ()> {
    if fields.len() > 2 {
        return Ok(());
    }
    match dtype {
        ir::Dtype::Struct { name, .. } => {
            let definition = structs
                .get(name.as_ref().ok_or(())?)
                .ok_or(())?
                .as_ref()
                .ok_or(())?;
            let members = definition
                .get_struct_fields()
                .ok_or(())?
                .as_ref()
                .ok_or(())?;
            let (_, _, offsets) = definition
                .get_struct_size_align_offsets()
                .ok_or(())?
                .as_ref()
                .ok_or(())?;
            for (member, offset) in members.iter().zip(offsets) {
                flatten_fields(member, structs, base + offset, fields)?;
            }
        }
        ir::Dtype::Array { inner, size } => {
            let stride = inner.size_align_of(structs).map_err(|_| ())?.0;
            for index in 0..*size {
                flatten_fields(inner, structs, base + index * stride, fields)?;
                if fields.len() > 2 {
                    break;
                }
            }
        }
        _ => fields.push((base, dtype.clone())),
    }
    Ok(())
}

fn argument_parts(
    dtype: &ir::Dtype,
    structs: &HashMap<String, Option<ir::Dtype>>,
    preceding: &[ir::Dtype],
) -> Result<Vec<(usize, ir::Dtype)>, ()> {
    if matches!(dtype, ir::Dtype::Struct { .. }) {
        let mut fields = Vec::new();
        flatten_fields(dtype, structs, 0, &mut fields)?;
        let floats = fields.iter().filter(|(_, field)| float(field)).count();
        let integers = fields.len() - floats;
        let used = locations(preceding.iter().cloned());
        let used_float = used
            .iter()
            .filter(|r| matches!(r, Some(R::Arg(asm::RegisterType::FloatingPoint, _))))
            .count();
        let used_integer = used
            .iter()
            .filter(|r| matches!(r, Some(R::Arg(asm::RegisterType::Integer, _))))
            .count();
        if (1..=2).contains(&fields.len())
            && floats > 0
            && fields.iter().all(|(_, field)| scalar(field))
            && used_float + floats <= 8
            && used_integer + integers <= 8
        {
            return Ok(fields);
        }
    }
    parts(dtype, structs)
}

fn piece_bits(dtype: &ir::Dtype) -> ir::Dtype {
    match dtype {
        ir::Dtype::Float { width, .. } => ir::Dtype::int(*width).set_signed(false),
        _ => dtype.clone(),
    }
}

fn write_piece(out: &mut Vec<A>, rs: R, destination: usize, dtype: &ir::Dtype) {
    address(out, R::T6, destination);
    out.push(A::SType {
        instr: asm::SType::store(piece_bits(dtype)),
        rs1: R::T6,
        rs2: rs,
        imm: asm::Immediate::Value(0),
    });
}

struct FunctionEmitter<'a> {
    name: &'a str,
    definition: &'a ir::FunctionDefinition,
    structs: &'a HashMap<String, Option<ir::Dtype>>,
    return_dtype: &'a ir::Dtype,
    slots: HashMap<ir::RegisterId, usize>,
    locals: Vec<usize>,
    scratch: usize,
    undefined: usize,
    frame: usize,
    edge: usize,
    blocks: Vec<asm::Block>,
}
impl<'a> FunctionEmitter<'a> {
    fn new(
        name: &'a str,
        definition: &'a ir::FunctionDefinition,
        structs: &'a HashMap<String, Option<ir::Dtype>>,
        return_dtype: &'a ir::Dtype,
    ) -> Result<Self, ()> {
        let mut outgoing = 0;
        let mut phi_count = 0;
        for block in definition.blocks.values() {
            phi_count = phi_count.max(
                block
                    .phinodes
                    .iter()
                    .map(|dtype| span(dtype, structs))
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .sum(),
            );
            for instruction in &block.instructions {
                if let ir::Instruction::Call { args, .. } = instruction.deref() {
                    let copy_space: usize = args
                        .iter()
                        .filter(|arg| !scalar(&arg.dtype()))
                        .map(|arg| span(&arg.dtype(), structs))
                        .collect::<Result<Vec<_>, _>>()?
                        .into_iter()
                        .sum();
                    outgoing = outgoing.max(args.len() * 16 + copy_space);
                }
            }
        }
        let mut offset = outgoing;
        let mut locals = Vec::new();
        for allocation in &definition.allocations {
            let (size, align) = allocation.size_align_of(structs).map_err(|_| ())?;
            offset = offset.div_ceil(align.max(1)) * align.max(1);
            locals.push(offset);
            offset += size.max(1);
        }
        offset = offset.div_ceil(8) * 8;
        let mut slots = HashMap::new();
        for (bid, block) in &definition.blocks {
            for aid in 0..block.phinodes.len() {
                let _old = slots.insert(ir::RegisterId::arg(*bid, aid), offset);
                offset += span(&block.phinodes[aid], structs)?;
            }
            for iid in 0..block.instructions.len() {
                let _old = slots.insert(ir::RegisterId::temp(*bid, iid), offset);
                offset += span(&block.instructions[iid].dtype(), structs)?;
            }
        }
        let scratch = offset;
        let maximum = definition
            .blocks
            .values()
            .flat_map(|block| {
                block
                    .instructions
                    .iter()
                    .map(|instruction| instruction.dtype())
                    .chain(block.phinodes.iter().map(|phi| phi.deref().clone()))
            })
            .map(|dtype| span(&dtype, structs))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .max()
            .unwrap_or(8);
        offset += phi_count;
        let undefined = offset;
        offset += maximum;
        let frame = (offset + 16).div_ceil(16) * 16;
        Ok(Self {
            name,
            definition,
            structs,
            return_dtype,
            slots,
            locals,
            scratch,
            undefined,
            frame,
            edge: 0,
            blocks: Vec::new(),
        })
    }
    fn label(&self, bid: ir::BlockId) -> asm::Label {
        asm::Label::new(self.name, bid)
    }
    fn operand(&self, out: &mut Vec<A>, operand: &ir::Operand, rd: R) -> Result<(), ()> {
        if !scalar(&operand.dtype()) {
            match operand {
                ir::Operand::Register { rid, .. } => address(out, rd, self.slots[rid]),
                ir::Operand::Constant(ir::Constant::Undef { dtype }) => {
                    address(out, rd, self.undefined);
                    let size = dtype.size_align_of(self.structs).map_err(|_| ())?.0;
                    zero_bytes(out, rd, size);
                }
                _ => return Err(()),
            }
            return Ok(());
        }
        match operand {
            ir::Operand::Constant(ir::Constant::Float { value, width }) => {
                let bits = if *width == 32 {
                    (value.into_inner() as f32).to_bits() as u64
                } else {
                    value.into_inner().to_bits()
                };
                li(out, rd, bits);
            }
            ir::Operand::Constant(ir::Constant::Int { value, .. }) => li(out, rd, *value as u64),
            ir::Operand::Constant(ir::Constant::Unit | ir::Constant::Undef { .. }) => {
                li(out, rd, 0)
            }
            ir::Operand::Constant(ir::Constant::GlobalVariable { name, .. }) => {
                out.push(A::Pseudo(P::La {
                    rd,
                    symbol: asm::Label(name.clone()),
                }))
            }
            ir::Operand::Register {
                rid: ir::RegisterId::Local { aid },
                ..
            } => address(out, rd, self.locals[*aid]),
            ir::Operand::Register { rid, .. } => read_slot(out, rd, self.slots[rid]),
            _ => return Err(()),
        }
        normalize(out, rd, &operand.dtype());
        Ok(())
    }
    fn jump(&self, out: &mut Vec<A>, arg: &ir::JumpArg) -> Result<(), ()> {
        // Stage all values before overwriting phi destinations, including aggregates.
        let mut staged = Vec::new();
        let mut offset = self.scratch;
        for value in &arg.args {
            self.operand(out, value, R::T0)?;
            if scalar(&value.dtype()) {
                write_slot(out, R::T0, offset);
            } else {
                address(out, R::T1, offset);
                copy_bytes(
                    out,
                    R::T1,
                    R::T0,
                    value.dtype().size_align_of(self.structs).map_err(|_| ())?.0,
                );
            }
            staged.push(offset);
            offset += span(&value.dtype(), self.structs)?;
        }
        for (aid, value) in arg.args.iter().enumerate() {
            let destination = self.slots[&ir::RegisterId::arg(arg.bid, aid)];
            if scalar(&value.dtype()) {
                read_slot(out, R::T0, staged[aid]);
                write_slot(out, R::T0, destination);
            } else {
                address(out, R::T0, staged[aid]);
                address(out, R::T1, destination);
                copy_bytes(
                    out,
                    R::T1,
                    R::T0,
                    value.dtype().size_align_of(self.structs).map_err(|_| ())?.0,
                );
            }
        }
        out.push(A::Pseudo(P::J {
            offset: self.label(arg.bid),
        }));
        Ok(())
    }
    fn edge_block(&mut self, arg: &ir::JumpArg) -> Result<asm::Label, ()> {
        let label = asm::Label(format!(".L{}_edge{}", self.name, self.edge));
        self.edge += 1;
        let mut instructions = Vec::new();
        self.jump(&mut instructions, arg)?;
        self.blocks
            .push(asm::Block::new(Some(label.clone()), instructions));
        Ok(label)
    }
    fn instruction(
        &self,
        out: &mut Vec<A>,
        instruction: &ir::Instruction,
        destination: usize,
    ) -> Result<(), ()> {
        if !scalar(&instruction.dtype()) {
            let size = instruction
                .dtype()
                .size_align_of(self.structs)
                .map_err(|_| ())?
                .0;
            match instruction {
                ir::Instruction::Load { ptr } => {
                    self.operand(out, ptr, R::T1)?;
                    address(out, R::T0, destination);
                    copy_bytes(out, R::T0, R::T1, size);
                    return Ok(());
                }
                ir::Instruction::Value { value } => {
                    self.operand(out, value, R::T0)?;
                    address(out, R::T1, destination);
                    copy_bytes(out, R::T1, R::T0, size);
                    return Ok(());
                }
                ir::Instruction::Call { .. } => {}
                _ => return Err(()),
            }
        }
        if let ir::Instruction::Store { ptr, value } = instruction {
            if !scalar(&value.dtype()) {
                self.operand(out, ptr, R::T1)?;
                self.operand(out, value, R::T0)?;
                copy_bytes(
                    out,
                    R::T1,
                    R::T0,
                    value.dtype().size_align_of(self.structs).map_err(|_| ())?.0,
                );
                li(out, R::T0, 0);
                return Ok(());
            }
        }
        if let ir::Instruction::TypeCast {
            value,
            target_dtype,
        } = instruction
        {
            if float(&value.dtype()) || float(target_dtype) {
                self.operand(out, value, R::T0)?;
                if float(&value.dtype()) {
                    float_in(out, &value.dtype(), R::FT0, R::T0);
                }
                match (float(&value.dtype()), float(target_dtype)) {
                    (true, true) => {
                        if value.dtype() != *target_dtype {
                            unary(
                                out,
                                Op::FcvtFloatToFloat {
                                    from: S::try_from(value.dtype())?,
                                    to: S::try_from(target_dtype.clone())?,
                                },
                                R::FT0,
                                R::FT0,
                            );
                        }
                        float_out(out, target_dtype, R::T0, R::FT0);
                    }
                    (false, true) => {
                        let source = ir::Dtype::int(64).set_signed(matches!(
                            value.dtype(),
                            ir::Dtype::Int {
                                is_signed: true,
                                ..
                            }
                        ));
                        unary(
                            out,
                            Op::fcvt_int_to_float(source, target_dtype.clone()),
                            R::FT0,
                            R::T0,
                        );
                        float_out(out, target_dtype, R::T0, R::FT0);
                    }
                    (true, false) => {
                        if target_dtype.get_int_width() == Some(1) {
                            li(out, R::T1, 0);
                            float_in(out, &value.dtype(), R::FT1, R::T1);
                            binary(out, Op::feq(value.dtype()), R::T0, R::FT0, R::FT1);
                            immediate(out, Imm::Xori, R::T0, R::T0, 1);
                        } else {
                            let target = ir::Dtype::int(64).set_signed(matches!(
                                target_dtype,
                                ir::Dtype::Int {
                                    is_signed: true,
                                    ..
                                }
                            ));
                            unary(
                                out,
                                Op::fcvt_float_to_int(value.dtype(), target),
                                R::T0,
                                R::FT0,
                            );
                            normalize(out, R::T0, target_dtype);
                        }
                    }
                    _ => unreachable!(),
                }
                return Ok(());
            }
        }
        if let ir::Instruction::BinOp { op, lhs, rhs, .. } = instruction {
            if float(&lhs.dtype()) {
                self.operand(out, lhs, R::T0)?;
                self.operand(out, rhs, R::T1)?;
                float_in(out, &lhs.dtype(), R::FT0, R::T0);
                float_in(out, &rhs.dtype(), R::FT1, R::T1);
                let size = S::try_from(lhs.dtype())?;
                let operation = match op {
                    ast::BinaryOperator::Plus => Op::Fadd(size),
                    ast::BinaryOperator::Minus => Op::Fsub(size),
                    ast::BinaryOperator::Multiply => Op::Fmul(size),
                    ast::BinaryOperator::Divide => Op::Fdiv(size),
                    ast::BinaryOperator::Equals | ast::BinaryOperator::NotEquals => Op::Feq(size),
                    ast::BinaryOperator::Less | ast::BinaryOperator::Greater => Op::Flt(size),
                    // <= is (a < b) || (a == b), preserving unordered NaNs.
                    ast::BinaryOperator::LessOrEqual | ast::BinaryOperator::GreaterOrEqual => {
                        let reverse = *op == ast::BinaryOperator::GreaterOrEqual;
                        binary(
                            out,
                            Op::Flt(size),
                            R::T0,
                            if reverse { R::FT1 } else { R::FT0 },
                            if reverse { R::FT0 } else { R::FT1 },
                        );
                        binary(out, Op::Feq(size), R::T1, R::FT0, R::FT1);
                        binary(out, Op::Or, R::T0, R::T0, R::T1);
                        return Ok(());
                    }
                    _ => return Err(()),
                };
                let comparison = !float(&instruction.dtype());
                let reverse = *op == ast::BinaryOperator::Greater;
                binary(
                    out,
                    operation,
                    if comparison { R::T0 } else { R::FT0 },
                    if reverse { R::FT1 } else { R::FT0 },
                    if reverse { R::FT0 } else { R::FT1 },
                );
                if comparison {
                    if *op == ast::BinaryOperator::NotEquals {
                        immediate(out, Imm::Xori, R::T0, R::T0, 1);
                    }
                } else {
                    float_out(out, &instruction.dtype(), R::T0, R::FT0);
                }
                return Ok(());
            }
        }
        if let ir::Instruction::UnaryOp { op, operand, .. } = instruction {
            if float(&operand.dtype()) {
                self.operand(out, operand, R::T0)?;
                match op {
                    ast::UnaryOperator::Plus => {}
                    ast::UnaryOperator::Minus => {
                        float_in(out, &operand.dtype(), R::FT0, R::T0);
                        out.push(A::Pseudo(P::fneg(operand.dtype(), R::FT0, R::FT0)));
                        float_out(out, &operand.dtype(), R::T0, R::FT0);
                    }
                    _ => return Err(()),
                }
                return Ok(());
            }
        }
        match instruction {
            ir::Instruction::Nop => li(out, R::T0, 0),
            ir::Instruction::Value { value } => self.operand(out, value, R::T0)?,
            ir::Instruction::Load { ptr } => {
                self.operand(out, ptr, R::T1)?;
                let dtype = if float(&instruction.dtype()) {
                    ir::Dtype::int(instruction.dtype().get_float_width().ok_or(())?)
                        .set_signed(false)
                } else {
                    instruction.dtype()
                };
                immediate(out, Imm::load(dtype), R::T0, R::T1, 0);
            }
            ir::Instruction::Store { ptr, value } => {
                self.operand(out, ptr, R::T1)?;
                self.operand(out, value, R::T0)?;
                out.push(A::SType {
                    instr: asm::SType::store(if float(&value.dtype()) {
                        ir::Dtype::int(value.dtype().get_float_width().ok_or(())?)
                    } else {
                        value.dtype()
                    }),
                    rs1: R::T1,
                    rs2: R::T0,
                    imm: asm::Immediate::Value(0),
                });
                li(out, R::T0, 0);
            }
            ir::Instruction::GetElementPtr { ptr, offset, .. } => {
                self.operand(out, ptr, R::T0)?;
                self.operand(out, offset, R::T1)?;
                binary(out, Op::Add(S::Double), R::T0, R::T0, R::T1);
            }
            ir::Instruction::TypeCast {
                value,
                target_dtype,
            } => {
                self.operand(out, value, R::T0)?;
                normalize(out, R::T0, target_dtype);
            }
            ir::Instruction::UnaryOp { op, operand, .. } => {
                self.operand(out, operand, R::T0)?;
                match op {
                    ast::UnaryOperator::Plus => {}
                    ast::UnaryOperator::Minus => {
                        binary(out, Op::Sub(S::Double), R::T0, R::Zero, R::T0)
                    }
                    ast::UnaryOperator::Negate => out.push(A::Pseudo(P::Seqz {
                        rd: R::T0,
                        rs: R::T0,
                    })),
                    ast::UnaryOperator::Complement => out.push(A::IType {
                        instr: Imm::Xori,
                        rd: R::T0,
                        rs1: R::T0,
                        imm: asm::Immediate::Value(u64::MAX),
                    }),
                    _ => return Err(()),
                }
            }
            ir::Instruction::BinOp { op, lhs, rhs, .. } => {
                self.operand(out, lhs, R::T0)?;
                self.operand(out, rhs, R::T1)?;
                let signed = matches!(
                    lhs.dtype(),
                    ir::Dtype::Int {
                        is_signed: true,
                        ..
                    }
                );
                let operation = match op {
                    ast::BinaryOperator::Plus => Op::Add(S::Double),
                    ast::BinaryOperator::Minus => Op::Sub(S::Double),
                    ast::BinaryOperator::Multiply => Op::Mul(S::Double),
                    ast::BinaryOperator::Divide => Op::Div {
                        data_size: S::Double,
                        is_signed: signed,
                    },
                    ast::BinaryOperator::Modulo => Op::Rem {
                        data_size: S::Double,
                        is_signed: signed,
                    },
                    ast::BinaryOperator::ShiftLeft => Op::Sll(S::Double),
                    ast::BinaryOperator::ShiftRight => {
                        if signed {
                            Op::Sra(S::Double)
                        } else {
                            Op::Srl(S::Double)
                        }
                    }
                    ast::BinaryOperator::BitwiseAnd => Op::And,
                    ast::BinaryOperator::BitwiseOr => Op::Or,
                    ast::BinaryOperator::BitwiseXor => Op::Xor,
                    ast::BinaryOperator::Equals | ast::BinaryOperator::NotEquals => {
                        binary(out, Op::Xor, R::T0, R::T0, R::T1);
                        out.push(A::Pseudo(if *op == ast::BinaryOperator::Equals {
                            P::Seqz {
                                rd: R::T0,
                                rs: R::T0,
                            }
                        } else {
                            P::Snez {
                                rd: R::T0,
                                rs: R::T0,
                            }
                        }));
                        return Ok(());
                    }
                    ast::BinaryOperator::Less
                    | ast::BinaryOperator::Greater
                    | ast::BinaryOperator::LessOrEqual
                    | ast::BinaryOperator::GreaterOrEqual => {
                        let reverse = matches!(
                            op,
                            ast::BinaryOperator::Greater | ast::BinaryOperator::LessOrEqual
                        );
                        binary(
                            out,
                            Op::Slt { is_signed: signed },
                            R::T0,
                            if reverse { R::T1 } else { R::T0 },
                            if reverse { R::T0 } else { R::T1 },
                        );
                        if matches!(
                            op,
                            ast::BinaryOperator::LessOrEqual | ast::BinaryOperator::GreaterOrEqual
                        ) {
                            immediate(out, Imm::Xori, R::T0, R::T0, 1);
                        }
                        return Ok(());
                    }
                    _ => return Err(()),
                };
                binary(out, operation, R::T0, R::T0, R::T1);
            }
            ir::Instruction::Call { callee, args, .. } => {
                let result_type = instruction.dtype();
                let aggregate_result = !scalar(&result_type);
                let result_size = if aggregate_result {
                    result_type.size_align_of(self.structs).map_err(|_| ())?.0
                } else {
                    0
                };
                let hidden = aggregate_result && result_size > 16;
                let mut types = if hidden {
                    vec![ir::Dtype::pointer(result_type.clone())]
                } else {
                    Vec::new()
                };
                let mut components = Vec::new();
                for arg in args {
                    let pieces = argument_parts(&arg.dtype(), self.structs, &types)?;
                    for (_, dtype) in &pieces {
                        types.push(dtype.clone());
                    }
                    components.push(pieces);
                }
                let registers = locations(types);
                let mut register_index = 0;
                let mut stack = 0;
                if hidden {
                    address(out, R::A0, destination);
                    register_index += 1;
                }
                let mut copies = args.len() * 16;
                for (arg, pieces) in args.iter().zip(components) {
                    let aggregate = !scalar(&arg.dtype());
                    let size = if aggregate {
                        arg.dtype().size_align_of(self.structs).map_err(|_| ())?.0
                    } else {
                        0
                    };
                    if aggregate && size > 16 {
                        self.operand(out, arg, R::T0)?;
                        address(out, R::T1, copies);
                        copy_bytes(out, R::T1, R::T0, size);
                    }
                    for (offset, dtype) in pieces {
                        if aggregate {
                            if size > 16 {
                                address(out, R::T0, copies);
                            } else {
                                self.operand(out, arg, R::T3)?;
                                immediate(out, Imm::load(piece_bits(&dtype)), R::T0, R::T3, offset);
                            }
                        } else {
                            self.operand(out, arg, R::T0)?;
                            abi_integer(out, R::T0, &arg.dtype());
                        }
                        if let Some(rd) = registers[register_index] {
                            if matches!(rd, R::Arg(asm::RegisterType::FloatingPoint, _)) {
                                float_in(out, &dtype, rd, R::T0);
                            } else {
                                out.push(A::Pseudo(P::Mv { rd, rs: R::T0 }));
                            }
                        } else {
                            write_slot(out, R::T0, stack);
                            stack += 8;
                        }
                        register_index += 1;
                    }
                    if aggregate && size > 16 {
                        copies += span(&arg.dtype(), self.structs)?;
                    }
                }
                self.operand(out, callee, R::T0)?;
                out.push(A::Pseudo(P::Jalr { rs: R::T0 }));
                if aggregate_result {
                    if !hidden {
                        let pieces = argument_parts(&result_type, self.structs, &[])?;
                        let registers = locations(pieces.iter().map(|(_, dtype)| dtype.clone()));
                        for ((offset, dtype), register) in pieces.into_iter().zip(registers) {
                            let register = register.ok_or(())?;
                            if float(&dtype) {
                                float_out(out, &dtype, R::T0, register);
                            } else {
                                out.push(A::Pseudo(P::Mv {
                                    rd: R::T0,
                                    rs: register,
                                }));
                            }
                            write_piece(out, R::T0, destination + offset, &dtype);
                        }
                    }
                    return Ok(());
                }
                if float(&instruction.dtype()) {
                    float_out(out, &instruction.dtype(), R::T0, R::FA0);
                } else {
                    out.push(A::Pseudo(P::Mv {
                        rd: R::T0,
                        rs: R::A0,
                    }));
                }
            }
        }
        normalize(out, R::T0, &instruction.dtype());
        Ok(())
    }
    fn emit(mut self) -> Result<asm::Function, ()> {
        let mut prologue = Vec::new();
        li(&mut prologue, R::T0, self.frame as u64);
        binary(&mut prologue, Op::Sub(S::Double), R::Sp, R::Sp, R::T0);
        write_slot(&mut prologue, R::Ra, self.frame - 8);
        let parameters = &self.definition.blocks[&self.definition.bid_init].phinodes;
        let hidden = !scalar(self.return_dtype)
            && self
                .return_dtype
                .size_align_of(self.structs)
                .map_err(|_| ())?
                .0
                > 16;
        let mut types = if hidden {
            vec![ir::Dtype::pointer(self.return_dtype.clone())]
        } else {
            Vec::new()
        };
        let mut components = Vec::new();
        for phi in parameters {
            let pieces = argument_parts(phi, self.structs, &types)?;
            for (_, dtype) in &pieces {
                types.push(dtype.clone());
            }
            components.push(pieces);
        }
        let registers = locations(types);
        let mut register_index = 0;
        if hidden {
            write_slot(&mut prologue, R::A0, self.frame - 16);
            register_index += 1;
        }
        let mut stack = 0;
        for (index, (phi, pieces)) in parameters.iter().zip(components).enumerate() {
            let destination = self.slots[&ir::RegisterId::arg(self.definition.bid_init, index)];
            for (offset, dtype) in pieces {
                if let Some(rs) = registers[register_index] {
                    if matches!(rs, R::Arg(asm::RegisterType::FloatingPoint, _)) {
                        float_out(&mut prologue, &dtype, R::T0, rs);
                    } else {
                        prologue.push(A::Pseudo(P::Mv { rd: R::T0, rs }));
                    }
                } else {
                    read_slot(&mut prologue, R::T0, self.frame + stack);
                    stack += 8;
                }
                register_index += 1;
                if !scalar(phi) && phi.size_align_of(self.structs).map_err(|_| ())?.0 > 16 {
                    address(&mut prologue, R::T1, destination);
                    copy_bytes(
                        &mut prologue,
                        R::T1,
                        R::T0,
                        phi.size_align_of(self.structs).map_err(|_| ())?.0,
                    );
                } else {
                    write_piece(&mut prologue, R::T0, destination + offset, &dtype);
                }
            }
        }
        prologue.push(A::Pseudo(P::J {
            offset: self.label(self.definition.bid_init),
        }));
        let mut body = vec![asm::Block::new(
            Some(asm::Label(self.name.into())),
            prologue,
        )];
        for (bid, block) in &self.definition.blocks {
            let mut out = Vec::new();
            for (iid, instruction) in block.instructions.iter().enumerate() {
                let destination = self.slots[&ir::RegisterId::temp(*bid, iid)];
                self.instruction(&mut out, instruction, destination)?;
                if scalar(&instruction.dtype()) {
                    write_slot(&mut out, R::T0, destination);
                }
            }
            match &block.exit {
                ir::BlockExit::Jump { arg } => self.jump(&mut out, arg)?,
                ir::BlockExit::ConditionalJump {
                    condition,
                    arg_then,
                    arg_else,
                } => {
                    self.operand(&mut out, condition, R::T0)?;
                    let then_label = self.edge_block(arg_then)?;
                    let else_label = self.edge_block(arg_else)?;
                    out.push(A::BType {
                        instr: asm::BType::Bne,
                        rs1: R::T0,
                        rs2: R::Zero,
                        imm: then_label,
                    });
                    out.push(A::Pseudo(P::J { offset: else_label }));
                }
                ir::BlockExit::Switch {
                    value,
                    default,
                    cases,
                } => {
                    self.operand(&mut out, value, R::T0)?;
                    for (constant, arg) in cases {
                        self.operand(&mut out, &ir::Operand::Constant(constant.clone()), R::T1)?;
                        out.push(A::BType {
                            instr: asm::BType::Beq,
                            rs1: R::T0,
                            rs2: R::T1,
                            imm: self.edge_block(arg)?,
                        });
                    }
                    out.push(A::Pseudo(P::J {
                        offset: self.edge_block(default)?,
                    }));
                }
                ir::BlockExit::Return { value } => {
                    if scalar(&value.dtype()) {
                        self.operand(&mut out, value, R::A0)?;
                        abi_integer(&mut out, R::A0, &value.dtype());
                    } else {
                        let size = value.dtype().size_align_of(self.structs).map_err(|_| ())?.0;
                        self.operand(&mut out, value, R::T0)?;
                        if size > 16 {
                            read_slot(&mut out, R::T1, self.frame - 16);
                            copy_bytes(&mut out, R::T1, R::T0, size);
                        } else {
                            let pieces = argument_parts(&value.dtype(), self.structs, &[])?;
                            let registers =
                                locations(pieces.iter().map(|(_, dtype)| dtype.clone()));
                            for ((offset, dtype), register) in pieces.into_iter().zip(registers) {
                                let register = register.ok_or(())?;
                                immediate(
                                    &mut out,
                                    Imm::load(piece_bits(&dtype)),
                                    R::T1,
                                    R::T0,
                                    offset,
                                );
                                if float(&dtype) {
                                    float_in(&mut out, &dtype, register, R::T1);
                                } else {
                                    out.push(A::Pseudo(P::Mv {
                                        rd: register,
                                        rs: R::T1,
                                    }));
                                }
                            }
                        }
                    }
                    if float(&value.dtype()) {
                        float_in(&mut out, &value.dtype(), R::FA0, R::A0);
                    }
                    read_slot(&mut out, R::Ra, self.frame - 8);
                    li(&mut out, R::T0, self.frame as u64);
                    binary(&mut out, Op::Add(S::Double), R::Sp, R::Sp, R::T0);
                    out.push(A::Pseudo(P::Ret));
                }
                ir::BlockExit::Unreachable => out.push(A::Pseudo(P::J {
                    offset: self.label(*bid),
                })),
            }
            body.push(asm::Block::new(Some(self.label(*bid)), out));
        }
        body.append(&mut self.blocks);
        Ok(asm::Function::new(body))
    }
}

fn initializer_bytes(
    value: &ir::Value,
    dtype: &ir::Dtype,
    structs: &HashMap<String, Option<ir::Dtype>>,
    bytes: &mut [u8],
) -> Result<(), ()> {
    match value {
        ir::Value::Int { value, .. } => {
            let raw = value.to_le_bytes();
            bytes.copy_from_slice(&raw[..bytes.len()]);
        }
        ir::Value::Float { value, width } => {
            if *width == 32 {
                bytes.copy_from_slice(&(value.into_inner() as f32).to_bits().to_le_bytes());
            } else {
                bytes.copy_from_slice(&value.into_inner().to_bits().to_le_bytes());
            }
        }
        ir::Value::Array {
            inner_dtype,
            values,
        } => {
            let stride = inner_dtype.size_align_of(structs).map_err(|_| ())?.0;
            for (index, value) in values.iter().enumerate() {
                initializer_bytes(
                    value,
                    inner_dtype,
                    structs,
                    &mut bytes[index * stride..(index + 1) * stride],
                )?;
            }
        }
        ir::Value::Struct { name, fields } => {
            let definition = structs.get(name).and_then(Option::as_ref).ok_or(())?;
            let types = definition
                .get_struct_fields()
                .and_then(Option::as_ref)
                .ok_or(())?;
            let (_, _, offsets) = definition
                .get_struct_size_align_offsets()
                .and_then(Option::as_ref)
                .ok_or(())?;
            for ((field, dtype), offset) in fields.iter().zip(types).zip(offsets) {
                let size = dtype.size_align_of(structs).map_err(|_| ())?.0;
                initializer_bytes(field, dtype, structs, &mut bytes[*offset..*offset + size])?;
            }
        }
        ir::Value::Pointer {
            bid: None, offset, ..
        } => {
            bytes.copy_from_slice(&(*offset as u64).to_le_bytes());
        }
        ir::Value::Unit | ir::Value::Undef { .. } => bytes.fill(0),
        _ => return Err(()),
    }
    let _dtype = dtype;
    Ok(())
}

impl Translate<ir::TranslationUnit> for Asmgen {
    type Target = asm::Asm;
    type Error = ();
    fn translate(&mut self, source: &ir::TranslationUnit) -> Result<Self::Target, Self::Error> {
        let mut functions = Vec::new();
        let mut variables = Vec::new();
        for (name, declaration) in &source.decls {
            let label = asm::Label(name.clone());
            match declaration {
                ir::Declaration::Function {
                    definition: Some(definition),
                    signature,
                } => {
                    let emitter =
                        FunctionEmitter::new(name, definition, &source.structs, &signature.ret)?;
                    functions.push(asm::Section::new(
                        vec![
                            asm::Directive::Section(asm::SectionType::Text),
                            asm::Directive::Globl(label.clone()),
                            asm::Directive::Type(label, asm::SymbolType::Function),
                        ],
                        emitter.emit()?,
                    ));
                }
                ir::Declaration::Variable { dtype, initializer } => {
                    let (size, align) = dtype.size_align_of(&source.structs).map_err(|_| ())?;
                    let directives = if let Some(initializer) = initializer {
                        let value =
                            ir::Value::try_from_initializer(initializer, dtype, &source.structs)?;
                        let mut bytes = vec![0; size];
                        initializer_bytes(&value, dtype, &source.structs, &mut bytes)?;
                        bytes.into_iter().map(asm::Directive::Byte).collect()
                    } else {
                        vec![asm::Directive::Zero(size)]
                    };
                    variables.push(asm::Section::new(
                        vec![
                            asm::Directive::Section(asm::SectionType::Data),
                            asm::Directive::Globl(label.clone()),
                            asm::Directive::Align(align.trailing_zeros() as usize),
                        ],
                        asm::Variable::new(label, directives),
                    ));
                }
                _ => {}
            }
        }
        Ok(asm::Asm {
            unit: asm::TranslationUnit {
                functions,
                variables,
            },
        })
    }
}
