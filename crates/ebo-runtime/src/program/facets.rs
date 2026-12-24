//! Facets are operations on a resource. They never consume a member name.
use super::{Engine, Env, Instance, Value, calls::Args};
use crate::view::Data;
use ebo_data::Dataset;
use ebo_modules::Result;
use ebo_syntax::Node;
use oxrdf::GraphName;
use std::rc::Rc;

impl Engine<'_> {
    pub(super) fn resource_data(&mut self, id: Instance) -> Result<Rc<Data>> {
        if let Some(data) = self.datasets.get(&id) {
            return Ok(data.clone());
        }
        let m = self.program.module(self.module_of(id));
        if m.source.archive().is_some() {
            return Err(m.source.error(
                "D001",
                m.root.text_range(),
                "binary archive has no RDF dataset",
            ));
        }
        if let Some(bytes) = m.source.rdf_content() {
            let mut data = Data::load(&m.source.location, bytes)
                .map_err(|e| m.source.error("D001", m.root.text_range(), e))?;
            data.source.push_str(&format!(" instance {id}"));
            let data = Rc::new(data);
            self.datasets.insert(id, data.clone());
            return Ok(data);
        }
        let dataset = Dataset::extract_at(
            &m.parse,
            m.parent.map(|_| m.root.text_range()),
            &m.source.resource_iri,
        )
        .map_err(|d| m.source.diagnostic(d))?;
        let data = Rc::new(Data::new(
            format!(
                "{}@{} instance {id}",
                m.source.site(m.root.text_range()),
                m.digest
            ),
            dataset,
        ));
        self.datasets.insert(id, data.clone());
        Ok(data)
    }
    pub(super) fn data_arg(&mut self, env: &Env, node: &Node) -> Result<Rc<Data>> {
        match self.eval(env, node)? {
            Value::Module(id) => self.resource_data(id),
            Value::Graph(data) => Ok(data),
            v => Err(self.error(
                env,
                node,
                "P001",
                format!("expected a graph or dataset resource, got {}", v.kind()),
            )),
        }
    }

    pub(super) fn facet(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> Result<Value> {
        let source = &args.positional[0];
        match name {
            "dataset" => {
                let mut data = self.data_arg(env, source)?;
                for item in &args.positional[1..] {
                    let other = self.data_arg(env, item)?;
                    if !Rc::ptr_eq(&data, &other) {
                        data = Rc::new(data.merge_dataset(&other));
                    }
                }
                Ok(Value::Graph(data))
            }
            "selectGraph" => {
                let data = self.data_arg(env, source)?;
                let graph = if let Some(selector) = args.positional.get(1) {
                    let Value::Iri(iri) = self.eval(env, selector)? else {
                        return Err(self.error(
                            env,
                            selector,
                            "D004",
                            "expected a named graph IRI",
                        ));
                    };
                    GraphName::NamedNode((*iri).clone())
                } else {
                    GraphName::DefaultGraph
                };
                data.select_graph(&graph)
                    .map(|g| Value::Graph(Rc::new(g)))
                    .ok_or_else(|| self.error(env, node, "D004", format!("unknown graph {graph}")))
            }
            "exports" => match self.eval(env, source)? {
                Value::Module(id) => {
                    let module = self.program.module(self.module_of(id));
                    let mut keys = module
                        .exports()
                        .map(str::to_owned)
                        .collect::<std::collections::BTreeSet<String>>();
                    if let Some(archive) = module.source.archive() {
                        keys.extend(archive.tensors().keys().cloned())
                    }
                    Ok(Value::Projection(Rc::new(Value::Module(id)), keys.into()))
                }
                v @ (Value::Projection(..)
                | Value::Native(ebo_modules::standard::Native::Namespace(_))) => Ok(v),
                _ => Err(self.error(env, node, "M007", "exports requires a module or namespace")),
            },
            "syntax" => {
                let Value::Module(id) = self.eval(env, source)? else {
                    return Err(self.error(env, node, "M007", "syntax requires an Ebo resource"));
                };
                let m = self.program.module(self.module_of(id));
                if m.source.archive().is_some() || m.source.rdf_content().is_some() {
                    return Err(self.error(env, node, "M007", "expected an Ebo syntax resource"));
                }
                Ok(Value::ResourceSyntax(Rc::new(
                    crate::syntax_graph::ResourceSyntax::new(m.root.clone(), m.digest.clone()),
                )))
            }
            _ => unreachable!(),
        }
    }
}
