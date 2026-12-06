use core::ops::{Deref, DerefMut};
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::ir::*;
use crate::opt::opt_utils::*;
use crate::opt::*;

pub type Mem2reg = FunctionPass<Mem2regInner>;

#[derive(Default, Clone, Copy, Debug)]
pub struct Mem2regInner {}

fn substitute(operand: &mut Operand, replacements: &HashMap<RegisterId, Operand>) {
    let mut seen = HashSet::new();
    while let Operand::Register { rid, .. } = operand {
        if !seen.insert(*rid) {
            break;
        }
        let Some(value) = replacements.get(rid) else {
            break;
        };
        *operand = value.clone();
    }
}

impl Optimize<FunctionDefinition> for Mem2regInner {
    fn optimize(&mut self, code: &mut FunctionDefinition) -> bool {
        let mut promotable: HashSet<usize> = (0..code.allocations.len()).collect();
        // The address may occur only as the direct pointer of a load or store.
        // Calls, derived pointers, stored addresses and exits make it escape.
        for block in code.blocks.values() {
            for instruction in &block.instructions {
                let mut inspected = instruction.deref().clone();
                match &mut inspected {
                    Instruction::Load { ptr } | Instruction::Store { ptr, .. } => {
                        *ptr = Operand::Constant(Constant::unit());
                    }
                    _ => {}
                }
                instruction_operands(&mut inspected, |operand| {
                    if let Operand::Register {
                        rid: RegisterId::Local { aid },
                        ..
                    } = operand
                    {
                        let _removed = promotable.remove(aid);
                    }
                });
            }
            let mut exit = block.exit.clone();
            exit_operands(&mut exit, |operand| {
                if let Operand::Register {
                    rid: RegisterId::Local { aid },
                    ..
                } = operand
                {
                    let _removed = promotable.remove(aid);
                }
            });
        }
        let mut predecessors: BTreeMap<BlockId, HashSet<BlockId>> = code
            .blocks
            .keys()
            .map(|bid| (*bid, HashSet::new()))
            .collect();
        for (bid, block) in &code.blocks {
            let mut exit = block.exit.clone();
            exit.walk_jump_args(|arg| {
                let _inserted = predecessors.get_mut(&arg.bid).expect("target").insert(*bid);
            });
        }
        let mut reachable = HashSet::new();
        let mut pending = vec![code.bid_init];
        while let Some(bid) = pending.pop() {
            if !reachable.insert(bid) {
                continue;
            }
            let mut exit = code.blocks[&bid].exit.clone();
            exit.walk_jump_args(|arg| pending.push(arg.bid));
        }
        // Leave any allocation used by unreachable blocks alone; those blocks
        // are removed by SimplifyCfg rather than entering the dominator tree.
        for (bid, block) in &code.blocks {
            if reachable.contains(bid) {
                continue;
            }
            let mut inspected = block.clone();
            block_operands(&mut inspected, |operand| {
                if let Operand::Register {
                    rid: RegisterId::Local { aid },
                    ..
                } = operand
                {
                    let _removed = promotable.remove(aid);
                }
            });
        }
        if promotable.is_empty() {
            return false;
        }
        let mut dominators: HashMap<BlockId, HashSet<BlockId>> = reachable
            .iter()
            .map(|bid| {
                (
                    *bid,
                    if *bid == code.bid_init {
                        HashSet::from([*bid])
                    } else {
                        reachable.clone()
                    },
                )
            })
            .collect();
        loop {
            let mut changed = false;
            for bid in code
                .blocks
                .keys()
                .filter(|bid| reachable.contains(bid) && **bid != code.bid_init)
            {
                let mut intersection = reachable.clone();
                for pred in &predecessors[bid] {
                    if let Some(set) = dominators.get(pred) {
                        intersection.retain(|value| set.contains(value));
                    }
                }
                let _inserted = intersection.insert(*bid);
                if intersection != dominators[bid] {
                    let _old = dominators.insert(*bid, intersection);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut immediate = HashMap::new();
        for bid in &reachable {
            if *bid == code.bid_init {
                continue;
            }
            let parent = dominators[bid]
                .iter()
                .filter(|parent| *parent != bid)
                .max_by_key(|parent| dominators[parent].len())
                .copied()
                .expect("dominator");
            let _old = immediate.insert(*bid, parent);
        }
        let mut frontiers: HashMap<BlockId, HashSet<BlockId>> =
            reachable.iter().map(|bid| (*bid, HashSet::new())).collect();
        for bid in &reachable {
            if predecessors[bid].len() < 2 {
                continue;
            }
            for pred in &predecessors[bid] {
                if !reachable.contains(pred) {
                    continue;
                }
                let mut runner = *pred;
                while Some(&runner) != immediate.get(bid) {
                    let _inserted = frontiers.get_mut(&runner).expect("frontier").insert(*bid);
                    let Some(parent) = immediate.get(&runner) else {
                        break;
                    };
                    runner = *parent;
                }
            }
        }
        let mut definitions: HashMap<usize, HashSet<BlockId>> = HashMap::new();
        for (bid, block) in &code.blocks {
            for instruction in &block.instructions {
                if let Instruction::Store {
                    ptr:
                        Operand::Register {
                            rid: RegisterId::Local { aid },
                            ..
                        },
                    ..
                } = instruction.deref()
                {
                    if promotable.contains(aid) {
                        let _inserted = definitions.entry(*aid).or_default().insert(*bid);
                    }
                }
            }
        }
        let mut placements: BTreeMap<BlockId, Vec<usize>> = BTreeMap::new();
        let mut aids: Vec<_> = promotable.iter().copied().collect();
        aids.sort_unstable();
        for aid in &aids {
            let mut pending: Vec<_> = definitions
                .get(aid)
                .into_iter()
                .flatten()
                .copied()
                .collect();
            let mut placed = HashSet::new();
            while let Some(bid) = pending.pop() {
                for target in &frontiers[&bid] {
                    if *target != code.bid_init && placed.insert(*target) {
                        placements.entry(*target).or_default().push(*aid);
                        pending.push(*target);
                    }
                }
            }
        }
        let mut phi_ids = HashMap::new();
        for (bid, aids) in &placements {
            for aid in aids {
                let block = code.blocks.get_mut(bid).expect("phi block");
                let index = block.phinodes.len();
                block.phinodes.push(code.allocations[*aid].clone());
                let _old = phi_ids.insert((*bid, *aid), index);
            }
        }
        let initial: HashMap<_, _> = aids
            .iter()
            .map(|aid| {
                (
                    *aid,
                    Operand::Constant(Constant::undef(code.allocations[*aid].deref().clone())),
                )
            })
            .collect();
        let mut work = vec![(code.bid_init, initial)];
        let mut replacements = HashMap::new();
        let mut changed = false;
        while let Some((bid, mut values)) = work.pop() {
            if let Some(aids) = placements.get(&bid) {
                for aid in aids {
                    let _old = values.insert(
                        *aid,
                        Operand::Register {
                            rid: RegisterId::arg(bid, phi_ids[&(bid, *aid)]),
                            dtype: code.allocations[*aid].deref().clone(),
                        },
                    );
                }
            }
            let block = code.blocks.get_mut(&bid).expect("rename block");
            for (iid, instruction) in block.instructions.iter_mut().enumerate() {
                instruction_operands(instruction, |operand| substitute(operand, &replacements));
                match instruction.deref() {
                    Instruction::Load {
                        ptr:
                            Operand::Register {
                                rid: RegisterId::Local { aid },
                                ..
                            },
                    } if promotable.contains(aid) => {
                        let _old =
                            replacements.insert(RegisterId::temp(bid, iid), values[aid].clone());
                        *instruction.deref_mut() = Instruction::Nop;
                        changed = true;
                    }
                    Instruction::Store {
                        ptr:
                            Operand::Register {
                                rid: RegisterId::Local { aid },
                                ..
                            },
                        value,
                    } if promotable.contains(aid) => {
                        let _old = values.insert(*aid, value.clone());
                        let _old = replacements.insert(
                            RegisterId::temp(bid, iid),
                            Operand::Constant(Constant::unit()),
                        );
                        *instruction.deref_mut() = Instruction::Nop;
                        changed = true;
                    }
                    _ => {}
                }
            }
            exit_operands(&mut block.exit, |operand| {
                substitute(operand, &replacements)
            });
            block.exit.walk_jump_args(|arg| {
                if let Some(aids) = placements.get(&arg.bid) {
                    for aid in aids {
                        arg.args.push(values[aid].clone());
                    }
                }
            });
            for (child, parent) in &immediate {
                if *parent == bid {
                    work.push((*child, values.clone()));
                }
            }
        }
        for block in code.blocks.values_mut() {
            block_operands(block, |operand| substitute(operand, &replacements));
        }
        changed
    }
}
