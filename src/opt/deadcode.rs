use core::ops::Deref;
use std::collections::{HashMap, HashSet};

use crate::ir::*;
use crate::opt::opt_utils::*;
use crate::opt::*;

pub type Deadcode = FunctionPass<Repeat<DeadcodeInner>>;

#[derive(Default, Clone, Copy, Debug)]
pub struct DeadcodeInner {}

impl Optimize<FunctionDefinition> for DeadcodeInner {
    fn optimize(&mut self, code: &mut FunctionDefinition) -> bool {
        let mut used = HashSet::new();
        let mut snapshot = code.clone();
        for block in snapshot.blocks.values_mut() {
            block_operands(block, |operand| {
                if let Operand::Register { rid, .. } = operand {
                    let _ = used.insert(*rid);
                }
            });
        }
        let mut replacements = HashMap::new();
        let mut changed = false;
        let mut allocations = Vec::new();
        for (aid, allocation) in code.allocations.drain(..).enumerate() {
            if used.contains(&RegisterId::local(aid)) {
                let _previous = replacements.insert(
                    RegisterId::local(aid),
                    Operand::Register {
                        rid: RegisterId::local(allocations.len()),
                        dtype: Dtype::pointer(allocation.deref().clone()),
                    },
                );
                allocations.push(allocation);
            } else {
                changed = true;
            }
        }
        code.allocations = allocations;
        let mut phi_keep = HashMap::new();
        for (bid, block) in &mut code.blocks {
            let mut keep = Vec::new();
            let mut phinodes = Vec::new();
            for (aid, phi) in block.phinodes.drain(..).enumerate() {
                let retained = *bid == code.bid_init || used.contains(&RegisterId::arg(*bid, aid));
                keep.push(retained);
                if retained {
                    let _previous = replacements.insert(
                        RegisterId::arg(*bid, aid),
                        Operand::Register {
                            rid: RegisterId::arg(*bid, phinodes.len()),
                            dtype: phi.deref().clone(),
                        },
                    );
                    phinodes.push(phi);
                } else {
                    changed = true;
                }
            }
            block.phinodes = phinodes;
            let _previous = phi_keep.insert(*bid, keep);
            let mut instructions = Vec::new();
            for (iid, instruction) in block.instructions.drain(..).enumerate() {
                let rid = RegisterId::temp(*bid, iid);
                if matches!(instruction.deref(), Instruction::Nop) {
                    let _previous = replacements.insert(rid, Operand::Constant(Constant::unit()));
                    changed = true;
                } else if !instruction.has_no_side_effects() || used.contains(&rid) {
                    let _previous = replacements.insert(
                        rid,
                        Operand::Register {
                            rid: RegisterId::temp(*bid, instructions.len()),
                            dtype: instruction.dtype(),
                        },
                    );
                    instructions.push(instruction);
                } else {
                    changed = true;
                }
            }
            block.instructions = instructions;
        }
        for block in code.blocks.values_mut() {
            block.exit.walk_jump_args(|arg| {
                let keep = &phi_keep[&arg.bid];
                let mut index = 0;
                arg.args.retain(|_| {
                    let retained = keep[index];
                    index += 1;
                    retained
                });
            });
            block_operands(block, |operand| {
                if let Operand::Register { rid, .. } = operand {
                    if let Some(replacement) = replacements.get(rid) {
                        *operand = replacement.clone();
                    }
                }
            });
        }
        changed
    }
}
