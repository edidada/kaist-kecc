use crate::ir::HasDtype;
use crate::{Translate, asm, ir};
use asm::{DataSize as S, IType as Imm, Instruction as A, Pseudo as P, RType as Op, Register as R};
use core::ops::Deref;
use lang_c::ast;
use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct Asmgen {}

fn scalar(dtype: &ir::Dtype) -> bool {
    matches!(
        dtype,
        ir::Dtype::Unit { .. } | ir::Dtype::Pointer { .. } | ir::Dtype::Int { width: 1..=64, .. }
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

struct FunctionEmitter<'a> {
    name: &'a str,
    definition: &'a ir::FunctionDefinition,
    slots: HashMap<ir::RegisterId, usize>,
    locals: Vec<usize>,
    scratch: usize,
    frame: usize,
    edge: usize,
    blocks: Vec<asm::Block>,
}
impl<'a> FunctionEmitter<'a> {
    fn new(
        name: &'a str,
        definition: &'a ir::FunctionDefinition,
        structs: &HashMap<String, Option<ir::Dtype>>,
    ) -> Result<Self, ()> {
        let mut outgoing = 0;
        let mut phi_count = 0;
        for block in definition.blocks.values() {
            phi_count = phi_count.max(block.phinodes.len());
            for instruction in &block.instructions {
                if let ir::Instruction::Call { args, .. } = instruction.deref() {
                    outgoing = outgoing.max(args.len().saturating_sub(8) * 8);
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
                offset += 8;
            }
            for iid in 0..block.instructions.len() {
                let _old = slots.insert(ir::RegisterId::temp(*bid, iid), offset);
                offset += 8;
            }
        }
        let scratch = offset;
        offset += phi_count * 8;
        let frame = (offset + 8).div_ceil(16) * 16;
        Ok(Self {
            name,
            definition,
            slots,
            locals,
            scratch,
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
            return Err(());
        }
        match operand {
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
        // Read all sources before writing any destination: handles swap/lost-copy.
        for (aid, value) in arg.args.iter().enumerate() {
            self.operand(out, value, R::T0)?;
            write_slot(out, R::T0, self.scratch + aid * 8);
        }
        for aid in 0..arg.args.len() {
            read_slot(out, R::T0, self.scratch + aid * 8);
            write_slot(out, R::T0, self.slots[&ir::RegisterId::arg(arg.bid, aid)]);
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
    fn instruction(&self, out: &mut Vec<A>, instruction: &ir::Instruction) -> Result<(), ()> {
        if !scalar(&instruction.dtype()) {
            return Err(());
        }
        match instruction {
            ir::Instruction::Nop => li(out, R::T0, 0),
            ir::Instruction::Value { value } => self.operand(out, value, R::T0)?,
            ir::Instruction::Load { ptr } => {
                self.operand(out, ptr, R::T1)?;
                immediate(out, Imm::load(instruction.dtype()), R::T0, R::T1, 0);
            }
            ir::Instruction::Store { ptr, value } => {
                self.operand(out, ptr, R::T1)?;
                self.operand(out, value, R::T0)?;
                out.push(A::SType {
                    instr: asm::SType::store(value.dtype()),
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
                for (index, arg) in args.iter().enumerate() {
                    self.operand(out, arg, R::T0)?;
                    if index < 8 {
                        out.push(A::Pseudo(P::Mv {
                            rd: R::arg(asm::RegisterType::Integer, index),
                            rs: R::T0,
                        }));
                    } else {
                        write_slot(out, R::T0, (index - 8) * 8);
                    }
                }
                self.operand(out, callee, R::T0)?;
                out.push(A::Pseudo(P::Jalr { rs: R::T0 }));
                out.push(A::Pseudo(P::Mv {
                    rd: R::T0,
                    rs: R::A0,
                }));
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
        for (index, phi) in self.definition.blocks[&self.definition.bid_init]
            .phinodes
            .iter()
            .enumerate()
        {
            if !scalar(phi) {
                return Err(());
            }
            if index < 8 {
                prologue.push(A::Pseudo(P::Mv {
                    rd: R::T0,
                    rs: R::arg(asm::RegisterType::Integer, index),
                }));
            } else {
                read_slot(&mut prologue, R::T0, self.frame + (index - 8) * 8);
            }
            write_slot(
                &mut prologue,
                R::T0,
                self.slots[&ir::RegisterId::arg(self.definition.bid_init, index)],
            );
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
                self.instruction(&mut out, instruction)?;
                write_slot(
                    &mut out,
                    R::T0,
                    self.slots[&ir::RegisterId::temp(*bid, iid)],
                );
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
                    self.operand(&mut out, value, R::A0)?;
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
                    ..
                } => {
                    let emitter = FunctionEmitter::new(name, definition, &source.structs)?;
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
                        match value {
                            ir::Value::Int { value, .. } => (0..size)
                                .map(|index| asm::Directive::Byte((value >> (index * 8)) as u8))
                                .collect(),
                            _ => return Err(()),
                        }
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
