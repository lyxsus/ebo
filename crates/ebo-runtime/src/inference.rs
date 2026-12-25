use crate::graph::{Graph, Id, Support, Triple};
use ebo_core::{Pattern, Port, Profile};
use oxrdf::vocab::rdf;
use std::collections::{HashMap, HashSet, VecDeque};

/// Each target shares one successor edge per reachable class. We can prove
/// membership on demand without copying a whole path into each result.
#[derive(Default)]
pub(crate) struct Paths {
    next: HashMap<Id, HashMap<Id, usize>>,
}

impl Paths {
    pub fn build(graph: &mut Graph, pattern: &Pattern, profile: Profile) -> Self {
        let mut paths = Self::default();
        if profile == Profile::None {
            return paths;
        }
        let mut targets = HashSet::new();
        for atom in pattern.atoms() {
            if atom.predicate.value.as_str() != rdf::TYPE.as_str() {
                continue;
            }
            match &atom.object.value {
                Port::Constant(class) => targets.extend(graph.terms.lookup(class)),
                Port::Slot(_) => {
                    // One forward traversal covers every target and hint.
                    // A reverse walk per class would duplicate long prefixes.
                    Self::all_classes(graph);
                    return paths;
                }
            }
        }
        for hint in pattern.columns().iter().filter_map(|c| c.hint.as_ref()) {
            targets.extend(graph.terms.id(&hint.value));
        }
        for target in targets {
            paths.add_target(graph, target);
        }
        paths
    }

    pub(crate) fn all_classes(graph: &mut Graph) {
        let mut up: HashMap<Id, Vec<(Id, usize)>> = HashMap::new();
        for edge in graph.index.bucket(None, graph.subclass, None).slice() {
            if let Support::Asserted(origins) = graph.index.source(edge) {
                up.entry(edge.row[0])
                    .or_default()
                    .push((edge.row[2], origins[0]));
            }
        }
        let mut seeds: Vec<_> = graph
            .index
            .bucket(None, graph.rdf_type, None)
            .slice()
            .iter()
            .map(|edge| edge.row)
            .collect();
        // BFS in forward lexical order gives the same canonical shortest
        // path as the fixed-target traversal, including on diamonds.
        seeds.sort_unstable_by_key(|row| graph.terms.value(row[2]));
        for edges in up.values_mut() {
            edges.sort_unstable_by_key(|&(parent, _)| graph.terms.value(parent));
        }
        let mut queue = VecDeque::from(seeds);
        while let Some([s, p, class]) = queue.pop_front() {
            if let Some(edges) = up.get(&class) {
                for &(parent, edge) in edges {
                    let row = [s, p, parent];
                    if graph.index.support(&row).is_none() {
                        graph.index.insert(row, Support::FromSubject { edge });
                        queue.push_back(row);
                    }
                }
            }
        }
    }

    fn add_target(&mut self, graph: &mut Graph, target: Id) {
        let mut distance = HashMap::from([(target, 0usize)]);
        let mut todo = VecDeque::from([target]);
        let mut next: HashMap<Id, usize> = HashMap::new();
        let mut starts = HashMap::new();
        while let Some(parent) = todo.pop_front() {
            let level = distance[&parent];
            for row in graph
                .index
                .bucket(None, graph.rdf_type, Some(parent))
                .slice()
            {
                // Never seed another target with an inherited membership.
                if let Support::Asserted(origins) = graph.index.source(row) {
                    let choice = (level, graph.terms.value(parent), origins[0]);
                    let best = starts.entry(row.row[0]).or_insert(choice);
                    *best = choice.min(*best);
                }
            }
            for edge in graph
                .index
                .bucket(None, graph.subclass, Some(parent))
                .slice()
            {
                let child = edge.row[0];
                let Support::Asserted(origins) = graph.index.source(edge) else {
                    continue;
                };
                if let Some(&known) = distance.get(&child) {
                    // Break equal-length ties by the forward path's first
                    // different IRI, independently of the Turtle event order.
                    if level + 1 == known {
                        let previous = graph.occurrences[next[&child]][2];
                        if graph.terms.value(parent) < graph.terms.value(previous) {
                            next.insert(child, origins[0]);
                        }
                    }
                } else {
                    distance.insert(child, level + 1);
                    next.insert(child, origins[0]);
                    todo.push_back(child);
                }
            }
        }
        for (subject, (level, _, first)) in starts {
            if level > 0 {
                graph.index.insert(
                    [subject, graph.rdf_type, target],
                    Support::FromTarget { first },
                );
            }
        }
        self.next.insert(target, next);
    }

    pub fn path(&self, graph: &Graph, mut row: Triple) -> Vec<usize> {
        let mut path = Vec::new();
        loop {
            match graph.index.support(&row).expect("matched row") {
                Support::Asserted(origins) => {
                    path.push(origins[0]);
                    path.reverse();
                    return path;
                }
                Support::Fact(_) => unreachable!("materialized views use the proof arena"),
                Support::FromSubject { edge } => {
                    path.push(*edge);
                    row[2] = graph.occurrences[*edge][0];
                }
                Support::FromTarget { first } => {
                    path.push(*first);
                    let target = row[2];
                    let mut class = graph.occurrences[*first][2];
                    while class != target {
                        let edge = self.next[&target][&class];
                        path.push(edge);
                        class = graph.occurrences[edge][2];
                    }
                    return path;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Observation;
    use ebo_core::prepare;
    use ebo_syntax::{Entry, parse};
    use std::fmt::Write;

    #[test]
    fn a_chain_shares_links_in_the_direction_of_the_query() {
        let mut ttl = String::from("@prefix : <urn:x:> . :s a :C0 .");
        for i in 0..1500 {
            writeln!(
                ttl,
                ":C{i} <http://www.w3.org/2000/01/rdf-schema#subClassOf> :C{} .",
                i + 1
            )
            .unwrap();
        }
        let run = |body: &str, key: &str| {
            let source = format!(
                r#":: = <urn:x:>. ctx = snapshot(load("graph.ttl"), infer: subclass).
                why(match(ctx, pattern(?x) {{ {body} }}), x: {key})."#
            );
            let request = prepare(&parse(&source, Entry::Program)).unwrap();
            let view = Observation::from_turtle(&request, ttl.as_bytes()).unwrap();
            let proof = view.explain(request.selected()).remove(0);
            assert!(view.verify(request.selected(), &proof));
            assert_eq!(proof.paths[0].len(), 1501);
            view
        };
        let fixed = run("?x: C1500.", "s");
        let variable = run("s: ?x.", "C1500");
        let type_rows = |view: &Observation| {
            let graph = &view.revision.graph;
            graph.index.bucket(None, graph.rdf_type, None).len()
        };
        assert_eq!(type_rows(&fixed), 2);
        assert_eq!(fixed.revision.paths.next.len(), 1);
        assert_eq!(
            fixed.revision.paths.next.values().next().unwrap().len(),
            1500
        );
        assert_eq!(type_rows(&variable), 1501);
        assert!(variable.revision.paths.next.is_empty());
    }
}
