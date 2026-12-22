//! Incremental rule joins within one immutable snapshot. A firing belongs to
//! the last premise admitted. Only conclusions absent from the index are queued.
use super::{
    Arena, Basis, Fact, Fault, Regime, fact_id,
    rules::{self, Atom, Rule, Slot},
};
use crate::{
    Ground,
    graph::{Edge, Graph, Id, Map, Support, Triple},
};
use std::collections::HashSet;

const MAX_DERIVED: usize = 1 << 18;
const MAX_VISITS: usize = 1 << 24;
const UNSET: Id = Id::MAX;
/// No premise chosen yet.
const OPEN: usize = usize::MAX;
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
    rows: Vec<Edge>,
    subjects: Map<Id, Vec<Edge>>,
    objects: Map<Id, Vec<Edge>>,
}
impl Agenda {
    fn push(&mut self, edge: Edge, owl: bool) {
        self.rows.push(edge);
        if owl {
            self.subjects.entry(edge.row[0]).or_default().push(edge);
            self.objects.entry(edge.row[2]).or_default().push(edge);
        }
    }

    fn candidates<'a>(&'a self, graph: &'a Graph, pattern: Atom, b: &Bindings) -> &'a [Edge] {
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
    supports: Option<Vec<(Triple, &'static str, Vec<usize>)>>,
    left: usize,
}
struct Join<'a> {
    graph: &'a Graph,
    arena: &'a Arena,
    agenda: &'a Agenda,
    rule: &'a Rule,
    latest: usize,
    anchor: usize,
    pending: &'a mut Pending,
    stable: &'a [bool],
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
        let mut best: Option<(usize, &[Edge])> = None;
        for (i, &atom) in self.rule.body.iter().enumerate() {
            if used[i] != OPEN {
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
            for edge in bucket {
                self.pending.remaining =
                    self.pending.remaining.checked_sub(1).ok_or_else(budget)?;
                let Some(next) = unify(self.rule.body[i], edge.row, b) else {
                    continue;
                };
                let id = self.graph.index.fact(edge);
                if (id > self.latest && !self.stable.get(id).copied().unwrap_or(false))
                    || (id == self.latest && i < self.anchor)
                {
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
        // This profile is restricted to RDF triples. In particular a literal
        // object of a ranged property never becomes an RDF subject.
        let terms = &self.graph.terms;
        if !resource(terms.value(row[0])) || !matches!(terms.value(row[1]), Ground::Iri(_)) {
            return Ok(());
        }
        if let Some(supports) = &mut self.pending.supports {
            self.pending.left = self.pending.left.checked_sub(1).ok_or_else(budget)?;
            supports.push((row, rule, premises.to_vec()));
        }
        if self.graph.index.support(&row).is_some() {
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

pub(super) fn run(
    graph: &mut Graph,
    arena: &mut Arena,
    profile: Regime,
    stable: &[bool],
) -> Result<(), Fault> {
    let rules = rules::table(graph, profile);
    let owl = profile == Regime::OwlRl;
    let mut agenda = Agenda::default();
    for f in &arena.facts {
        let row = f.triple.each_ref().map(|t| graph.terms.lookup(t).unwrap());
        agenda.push(*graph.index.edge(&row).unwrap(), owl)
    }
    let mut pending = Pending {
        seen: HashSet::new(),
        facts: Vec::new(),
        remaining: MAX_VISITS,
        supports: arena.supports.as_ref().map(|_| Vec::new()),
        left: (1usize << 20).saturating_sub(arena.supports.as_ref().map_or(0, Vec::len)),
    };
    let mut latest = 0;
    while latest < agenda.rows.len() {
        if stable.get(latest) == Some(&true) {
            latest += 1;
            continue;
        }
        let t = agenda.rows[latest].row;
        for rule in &rules {
            for (anchor, &atom) in rule.body.iter().enumerate() {
                let Some(b) = unify(atom, t, [UNSET; 6]) else {
                    continue;
                };
                let mut used = [OPEN; 4];
                used[anchor] = latest;
                Join {
                    graph,
                    arena,
                    agenda: &agenda,
                    rule,
                    latest,
                    anchor,
                    pending: &mut pending,
                    stable,
                }
                .extend(b, used)?;
            }
        }
        pending.seen.clear();
        for (row, basis) in pending.facts.drain(..) {
            if arena.facts.len() - graph.occurrences.len() >= MAX_DERIVED {
                return Err(budget());
            }
            graph.index.insert(row, Support::Derived(arena.facts.len()));
            arena.facts.push(Fact {
                triple: row.map(|id| graph.terms.value(id).clone()),
                basis,
            });
            agenda.push(*graph.index.edge(&row).unwrap(), owl);
        }
        if let Some(firings) = &mut pending.supports {
            for (row, rule, premises) in firings.drain(..) {
                let conclusion = fact_id(graph, &row).unwrap();
                // Reasserting one's own premise is not a justification.
                if premises.contains(&conclusion) {
                    continue;
                }
                arena.supports.as_mut().unwrap().push(super::Derivation {
                    conclusion,
                    rule,
                    premises,
                });
            }
        }
        latest += 1;
    }
    Ok(())
}
