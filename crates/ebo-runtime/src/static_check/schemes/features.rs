//! Graph-bound projections carry keys until a tensor contract materializes
//! their cells. Optional observations need a runtime settlement check.
use super::shapes::Dim;
use super::{Id, Kind, Node, Program, Result, Scope, Types};

impl Types {
    pub(super) fn projected_path(&mut self, source: Id, site: &Node, width: usize) -> Option<Id> {
        if !matches!(&self.nodes[self.root(source)],Some((name,_)) if name=="Path")
            || !self.plan.as_ref()?.copies.contains(site)
        {
            return None;
        }
        let path = self.make("Path", vec![]);
        self.shapes.by_type.insert(
            path,
            vec![
                Dim::Keys(site.first_child()?, None),
                Dim::Keys(site.clone(), Some(width)),
            ],
        );
        Some(path)
    }

    pub(super) fn feature_materialization(
        &mut self,
        result: Id,
        expected: Id,
        dtype: &str,
    ) -> Result<bool> {
        let Some((kind, _)) = &self.nodes[self.root(result)] else {
            return Ok(false);
        };
        let incidence = matches!(kind.as_str(), "Relationship" | "Pattern");
        if !incidence && !matches!(kind.as_str(), "Path" | "FeatureTable" | "FeatureCells") {
            return Ok(false);
        }
        if incidence && dtype != "Bool" {
            return Err("incidence requires boolean cells".into());
        }
        let mut axes = self
            .shape_of(expected)
            .ok_or("missing feature tensor axes")?;
        if axes.len() != 2 {
            return Err("feature tables require two axes".into());
        }
        if kind == "FeatureCells" {
            let (_, args) = self.nodes[self.root(result)].clone().unwrap();
            let elem = self.nodes[expected].as_ref().unwrap().1[0];
            self.unify(args[0], elem)?;
        }
        if let Some(source) = self.shape_of(result) {
            for (axis, actual) in axes.iter_mut().zip(source) {
                if matches!(&*axis,Dim::Opaque(site) if site.text()=="_") {
                    *axis = actual;
                } else {
                    self.shapes.feature_axes(axis, &actual)?;
                }
            }
            self.shapes.by_type.insert(expected, axes);
        }
        self.shapes
            .residuals
            .insert("feature key coverage and cell values require a snapshot".into());
        Ok(true)
    }

    pub(super) fn feature_call(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
        parts: &[Node],
    ) -> Option<Result<Id>> {
        let plan = self.plan.clone()?;
        let rule = plan.transfers.get(n)?.as_str();
        if !matches!(
            rule,
            "features"
                | "completeRows"
                | "fill"
                | "present"
                | "resolveCells"
                | "cellEvidence"
                | "featureChanges"
        ) {
            return None;
        }
        Some((|| {
            let base = parts.first().ok_or("missing feature input")?;
            let table = self.expr(p, m, base, s, d + 1)?;
            let (name, args) = self.nodes[self.root(table)]
                .clone()
                .ok_or("unknown feature domain")?;
            if let ("features", [_, columns]) = (rule, parts) {
                if name != "Path" {
                    return Err("expected a graph-bound path".into());
                }
                let fields = self.expr(p, m, columns, s, d + 1)?;
                if !matches!(&self.nodes[self.root(fields)],Some((k,_)) if k=="Namespace") {
                    return Err("expected a closed projection of feature functions".into());
                }
                let width = plan.fields.get(columns).map(|v| v.len());
                let output = self.make("FeatureTable", vec![]);
                self.shapes.by_type.insert(
                    output,
                    vec![
                        Dim::Keys(base.clone(), None),
                        Dim::Keys(columns.clone(), width),
                    ],
                );
                return Ok(output);
            }
            if !matches!(
                name.as_str(),
                "DenseTensor" | "FeatureCells" | "FeatureTable"
            ) {
                return Err("unknown feature input".into());
            }
            if let ("cellEvidence", [_, row, field]) = (rule, parts) {
                let row = self.expr(p, m, row, s, d + 1)?;
                let field = self.expr(p, m, field, s, d + 1)?;
                let text = self.make("String", vec![]);
                let path = self.make("Path", vec![]);
                let paths = self.make("List", vec![path]);
                // Source, imputation and reason are conditional fields.
                return self.open_record([
                    ("status", text),
                    ("snapshot", text),
                    ("paths", paths),
                    ("row", row),
                    ("field", field),
                ]);
            }
            if let ("featureChanges", [_]) = (rule, parts) {
                let term = self.make("Term", vec![]);
                let pair = self.make("Tuple", vec![term, term]);
                return Ok(self.make("List", vec![pair]));
            }
            let [elem] = args.as_slice() else {
                return Err("missing feature element contract".into());
            };
            let mut shape = self.shape_of(table).ok_or("unknown feature shape")?;
            if shape.len() != 2 {
                return Err("expected a feature matrix".into());
            }
            if let ("completeRows", [_]) = (rule, parts) {
                shape[0] = Dim::Keys(n.clone(), None);
                return Ok(self.tensor_type(*elem, Some(shape)));
            }
            let elem = match (rule, parts) {
                ("present", [_]) => self.make("Bool", vec![]),
                ("fill" | "resolveCells", [_, value]) if value.kind() != Kind::NamedArgument => {
                    let arg = self.expr(p, m, value, s, d + 1)?;
                    if rule == "resolveCells" {
                        let string = self.make("String", vec![]);
                        self.unify(arg, string)?;
                    } else if self.nodes[self.root(arg)].is_none() {
                        return Err("unknown fill default".into());
                    }
                    *elem
                }
                _ => return Err("unsupported feature application".into()),
            };
            let dense = self.tensor_type(elem, Some(shape.clone()));
            if name == "DenseTensor" {
                return Ok(dense);
            }
            let cells = self.make("FeatureCells", vec![elem]);
            self.shapes.by_type.insert(cells, shape);
            self.shapes
                .residuals
                .insert("unresolved observations retain feature cells".into());
            Ok(self.make("IfSettled", vec![dense, cells]))
        })())
    }
}
