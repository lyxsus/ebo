//! Optional corpus check. Remove the conclusions of all three Ebo theories,
//! then rebuild them in order without reading any summary from reflection.
use super::{HashSet, Program, Source, Triple, Value};
use ebo_runtime::{program::offline_call, view::Data};
use std::collections::BTreeMap;

struct Stage {
    replay: &'static str,
    inputs: HashSet<String>,
    outputs: HashSet<String>,
}

pub(super) struct Replay {
    module: Program,
    stages: Vec<Stage>,
    derived: HashSet<String>,
    pub(super) counts: BTreeMap<&'static str, usize>,
}

impl Replay {
    pub(super) fn new() -> Self {
        let module = Program::link(
            Source::new(
                "policy",
                include_str!("../../../../docs/semantic-rules.ebo"),
            ),
            |_, _| panic!("unexpected rule import"),
        )
        .unwrap();
        let mut derived = HashSet::new();
        let mut stages = Vec::new();
        for (theory, replay) in [
            ("constraints", "explainConstraints"),
            ("propagation", "explain"),
            ("effectBindings", "explainBindings"),
        ] {
            let Value::List(clauses) = offline_call(&module, theory, vec![]).unwrap() else {
                panic!("expected clauses for {theory}")
            };
            let mut inputs = HashSet::new();
            let mut outputs = HashSet::new();
            for clause in clauses.iter() {
                let Value::Clause(c) = clause else {
                    panic!("expected a rule in {theory}")
                };
                for [_, predicate, _] in c.body() {
                    inputs.insert(predicate.text().to_owned());
                }
                outputs.insert(c.head()[1].text().to_owned());
            }
            assert!(derived.is_disjoint(&outputs));
            derived.extend(outputs.iter().cloned());
            stages.push(Stage {
                replay,
                inputs,
                outputs,
            });
        }
        Self {
            module,
            stages,
            derived,
            counts: BTreeMap::new(),
        }
    }

    pub(super) fn check(&mut self, path: &std::path::Path, graph: &[Triple]) {
        let reports: HashSet<_> = graph
            .iter()
            .filter(|t| t.predicate.as_str() == "urn:ebo:semantic:v1:effectStatus")
            .map(|t| &t.subject)
            .collect();
        let mut restored = Vec::<Triple>::new();
        for stage in &self.stages {
            let inputs = graph
                .iter()
                .filter(|t| !self.derived.contains(t.predicate.as_str()))
                .chain(&restored)
                .filter(|t| stage.inputs.contains(t.predicate.as_str()))
                .cloned();
            let data = Value::Graph(
                Data::new("premises".into(), ebo_data::Dataset::from_triples(inputs)).into(),
            );
            let entry = stage.replay;
            let Value::Derivation(proof) = offline_call(&self.module, entry, vec![data])
                .unwrap_or_else(|err| panic!("{} {entry}: {err}", path.display()))
            else {
                panic!("missing proof from {entry}")
            };
            // Propagation also proves intermediate results. Reflection publishes
            // summaries only at subjects carrying an explicit effect status.
            let reported = |t: &Triple| {
                stage.outputs.contains(t.predicate.as_str())
                    && (entry != "explain" || reports.contains(&t.subject))
            };
            let expected: HashSet<_> = graph.iter().filter(|t| reported(t)).cloned().collect();
            let actual: HashSet<_> = proof
                .rows()
                .map(|[s, p, o]| Triple::new((*s).clone(), (*p).clone(), (*o).clone()))
                .filter(reported)
                .collect();
            assert!(
                expected == actual,
                "{} {entry} missing {:?}, extra {:?}",
                path.display(),
                expected.difference(&actual).next(),
                actual.difference(&expected).next()
            );
            *self.counts.entry(entry).or_default() += actual.len();
            restored.extend(actual);
        }
    }
}
