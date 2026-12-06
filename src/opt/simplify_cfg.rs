use std::collections::{HashMap, HashSet};
use std::ops::Deref;

use itertools::izip;

use crate::ir::*;
use crate::opt::opt_utils::*;
use crate::opt::*;

pub type SimplifyCfg = FunctionPass<
    Repeat<(
        SimplifyCfgConstProp,
        (SimplifyCfgReach, (SimplifyCfgMerge, SimplifyCfgEmpty)),
    )>,
>;

/// Simplifies block exits by propagating constants.
#[derive(Default, Clone, Copy, Debug)]
pub struct SimplifyCfgConstProp {}

/// Retains only those blocks that are reachable from the init.
#[derive(Default, Clone, Copy, Debug)]
pub struct SimplifyCfgReach {}

/// Merges two blocks if a block is pointed to only by another
#[derive(Default, Clone, Copy, Debug)]
pub struct SimplifyCfgMerge {}

/// Removes empty blocks
#[derive(Default, Clone, Copy, Debug)]
pub struct SimplifyCfgEmpty {}

impl Optimize<FunctionDefinition> for SimplifyCfgConstProp {
    fn optimize(&mut self, code: &mut FunctionDefinition) -> bool {
        let mut changed = false;
        for block in code.blocks.values_mut() {
            let target = match &block.exit {
                BlockExit::ConditionalJump {
                    condition,
                    arg_then,
                    arg_else,
                } => {
                    if arg_then == arg_else {
                        Some(arg_then.clone())
                    } else if let Operand::Constant(Constant::Int { value, .. }) = condition {
                        Some(if *value == 0 { arg_else } else { arg_then }.clone())
                    } else {
                        None
                    }
                }
                BlockExit::Switch {
                    value,
                    default,
                    cases,
                } => {
                    if cases.iter().all(|(_, arg)| arg == default) {
                        Some(default.clone())
                    } else if let Operand::Constant(constant @ Constant::Int { .. }) = value {
                        Some(
                            cases
                                .iter()
                                .find(|(case, _)| case == constant)
                                .map_or(default, |(_, arg)| arg)
                                .clone(),
                        )
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(arg) = target {
                block.exit = BlockExit::Jump { arg };
                changed = true;
            }
        }
        changed
    }
}

impl Optimize<FunctionDefinition> for SimplifyCfgReach {
    fn optimize(&mut self, code: &mut FunctionDefinition) -> bool {
        let mut reachable = HashSet::new();
        let mut pending = vec![code.bid_init];
        while let Some(bid) = pending.pop() {
            if !reachable.insert(bid) {
                continue;
            }
            if let Some(block) = code.blocks.get(&bid) {
                let mut exit = block.exit.clone();
                exit.walk_jump_args(|arg| pending.push(arg.bid));
            }
        }
        let old_len = code.blocks.len();
        code.blocks.retain(|bid, _| reachable.contains(bid));
        old_len != code.blocks.len()
    }
}

impl Optimize<FunctionDefinition> for SimplifyCfgMerge {
    fn optimize(&mut self, code: &mut FunctionDefinition) -> bool {
        let mut predecessors: HashMap<BlockId, HashSet<BlockId>> = HashMap::new();
        for (bid, block) in &code.blocks {
            let mut exit = block.exit.clone();
            exit.walk_jump_args(|arg| {
                let _ = predecessors.entry(arg.bid).or_default().insert(*bid);
            });
        }
        let candidate = code.blocks.iter().find_map(|(bid, block)| {
            let BlockExit::Jump { arg } = &block.exit else {
                return None;
            };
            if arg.bid == *bid || arg.bid == code.bid_init {
                return None;
            }
            if predecessors
                .get(&arg.bid)
                .is_some_and(|preds| preds.len() == 1)
            {
                Some((*bid, arg.clone()))
            } else {
                None
            }
        });
        let Some((bid, arg)) = candidate else {
            return false;
        };
        let mut successor = code.blocks.remove(&arg.bid).expect("successor block");
        let offset = code.blocks[&bid].instructions.len();
        let mut replacements = HashMap::new();
        for (index, value) in arg.args.into_iter().enumerate() {
            let _previous = replacements.insert(RegisterId::arg(arg.bid, index), value);
        }
        for (index, instruction) in successor.instructions.iter().enumerate() {
            let _previous = replacements.insert(
                RegisterId::temp(arg.bid, index),
                Operand::Register {
                    rid: RegisterId::temp(bid, offset + index),
                    dtype: instruction.dtype(),
                },
            );
        }
        let block = code.blocks.get_mut(&bid).expect("predecessor block");
        block.instructions.append(&mut successor.instructions);
        block.exit = successor.exit;
        for block in code.blocks.values_mut() {
            block_operands(block, |operand| {
                if let Operand::Register { rid, .. } = operand {
                    if let Some(replacement) = replacements.get(rid) {
                        *operand = replacement.clone();
                    }
                }
            });
        }
        true
    }
}

impl Optimize<FunctionDefinition> for SimplifyCfgEmpty {
    fn optimize(&mut self, code: &mut FunctionDefinition) -> bool {
        let snapshot = code.blocks.clone();
        let mut changed = false;
        for (bid, block) in &mut code.blocks {
            if let BlockExit::Jump { arg } = &block.exit {
                if arg.bid != *bid {
                    if let Some(target) = snapshot.get(&arg.bid) {
                        if target.instructions.is_empty() && target.phinodes.is_empty() {
                            let mut exit = target.exit.clone();
                            exit_operands(&mut exit, |operand| {
                                if let Operand::Register {
                                    rid: RegisterId::Arg { bid, aid },
                                    ..
                                } = operand
                                {
                                    if *bid == arg.bid {
                                        *operand = arg.args[*aid].clone();
                                    }
                                }
                            });
                            if exit != block.exit {
                                block.exit = exit;
                                changed = true;
                            }
                        }
                    }
                }
            } else {
                block.exit.walk_jump_args(|incoming| {
                    let Some(target) = snapshot.get(&incoming.bid) else {
                        return;
                    };
                    if !target.instructions.is_empty() || !target.phinodes.is_empty() {
                        return;
                    }
                    let BlockExit::Jump { arg } = &target.exit else {
                        return;
                    };
                    if arg.bid == incoming.bid {
                        return;
                    }
                    let mut outgoing = arg.clone();
                    for operand in &mut outgoing.args {
                        if let Operand::Register {
                            rid: RegisterId::Arg { bid, aid },
                            ..
                        } = operand
                        {
                            if *bid == incoming.bid {
                                *operand = incoming.args[*aid].clone();
                            }
                        }
                    }
                    if *incoming != outgoing {
                        *incoming = outgoing;
                        changed = true;
                    }
                });
            }
        }
        changed
    }
}
