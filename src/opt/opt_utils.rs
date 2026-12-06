//! Utilities for implementing optimizations.
//!
//! You can freely add utilities commonly used in the implementation of multiple optimizations here.

#![allow(dead_code)]

use crate::ir::*;

/// Visit every operand, including branch arguments and return values.
pub(crate) fn instruction_operands(instruction: &mut Instruction, mut f: impl FnMut(&mut Operand)) {
    match instruction {
        Instruction::Nop => {}
        Instruction::Value { value } | Instruction::TypeCast { value, .. } => f(value),
        Instruction::UnaryOp { operand, .. } => f(operand),
        Instruction::BinOp { lhs, rhs, .. } => {
            f(lhs);
            f(rhs);
        }
        Instruction::Store { ptr, value } => {
            f(ptr);
            f(value);
        }
        Instruction::Load { ptr } => f(ptr),
        Instruction::GetElementPtr { ptr, offset, .. } => {
            f(ptr);
            f(offset);
        }
        Instruction::Call { callee, args, .. } => {
            f(callee);
            for arg in args {
                f(arg);
            }
        }
    }
}

pub(crate) fn exit_operands(exit: &mut BlockExit, mut f: impl FnMut(&mut Operand)) {
    match exit {
        BlockExit::ConditionalJump { condition, .. } => f(condition),
        BlockExit::Switch { value, .. } | BlockExit::Return { value } => f(value),
        _ => {}
    }
    exit.walk_jump_args(|arg| {
        for operand in &mut arg.args {
            f(operand);
        }
    });
}

pub(crate) fn block_operands(block: &mut Block, mut f: impl FnMut(&mut Operand)) {
    for instruction in &mut block.instructions {
        instruction_operands(instruction, &mut f);
    }
    exit_operands(&mut block.exit, f);
}
