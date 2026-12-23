//! Rebase a proof graph by reachability from surviving assertions.
//! Counting direct justifications alone would let cycles support themselves.
//! No rule joins are necessary among retained facts.
use super::{Arena, Derivation, Graph, Support, fact_id};
use std::collections::VecDeque;

impl Arena {
    pub(super) fn reuse(&mut self, graph: &mut Graph, old: &Self) -> Vec<bool> {
        let rules = old.supports.as_ref().unwrap();
        let mut needed: Vec<_> = rules.iter().map(|d| d.premises.len()).collect();
        let mut depends = vec![Vec::new(); old.rows.len()];
        for (i, d) in rules.iter().enumerate() {
            for &p in &d.premises {
                depends[p].push(i);
            }
        }
        // The old fact with the same triple, for each new assertion.
        let mut priors = vec![None; self.rows.len()];
        for (prior, fact) in old.facts().enumerate() {
            if let [Some(s), Some(p), Some(o)] = fact.triple.map(|t| graph.terms.lookup(t))
                && let Some(id) = fact_id(graph, &[s, p, o])
            {
                priors[id] = Some(prior);
            }
        }
        let mut mapping = vec![None; old.rows.len()];
        let mut stable = vec![false; self.rows.len()];
        let mut ready = VecDeque::new();
        for (id, prior) in priors.into_iter().enumerate() {
            if let Some(prior) = prior {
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
                    let id = self.rows.len();
                    let triple = old.fact(d.conclusion).triple;
                    let row = triple.map(|term| graph.term(term.clone()));
                    graph.index.insert(row, Support::Fact(id as u32));
                    self.derive(row, rule, &premises);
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
