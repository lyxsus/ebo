use super::{Engine, Env, Value, calls::Args};
use crate::{
    interactive::{Cards, Render},
    reason::Fault,
};
use rdfx_syntax::Node;
use serde_json::json;
pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "cards" | "rankCards" => (3, &[]),
        "selectCard" | "diff" | "diffByKey" | "recheck" => (2, &[]),
        _ => return None,
    })
}

impl Engine<'_> {
    pub(super) fn cards(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> rdfx_modules::Result<Value> {
        let values = args
            .positional
            .iter()
            .map(|n| self.eval(env, n))
            .collect::<rdfx_modules::Result<Vec<_>>>()?;
        let error = || Fault::new("U001", format!("invalid arguments for {name}"));
        let result = (|| {
            let report = match (name, values.as_slice()) {
                (
                    "cards",
                    [
                        Value::Snapshot(view),
                        Value::Pattern(plan),
                        Value::Iri(scope),
                    ],
                ) => {
                    return Ok(Value::Cards(
                        Cards::new(view.clone(), plan.clone(), scope.as_str().into())?.into(),
                    ));
                }
                (
                    "rankCards",
                    [
                        Value::Cards(cards),
                        Value::Pattern(features),
                        Value::List(cols),
                    ],
                ) => {
                    let columns = cols
                        .iter()
                        .map(|v| v.as_ground().ok_or_else(error))
                        .collect::<Result<Vec<_>, _>>()?;
                    return Ok(Value::Cards(
                        cards
                            .rank_or_fallback(self.scorer.as_ref().map(|s| &s.0), features, columns)
                            .into(),
                    ));
                }
                ("selectCard", [Value::Cards(cards), Value::List(parts)]) => {
                    let key = parts
                        .iter()
                        .map(|p| {
                            if let Value::Iri(i) = p {
                                Ok(i.as_str().to_string())
                            } else {
                                Err(error())
                            }
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    cards.select(&key)?;
                    return Ok(Value::Selection(cards.clone(), key.into()));
                }
                ("diffByKey", [Value::Cards(a), Value::Cards(b)]) => {
                    json!(a.render().diff(b.render())?)
                }
                ("diff", [Value::Rows(a), Value::Rows(b)]) => {
                    if a.columns != b.columns {
                        return Err(error());
                    }
                    json!(Render::from_rows("left", &[], a)?.diff(&Render::from_rows(
                        "right",
                        &[],
                        b
                    )?)?)
                }
                ("recheck", [Value::Selection(card, key), Value::Snapshot(next)]) => {
                    card.recheck(key, next.clone())?
                }
                _ => return Err(error()),
            };
            Ok(Value::Interaction(report.into()))
        })();
        result.map_err(|e| self.fault(env, node, e))
    }
}
