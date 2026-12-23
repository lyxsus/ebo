//! Dataset isomorphism includes the catalogue, even blank names of empty graphs.
//! Factor each record into its fixed RDF terms and its ordered blank-node slots.
//! A single bijection must match every slot in every record.
use crate::Dataset;
use indexmap::IndexSet;
use oxrdf::{
    BlankNodeRef, GraphNameRef, LiteralRef, NamedNodeRef, NamedOrBlankNodeRef, TermRef, TripleRef,
};
use std::collections::HashMap;

#[derive(Clone, PartialEq, Eq, Hash)]
enum Part<'a> {
    Default,
    Iri(NamedNodeRef<'a>),
    Value(LiteralRef<'a>),
    Blank,
    Quote,
}

type Group = IndexSet<Vec<usize>>;
type Rows<'a> = HashMap<Vec<Part<'a>>, Group>;

#[derive(Default, Clone)]
struct Record<'a> {
    shape: Vec<Part<'a>>,
    slots: Vec<usize>,
}

impl<'a> Record<'a> {
    fn blank(&mut self, ids: &mut IndexSet<BlankNodeRef<'a>>, blank: BlankNodeRef<'a>) {
        self.shape.push(Part::Blank);
        self.slots.push(ids.insert_full(blank).0);
    }

    fn triple(&mut self, ids: &mut IndexSet<BlankNodeRef<'a>>, triple: TripleRef<'a>) {
        match triple.subject {
            NamedOrBlankNodeRef::NamedNode(n) => self.shape.push(Part::Iri(n)),
            NamedOrBlankNodeRef::BlankNode(b) => self.blank(ids, b),
        }
        self.shape.push(Part::Iri(triple.predicate));
        match triple.object {
            TermRef::NamedNode(n) => self.shape.push(Part::Iri(n)),
            TermRef::Literal(l) => self.shape.push(Part::Value(l)),
            TermRef::BlankNode(b) => self.blank(ids, b),
            TermRef::Triple(inner) => {
                self.shape.push(Part::Quote);
                self.triple(ids, inner.into());
            }
        }
    }

    fn insert(self, rows: &mut Rows<'a>) {
        rows.entry(self.shape).or_default().insert(self.slots);
    }
}

fn rows(dataset: &Dataset) -> Rows<'_> {
    let mut ids = IndexSet::new();
    let mut rows = Rows::new();
    for (name, graph) in dataset.graphs() {
        let mut header = Record::default();
        match name.as_ref() {
            GraphNameRef::DefaultGraph => header.shape.push(Part::Default),
            GraphNameRef::NamedNode(n) => header.shape.push(Part::Iri(n)),
            GraphNameRef::BlankNode(b) => header.blank(&mut ids, b),
        }
        for t in graph.triples() {
            let mut row = header.clone();
            row.triple(&mut ids, t);
            row.insert(&mut rows);
        }
        header.insert(&mut rows);
    }
    debug_assert_eq!(ids.len(), dataset.blank_count());
    rows
}

impl Dataset {
    /// Exact equality up to one global renaming of blank nodes. Ignores source
    /// occurrence counts, spelling and order. The common writer round trip is
    /// linear in the record size. Reordered symmetric graphs may require search.
    pub fn is_isomorphic_to(&self, other: &Self) -> bool {
        if self.blank_count() != other.blank_count()
            || self.graphs().len() != other.graphs().len()
            || self.triple_count() != other.triple_count()
        {
            return false;
        }
        let left = rows(self);
        let right = rows(other);
        // First-occurrence numbering already gives a candidate bijection.
        if left == right {
            return true;
        }
        let mut constraints = Vec::new();
        for (shape, records) in &left {
            let Some(candidates) = right.get(shape) else {
                return false;
            };
            if records.len() != candidates.len() {
                return false;
            }
            for slots in records.iter().filter(|s| !s.is_empty()) {
                constraints.push((slots.as_slice(), candidates));
            }
        }
        // Equal total sizes and an injective renaming ensure full coverage.
        constraints.sort_by_key(|(_, candidates)| candidates.len());
        matches(&constraints, self.blank_count())
    }
}

// Iterative search with rollback. No recursion on graph size or cyclic data.
// Fully bound records are set lookups, even for a very common predicate.
fn matches(constraints: &[(&[usize], &Group)], count: usize) -> bool {
    let mut mapping = vec![None; count];
    let mut used = vec![false; count];
    let mut trail: Vec<usize> = Vec::new();
    let mut stack = Vec::new();
    let mut next = 0;
    while let Some(&(slots, candidates)) = constraints.get(stack.len()) {
        let start = trail.len();
        let matched = if next == candidates.len() {
            false
        } else if let Some(bound) = slots
            .iter()
            .map(|&s| mapping[s])
            .collect::<Option<Vec<_>>>()
        {
            next = candidates.len();
            candidates.contains(&bound)
        } else {
            let mut found = false;
            while next < candidates.len() {
                let candidate = &candidates[next];
                next += 1;
                if slots.iter().zip(candidate).all(|(&a, &b)| {
                    if let Some(existing) = mapping[a] {
                        return existing == b;
                    }
                    if used[b] {
                        return false;
                    }
                    mapping[a] = Some(b);
                    used[b] = true;
                    trail.push(a);
                    true
                }) {
                    found = true;
                    break;
                }
                for a in trail.drain(start..) {
                    used[mapping[a].take().unwrap()] = false;
                }
            }
            found
        };
        if matched {
            stack.push((start, next));
            next = 0;
        } else if let Some((checkpoint, resume)) = stack.pop() {
            for a in trail.drain(checkpoint..) {
                used[mapping[a].take().unwrap()] = false;
            }
            next = resume;
        } else {
            return false;
        }
    }
    true
}
