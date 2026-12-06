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
        todo!()
    }
}

impl Optimize<FunctionDefinition> for SimplifyCfgEmpty {
    fn optimize(&mut self, code: &mut FunctionDefinition) -> bool {
        todo!()
    }
}
