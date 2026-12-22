//! Evidence-preserving reuse for closed, pointwise, keyed predictors.
//! Discover row transport structurally. Cache numerical outputs only, never
//! the input revision, graph witnesses, user actions or display state.
use super::{
    Engine, Env, Value,
    calls::Args,
    labeled::{self, Labeled},
    session,
};
use crate::{
    Ground,
    capability::{Decision, Status},
    tensor::Axis,
};
use ebo_binary::{Scalar, Tensor};
use ebo_modules::{ModuleId, Program, Result, standard};
use ebo_syntax::{Kind, Node};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap},
    rc::Rc,
};

#[derive(Default)]
pub(super) struct Cache {
    entries: HashMap<String, (Tensor, Option<Rc<Axis>>)>,
    size: usize,
}

fn portable_parameters(p: &Value) -> bool {
    match p {
        Value::Record(fields) => fields.values().all(portable_parameters),
        Value::Labeled(x) => {
            x.axes().iter().flatten().all(|a| a.snapshot() == "local") && x.features.is_none()
        }
        Value::Dense(_) => true,
        _ => false,
    }
}
fn column(p: &Value, root: &str, n: &Node) -> bool {
    if n.kind() != Kind::Reference {
        return false;
    }
    let t = n.first_token().unwrap();
    let mut parts = t.text().split("::");
    if parts.next() != Some(root) {
        return false;
    }
    let mut v = p;
    for label in parts {
        let Value::Record(fields) = v else {
            return false;
        };
        let Some(field) = fields.get(label) else {
            return false;
        };
        v = field
    }
    matches!(v,Value::Labeled(t) if matches!(t.shape(),[_,_]))
}
fn pointwise(
    program: &Program,
    m: ModuleId,
    params: &Value,
    n: &Node,
    names: [&str; 2],
    fuel: &mut usize,
) -> bool {
    let Some(next) = fuel.checked_sub(1) else {
        return false;
    };
    *fuel = next;
    let Some(first) = n.first_child() else {
        return n.kind() == Kind::Reference && n.first_token().unwrap().text() == names[1];
    };
    match n.kind() {
        Kind::Group => pointwise(program, m, params, &first, names, fuel),
        Kind::Binary if n.children_with_tokens().any(|t| t.kind() == Kind::At) => {
            column(params, names[0], &n.last_child().unwrap())
                && pointwise(program, m, params, &first, names, fuel)
        }
        Kind::Call
            if n.children().count() == 2
                && first.kind() == Kind::Reference
                && matches!(
                    program.native(m, &first).as_deref(),
                    Some("silu" | "gelu" | "sigmoid" | "tanh" | "relu")
                ) =>
        {
            pointwise(program, m, params, &n.last_child().unwrap(), names, fuel)
        }
        _ => false,
    }
}

impl Engine<'_> {
    fn score_plan(
        &self,
        f: &Value,
        p: &Value,
        x: &Labeled,
        context: Option<&Value>,
    ) -> (Decision, Option<String>) {
        let mut can = Decision::ask("transport numerical scores to the current row axis");
        if !self.fusion || self.ad_depth > 0 || self.device.is_some() || self.dense_metal {
            return (
                can.stop(
                    Status::Blocked,
                    "reference, device or differentiation context requires a direct call",
                ),
                None,
            );
        }
        let Value::Function(instance, id) = f else {
            return (can.stop(Status::Unresolved, "opaque predictor"), None);
        };
        let b = self.program.binding(*id);
        let args = b.parameters();
        let [a, r] = args.as_slice() else {
            return (
                can.stop(Status::Refuted, "expected parameters and inputs"),
                None,
            );
        };
        let mut fuel = 96;
        if self.program.module(b.owner).parent.is_some()
            || !portable_parameters(p)
            || x.axes()[1].as_ref().is_none_or(|k| k.snapshot() != "local")
            || b.annotation().is_some()
            || args
                .iter()
                .any(|t| t.parent().unwrap().first_child().is_some())
            || b.statement
                .children()
                .filter(|n| n.kind() == Kind::Parameters)
                .count()
                != 1
            || !pointwise(
                self.program,
                b.owner,
                p,
                &b.body().unwrap(),
                [a.text(), r.text()],
                &mut fuel,
            )
        {
            return (
                can.stop(
                    if fuel == 0 {
                        Status::Exhausted
                    } else {
                        Status::Unresolved
                    },
                    "no proof of a closed pointwise map with fixed weights",
                ),
                None,
            );
        }
        let fingerprint = || -> std::result::Result<String, String> {
            let rows = x.axes()[0].as_ref().unwrap();
            let fields = x.axes()[1].as_ref().unwrap();
            let numeric = x.positional()?;
            session::digest(&(
                "ebo-score/1/cpu-native",
                standard::REVISION,
                instance,
                id,
                &self.program.module(b.owner).digest,
                session::wire(p)?,
                rows.space(),
                rows.keys().iter().map(Ground::text).collect::<Vec<_>>(),
                session::wire(&Value::Axis(fields.clone()))?,
                numeric.dtype().to_string(),
                numeric.shape(),
                numeric.bytes().sha256(),
                x.features.as_ref().map(|t| t.scoring_context()),
                context.map(session::wire).transpose()?,
            ))
        };
        let key = match fingerprint() {
            Ok(k) => k,
            Err(e) => return (can.stop(Status::Unresolved, e), None),
        };
        can.dependencies.push(format!(
            "{}@{}",
            self.program.site(*id),
            self.program.module(b.owner).digest
        ));
        can.dependencies.push(key.clone());
        can.assumptions.push(
            "same CPU operation order, weights, typed feature bytes, keys and scoring context"
                .into(),
        );
        (can.establish("pointwise row transport","right multiplication by local weights and unary elementwise operators preserve the driving axis"),Some(key))
    }
    pub(super) fn keyed_scores(&mut self, env: &Env, node: &Node, args: &Args) -> Result<Value> {
        let f = self.eval(env, &args.positional[0])?;
        let p = self.eval(env, &args.positional[1])?;
        let input = self.eval(env, &args.positional[2])?;
        let context = args
            .named
            .get("context")
            .map(|n| self.eval(env, n))
            .transpose()?;
        let program = self.program;
        let owner = self.module_of(env.instance);
        let bad = |e: String| program.error(owner, node, "N006", e);
        let Value::Labeled(x) = &input else {
            if let Value::Cells(c) = &input {
                return Err(bad(c.unsettled()));
            }
            return Err(bad("expected a complete keyed input matrix".into()));
        };
        let [Some(rows), Some(_)] = x.axes().as_slice() else {
            return Err(bad("scores require keyed row and column axes".into()));
        };
        if rows.keys().iter().any(|k| !matches!(k, Ground::Iri(_))) {
            return Err(bad("ranking requires stable IRI keys".into()));
        }
        let (mut plan, key) = self.score_plan(&f, &p, x, context.as_ref());
        let hit = key.as_ref().and_then(|k| self.score_cache.entries.get(k));
        let reused = hit.is_some();
        let scores = if let Some((data, out)) = hit {
            labeled::wrap(data.clone(), vec![Some(rows.clone()), out.clone()]).map_err(bad)?
        } else {
            let args = Args {
                positional: args.positional[1..].to_vec(),
                named: BTreeMap::new(),
            };
            self.invoke(env, node, f, &args, Some(vec![p, input.clone()]))?
        };
        let (values, data) = score_rows(&scores, Some(rows)).map_err(bad)?;
        if !reused
            && let Some(key) = key
            && self.score_cache.size + data.len() <= super::neural::LIMIT
            && self.score_cache.entries.len() < 1024
            && let Value::Labeled(output) = &scores
            && output.features.is_none()
            && output.axes()[1]
                .as_ref()
                .is_some_and(|a| a.snapshot() == "local")
        {
            self.score_cache.size += data.len();
            self.score_cache
                .entries
                .insert(key, (data, output.axes()[1].clone()));
        }
        let mut ordered = values.into_iter().collect::<Vec<_>>();
        ordered.sort_by(|(a, x), (b, y)| y.partial_cmp(x).unwrap().then(a.cmp(b)));
        let ids = |n| {
            Value::List(
                ordered
                    .iter()
                    .take(n)
                    .map(|(k, _)| super::traversal::scalar(k))
                    .collect(),
            )
        };
        let tied = ordered.first().map_or(0, |(_, top)| {
            ordered.iter().take_while(|(_, v)| v == top).count()
        });
        let calls = usize::from(!reused);
        plan.estimated_calls = Some(calls);
        let decision = json!({"reuse":plan,"calls":calls,"reused":reused,"rows":ordered.len(),"snapshot":rows.snapshot()});
        Ok(Value::Record(
            BTreeMap::from([
                ("scores".into(), scores),
                ("order".into(), ids(ordered.len())),
                ("leaders".into(), ids(tied)),
                ("execution".into(), Value::Interaction(Rc::new(decision))),
            ])
            .into(),
        ))
    }
}
pub(super) fn score_rows(
    value: &Value,
    required: Option<&Rc<Axis>>,
) -> std::result::Result<(BTreeMap<Ground, f64>, Tensor), String> {
    let Value::Labeled(scores) = value else {
        return Err("a predictor must return a keyed score tensor".into());
    };
    let [Some(row), Some(_)] = scores.axes().as_slice() else {
        return Err("expected a keyed [rows, outcome] result".into());
    };
    if required.is_some_and(|a| a != row) || scores.shape()[1] != 1 || !scores.dtype().float() {
        return Err(
            "scores require exactly one float per original row on the same snapshot".into(),
        );
    }
    let t = scores.positional()?;
    let mut scores = BTreeMap::new();
    for (i, key) in row.keys().iter().enumerate() {
        let Scalar::Float(number) = t.get(i)? else {
            return Err("expected floating scores".into());
        };
        if !number.is_finite() {
            return Err(format!("nonfinite score for {}", key.text()));
        }
        scores.insert(key.clone(), number);
    }
    Ok((scores, t))
}
