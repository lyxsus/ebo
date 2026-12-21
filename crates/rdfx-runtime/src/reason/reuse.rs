//! Rebase a proof graph by reachability from surviving assertions.
//! Counting direct justifications alone would let cycles support themselves.
//! No rule joins are necessary among retained facts.
use super::{Arena, Basis, Derivation, Fact, Graph, Support};
use std::collections::{HashMap, VecDeque};

impl Arena {
    pub(super) fn reuse(&mut self, graph: &mut Graph, old: &Self) -> Vec<bool> {
        let rules = old.supports.as_ref().unwrap();
        let mut needed: Vec<_> = rules.iter().map(|d| d.premises.len()).collect();
        let mut depends = vec![Vec::new(); old.facts.len()];
        for (i, d) in rules.iter().enumerate() {
            for &p in &d.premises {
                depends[p].push(i);
            }
        }
        let old_index: HashMap<_, _> = old
            .facts
            .iter()
            .enumerate()
            .map(|(i, f)| (&f.triple, i))
            .collect();
        let mut mapping = vec![None; old.facts.len()];
        let mut stable = vec![false; self.facts.len()];
        let mut ready = VecDeque::new();
        for (id, f) in self.facts.iter().enumerate() {
            if let Some(&prior) = old_index.get(&f.triple) {
                mapping[prior] = Some(id);
                stable[id] = true;
                ready.push_back(prior);
            }
        }
        while let Some(prev) = ready.pop_front() {
            for &i in &depends[prev] {
                needed[i] -= 1;
                if needed[i] != 0 {
                    continue;
                }
                let d = &rules[i];
                let premises: Vec<_> = d.premises.iter().map(|&p| mapping[p].unwrap()).collect();
                let rule = d.rule;
                let conclusion = if let Some(id) = mapping[d.conclusion] {
                    id
                } else {
                    let id = self.facts.len();
                    let triple = old.facts[d.conclusion].triple.clone();
                    graph.index.insert(
                        triple.each_ref().map(|g| graph.terms.add(g.clone())),
                        Support::Derived(id),
                    );
                    self.facts.push(Fact {
                        triple,
                        basis: Basis::Derived {
                            rule,
                            premises: premises.clone(),
                        },
                    });
                    mapping[d.conclusion] = Some(id);
                    stable.push(true);
                    ready.push_back(d.conclusion);
                    id
                };
                self.supports.as_mut().unwrap().push(Derivation {
                    conclusion,
                    rule,
                    premises,
                });
            }
        }
        self.reused = stable.iter().filter(|&&known| known).count();
        stable
    }
}
