use core::ops::Deref;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::ir::*;
use crate::opt::opt_utils::*;
use crate::opt::*;

pub type Gvn = FunctionPass<GvnInner>;
#[derive(Default, Clone, Copy, Debug)]
pub struct GvnInner {}

fn pure(instruction: &Instruction) -> bool {
    matches!(
        instruction,
        Instruction::BinOp { .. }
            | Instruction::UnaryOp { .. }
            | Instruction::TypeCast { .. }
            | Instruction::GetElementPtr { .. }
    )
}

fn canonical(operand: &mut Operand, aliases: &HashMap<RegisterId, Operand>) {
    let mut seen = HashSet::new();
    while let Operand::Register { rid, .. } = operand {
        if !seen.insert(*rid) {
            break;
        }
        let Some(value) = aliases.get(rid) else {
            break;
        };
        *operand = value.clone();
    }
}

struct AvailableValues {
    predecessors: BTreeMap<BlockId, Vec<BlockId>>,
    generated: HashMap<(BlockId, usize), Operand>,
    incoming: HashMap<BlockId, HashSet<usize>>,
    expressions: Vec<Instruction>,
    entries: HashMap<(BlockId, usize), Operand>,
    phis: BTreeMap<BlockId, Vec<(usize, Operand, Vec<Operand>)>>,
    phi_base: HashMap<BlockId, usize>,
}

impl AvailableValues {
    fn existing_value(
        &self,
        bid: BlockId,
        expression: usize,
        seen: &mut HashSet<BlockId>,
    ) -> Option<Operand> {
        if let Some(value) = self.generated.get(&(bid, expression)) {
            return Some(value.clone());
        }
        if !seen.insert(bid) {
            return None;
        }
        let mut result = None;
        for pred in &self.predecessors[&bid] {
            let value = self.existing_value(*pred, expression, &mut seen.clone())?;
            if let Some(previous) = &result {
                if *previous != value {
                    return None;
                }
            } else {
                result = Some(value);
            }
        }
        result
    }

    fn can_materialize(
        &self,
        bid: BlockId,
        expression: usize,
        seen: &mut HashSet<BlockId>,
    ) -> bool {
        if !seen.insert(bid) {
            return false;
        }
        let predecessors = &self.predecessors[&bid];
        if predecessors.len() > 1 && !self.generated.contains_key(&(bid, expression)) {
            return self
                .existing_value(bid, expression, &mut HashSet::new())
                .is_some();
        }
        predecessors.iter().all(|pred| {
            self.existing_value(*pred, expression, &mut HashSet::new())
                .is_some()
                || self.can_materialize(*pred, expression, &mut seen.clone())
        })
    }

    fn end(&mut self, bid: BlockId, expression: usize) -> Operand {
        if let Some(value) = self.generated.get(&(bid, expression)) {
            return value.clone();
        }
        self.entry(bid, expression)
    }

    fn entry(&mut self, bid: BlockId, expression: usize) -> Operand {
        if let Some(value) = self.entries.get(&(bid, expression)) {
            return value.clone();
        }
        let predecessors = self.predecessors[&bid].clone();
        if predecessors.len() == 1 {
            let value = self.end(predecessors[0], expression);
            let _old = self.entries.insert((bid, expression), value.clone());
            return value;
        }
        // Cache the provisional phi before reading backedges.
        let index = self.phi_base[&bid] + self.phis.get(&bid).map_or(0, Vec::len);
        let value = Operand::Register {
            rid: RegisterId::arg(bid, index),
            dtype: self.expressions[expression].dtype(),
        };
        self.phis
            .entry(bid)
            .or_default()
            .push((expression, value.clone(), Vec::new()));
        let _old = self.entries.insert((bid, expression), value.clone());
        let args: Vec<_> = predecessors
            .iter()
            .map(|pred| self.end(*pred, expression))
            .collect();
        let distinct: Vec<_> = args.iter().filter(|arg| **arg != value).collect();
        if let Some(first) = distinct.first() {
            if distinct.iter().all(|arg| *arg == *first) {
                let result = (*first).clone();
                let _old = self.entries.insert((bid, expression), result.clone());
                // Retain the provisional slot until all recursive references have
                // been rewritten; the ordinary dead-code pass removes it.
                self.phis.get_mut(&bid).expect("phis")[index - self.phi_base[&bid]].2 = args;
                return result;
            }
        }
        self.phis.get_mut(&bid).expect("phis")[index - self.phi_base[&bid]].2 = args;
        value
    }
}

impl Optimize<FunctionDefinition> for GvnInner {
    fn optimize(&mut self, code: &mut FunctionDefinition) -> bool {
        let before = code.clone();
        let mut predecessors: BTreeMap<_, Vec<_>> =
            code.blocks.keys().map(|bid| (*bid, Vec::new())).collect();
        for (bid, block) in &code.blocks {
            let mut exit = block.exit.clone();
            exit.walk_jump_args(|arg| {
                let preds = predecessors.get_mut(&arg.bid).expect("target");
                if !preds.contains(bid) {
                    preds.push(*bid);
                }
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
        for preds in predecessors.values_mut() {
            preds.retain(|bid| reachable.contains(bid));
        }
        let mut dominators: HashMap<_, _> = reachable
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
                let mut set = reachable.clone();
                for pred in &predecessors[bid] {
                    set.retain(|value| dominators[pred].contains(value));
                }
                let _inserted = set.insert(*bid);
                if set != dominators[bid] {
                    let _old = dominators.insert(*bid, set);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut aliases = HashMap::new();
        // Congruence discovery: canonicalize operands and search only earlier
        // instructions in the block or definitions that dominate this block.
        loop {
            let snapshot = code.blocks.clone();
            let mut changed = false;
            // A phi whose incoming values are congruent has that same value.
            // Inspect edges separately: two arms from one predecessor may pass
            // different arguments to the same destination.
            for (bid, block) in &snapshot {
                if *bid == code.bid_init || !reachable.contains(bid) {
                    continue;
                }
                for aid in 0..block.phinodes.len() {
                    let rid = RegisterId::arg(*bid, aid);
                    if aliases.contains_key(&rid) {
                        continue;
                    }
                    let mut candidates = Vec::new();
                    for pred in &predecessors[bid] {
                        let mut exit = snapshot[pred].exit.clone();
                        exit.walk_jump_args(|arg| {
                            if arg.bid == *bid {
                                let mut value = arg.args[aid].clone();
                                canonical(&mut value, &aliases);
                                if !matches!(&value, Operand::Register { rid: owner, .. } if *owner == rid) {
                                    candidates.push(value);
                                }
                            }
                        });
                    }
                    if let Some(first) = candidates.first() {
                        if candidates.iter().all(|value| value == first) {
                            let _old = aliases.insert(rid, first.clone());
                            changed = true;
                        }
                    }
                }
            }
            for (bid, block) in &mut code.blocks {
                if !reachable.contains(bid) {
                    continue;
                }
                for (iid, instruction) in block.instructions.iter_mut().enumerate() {
                    instruction_operands(instruction, |operand| canonical(operand, &aliases));
                    if !pure(instruction) {
                        continue;
                    }
                    let rid = RegisterId::temp(*bid, iid);
                    if aliases.contains_key(&rid) {
                        continue;
                    }
                    let found = snapshot
                        .iter()
                        .filter(|(owner, _)| dominators[bid].contains(owner))
                        .find_map(|(owner, block)| {
                            block
                                .instructions
                                .iter()
                                .enumerate()
                                .find_map(|(index, other)| {
                                    if owner == bid && index >= iid {
                                        return None;
                                    }
                                    let mut other = other.deref().clone();
                                    instruction_operands(&mut other, |operand| {
                                        canonical(operand, &aliases)
                                    });
                                    if other == **instruction {
                                        let mut value = Operand::Register {
                                            rid: RegisterId::temp(*owner, index),
                                            dtype: instruction.dtype(),
                                        };
                                        canonical(&mut value, &aliases);
                                        Some(value)
                                    } else {
                                        None
                                    }
                                })
                        });
                    if let Some(value) = found {
                        let _old = aliases.insert(rid, value);
                        changed = true;
                    }
                }
                exit_operands(&mut block.exit, |operand| canonical(operand, &aliases));
            }
            if !changed {
                break;
            }
        }
        for block in code.blocks.values_mut() {
            block_operands(block, |operand| canonical(operand, &aliases));
        }
        let mut expressions = Vec::new();
        let mut definitions = HashMap::new();
        let mut generated = HashMap::new();
        let mut gen_sets: HashMap<_, HashSet<usize>> =
            reachable.iter().map(|bid| (*bid, HashSet::new())).collect();
        for (bid, block) in &code.blocks {
            if !reachable.contains(bid) {
                continue;
            }
            for (iid, instruction) in block.instructions.iter().enumerate() {
                if !pure(instruction) {
                    continue;
                }
                let key = expressions
                    .iter()
                    .position(|other| other == instruction.deref())
                    .unwrap_or_else(|| {
                        expressions.push(instruction.deref().clone());
                        expressions.len() - 1
                    });
                let rid = RegisterId::temp(*bid, iid);
                let _old = definitions.insert(rid, key);
                let mut value = Operand::Register {
                    rid,
                    dtype: instruction.dtype(),
                };
                canonical(&mut value, &aliases);
                let _entry = generated.entry((*bid, key)).or_insert(value);
                let _inserted = gen_sets.get_mut(bid).expect("gen").insert(key);
            }
        }
        let universe: HashSet<_> = (0..expressions.len()).collect();
        let mut incoming: HashMap<_, _> =
            reachable.iter().map(|bid| (*bid, HashSet::new())).collect();
        let mut outgoing: HashMap<_, _> = reachable
            .iter()
            .map(|bid| {
                (
                    *bid,
                    if *bid == code.bid_init {
                        gen_sets[bid].clone()
                    } else {
                        universe.clone()
                    },
                )
            })
            .collect();
        loop {
            let mut changed = false;
            for bid in code.blocks.keys().filter(|bid| reachable.contains(bid)) {
                let mut set = if *bid == code.bid_init || predecessors[bid].is_empty() {
                    HashSet::new()
                } else {
                    universe.clone()
                };
                for pred in &predecessors[bid] {
                    set.retain(|key| outgoing[pred].contains(key));
                }
                let _old = incoming.insert(*bid, set.clone());
                set.extend(&gen_sets[bid]);
                if set != outgoing[bid] {
                    let _old = outgoing.insert(*bid, set);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut values = AvailableValues {
            predecessors,
            generated,
            incoming,
            expressions,
            entries: HashMap::new(),
            phis: BTreeMap::new(),
            phi_base: code
                .blocks
                .iter()
                .map(|(bid, block)| (*bid, block.phinodes.len()))
                .collect(),
        };
        // Only materialize a join value when a redundant result is actually used.
        let mut replacements = aliases;
        for block in code.blocks.values_mut() {
            block_operands(block, |operand| {
                let Operand::Register {
                    rid: RegisterId::Temp { bid, iid },
                    ..
                } = operand
                else {
                    return;
                };
                let rid = RegisterId::temp(*bid, *iid);
                let Some(key) = definitions.get(&rid) else {
                    return;
                };
                if values.incoming[bid].contains(key)
                    && values.can_materialize(*bid, *key, &mut HashSet::new())
                {
                    let replacement = values.entry(*bid, *key);
                    if replacement != *operand {
                        let _old = replacements.insert(rid, replacement.clone());
                        *operand = replacement;
                    }
                }
            });
        }
        let mut renumbering = HashMap::new();
        // Discard provisional phis that collapsed to a single incoming value.
        // Renumber only newly created slots; preserve the original phi layout.
        for (bid, phis) in &mut values.phis {
            let mut retained = Vec::new();
            for (key, value, args) in phis.drain(..) {
                let entry = &values.entries[&(*bid, key)];
                if *entry != value {
                    if let Operand::Register { rid, .. } = &value {
                        let _old = replacements.insert(*rid, entry.clone());
                    }
                } else {
                    let renamed = Operand::Register {
                        rid: RegisterId::arg(*bid, values.phi_base[bid] + retained.len()),
                        dtype: value.dtype(),
                    };
                    if renamed != value {
                        if let Operand::Register { rid, .. } = &value {
                            let _old = renumbering.insert(*rid, renamed);
                        }
                    }
                    retained.push((key, value, args));
                }
            }
            *phis = retained;
        }
        for (bid, phis) in &values.phis {
            for (key, _, _) in phis {
                code.blocks
                    .get_mut(bid)
                    .expect("phi block")
                    .phinodes
                    .push(Named::new(None, values.expressions[*key].dtype()));
            }
        }
        for (bid, block) in &mut code.blocks {
            block.exit.walk_jump_args(|arg| {
                if let Some(phis) = values.phis.get(&arg.bid) {
                    let index = values.predecessors[&arg.bid]
                        .iter()
                        .position(|pred| pred == bid)
                        .expect("predecessor");
                    for (_, _, args) in phis {
                        arg.args.push(args[index].clone());
                    }
                }
            });
            block_operands(block, |operand| {
                canonical(operand, &replacements);
                // Apply index compaction simultaneously, after resolving old
                // aliases; new indices can coincide with removed old slots.
                if let Operand::Register { rid, .. } = operand {
                    if let Some(value) = renumbering.get(rid) {
                        *operand = value.clone();
                    }
                }
            });
        }
        *code != before
    }
}
