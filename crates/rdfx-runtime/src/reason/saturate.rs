//! Incremental rule joins within one immutable snapshot. A firing belongs to
//! the last premise admitted. Only conclusions absent from the index are queued.
use super::{
    Arena, Basis, Fact, Fault, Regime, fact_id,
    rules::{self, Atom, Rule, Slot},
};
use crate::{
    Ground,
    graph::{Graph, Id, Support, Triple},
};
use std::collections::{HashMap, HashSet};

const MAX_DERIVED: usize = 1 << 18;
const MAX_VISITS: usize = 1 << 24;
const UNSET: usize = usize::MAX;
type Bindings = [Id; 6];

fn resolve(slot: Slot, b: &Bindings) -> Option<Id> {
    match slot {
        Slot::Fixed(i) => Some(i),
        Slot::Var(v) if b[v] != UNSET => Some(b[v]),
        _ => None,
    }
}

fn unify(pattern: Atom, row: Triple, mut b: Bindings) -> Option<Bindings> {
    for (slot, id) in pattern.into_iter().zip(row) {
        match slot {
            Slot::Var(i) if b[i] == UNSET => b[i] = id,
            other if resolve(other, &b) != Some(id) => return None,
            _ => (),
        }
    }
    Some(b)
}

// Equality replacement needs lookups without a fixed predicate. These
// additional indexes exist only during OWL saturation.
#[derive(Default)]
struct Agenda {
    rows: Vec<Triple>,
    subjects: HashMap<Id, Vec<Triple>>,
    objects: HashMap<Id, Vec<Triple>>,
}
impl Agenda {
    fn push(&mut self, t: Triple, owl: bool) {
        self.rows.push(t);
        if owl {
            self.subjects.entry(t[0]).or_default().push(t);
            self.objects.entry(t[2]).or_default().push(t);
        }
    }

    fn candidates<'a>(&'a self, graph: &'a Graph, pattern: Atom, b: &Bindings) -> &'a [Triple] {
        let [s, p, o] = pattern.map(|a| resolve(a, b));
        if let Some(p) = p {
            return graph.index.bucket(s, p, o);
        }
        if let Some(s) = s
            && !self.subjects.is_empty()
        {
            return self.subjects.get(&s).map_or(&[], Vec::as_slice);
        }
        if let Some(o) = o
            && !self.objects.is_empty()
        {
            return self.objects.get(&o).map_or(&[], Vec::as_slice);
        }
        &self.rows
    }
}

struct Pending {
    seen: HashSet<Triple>,
    facts: Vec<(Triple, Basis)>,
    remaining: usize,
}
struct Join<'a> {
    graph: &'a Graph,
    arena: &'a Arena,
    agenda: &'a Agenda,
    rule: &'a Rule,
    latest: usize,
    anchor: usize,
    pending: &'a mut Pending,
}

fn budget() -> Fault {
    Fault::new(
        "I002",
        "inference budget exceeded. Narrow the graph or select a smaller profile",
    )
}

impl Join<'_> {
    // The longest rule in the table has four premises.
    fn extend(&mut self, b: Bindings, mut used: [usize; 4]) -> Result<(), Fault> {
        let mut best: Option<(usize, &[Triple])> = None;
        for (i, &atom) in self.rule.body.iter().enumerate() {
            if used[i] != UNSET {
                continue;
            }
            let bucket = self.agenda.candidates(self.graph, atom, &b);
            if bucket.is_empty() {
                return Ok(());
            }
            if best.is_none_or(|(_, old)| bucket.len() < old.len()) {
                best = Some((i, bucket));
            }
        }
        if let Some((i, bucket)) = best {
            for &t in bucket {
                self.pending.remaining =
                    self.pending.remaining.checked_sub(1).ok_or_else(budget)?;
                let Some(next) = unify(self.rule.body[i], t, b) else {
                    continue;
                };
                let id = fact_id(self.graph, &t).unwrap();
                if id > self.latest || (id == self.latest && i < self.anchor) {
                    continue;
                }
                used[i] = id;
                self.extend(next, used)?;
            }
            return Ok(());
        }
        let rule = self.rule.name;
        let premises = &used[..self.rule.body.len()];
        let Some(head) = self.rule.head else {
            return Err(self.arena.conflict(rule, premises));
        };
        let row = head.map(|s| resolve(s, &b).expect("range-restricted rule"));
        if self.graph.index.support(&row).is_some() {
            return Ok(());
        }
        // This profile is restricted to RDF triples. In particular a literal
        // object of a ranged property never becomes an RDF subject.
        let terms = &self.graph.terms;
        if !resource(terms.value(row[0])) || !matches!(terms.value(row[1]), Ground::Iri(_)) {
            return Ok(());
        }
        if self.pending.seen.insert(row) {
            if self.pending.facts.len() >= MAX_DERIVED {
                return Err(budget());
            }
            self.pending.facts.push((
                row,
                Basis::Derived {
                    rule,
                    premises: premises.to_vec(),
                },
            ));
        }
        Ok(())
    }
}

fn resource(t: &Ground) -> bool {
    matches!(t, Ground::Iri(_)) || t.text().starts_with("_:")
}

pub(super) fn run(graph: &mut Graph, arena: &mut Arena, profile: Regime) -> Result<(), Fault> {
    let rules = rules::table(graph, profile);
    let owl = profile == Regime::OwlRl;
    let mut agenda = Agenda::default();
    for &t in &graph.occurrences {
        agenda.push(t, owl)
    }
    let mut pending = Pending {
        seen: HashSet::new(),
        facts: Vec::new(),
        remaining: MAX_VISITS,
    };
    let mut latest = 0;
    while latest < agenda.rows.len() {
        let t = agenda.rows[latest];
        for rule in &rules {
            for (anchor, &atom) in rule.body.iter().enumerate() {
                let Some(b) = unify(atom, t, [UNSET; 6]) else {
                    continue;
                };
                let mut used = [UNSET; 4];
                used[anchor] = latest;
                Join {
                    graph,
                    arena,
                    agenda: &agenda,
                    rule,
                    latest,
                    anchor,
                    pending: &mut pending,
                }
                .extend(b, used)?;
            }
        }
        pending.seen.clear();
        for (row, basis) in pending.facts.drain(..) {
            if arena.0.len() - graph.occurrences.len() >= MAX_DERIVED {
                return Err(budget());
            }
            graph.index.insert(row, Support::Derived(arena.0.len()));
            arena.0.push(Fact {
                triple: row.map(|id| graph.terms.value(id).clone()),
                basis,
            });
            agenda.push(row, owl);
        }
        latest += 1;
    }
    Ok(())
}
