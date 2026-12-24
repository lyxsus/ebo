use super::{Engine, Env, Value, calls::Args};
use crate::{
    interactive::{Cards, Ranker, Render},
    reason::Fault,
};
use ebo_syntax::Node;
use serde_json::json;
pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "cards" | "rankCards" => (3, &[]),
        "scoreCards" => (2, &[]),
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
    ) -> ebo_modules::Result<Value> {
        let values = args
            .positional
            .iter()
            .map(|n| self.eval(env, n))
            .collect::<ebo_modules::Result<Vec<_>>>()?;
        let error = || Fault::new("U001", format!("invalid arguments for {name}"));
        let result = (|| {
            let report = match (name, values.as_slice()) {
                ("cards", [Value::Watch(w), Value::Iri(scope)]) => {
                    return Ok(Value::Cards(
                        Cards::from_watch(w.clone(), scope.as_str().into())?.into(),
                    ));
                }
                (
                    "cards",
                    [
                        Value::Snapshot(view),
                        Value::Pattern(plan),
                        Value::Iri(scope),
                    ],
                ) => {
                    return Ok(Value::Cards(
                        Cards::new(view.clone(), *plan.clone(), scope.as_str().into())?.into(),
                    ));
                }
                ("scoreCards", [Value::Cards(cards), scores @ Value::Labeled(t)]) => {
                    let (values, _) = super::scoring::score_rows(scores, None)
                        .map_err(|e| Fault::new("U001", e))?;
                    let axis = t.axes()[0].as_ref().ok_or_else(error)?;
                    return Ok(Value::Cards(cards.with_scores(axis, values)?.into()));
                }
                ("rankCards", [Value::Cards(cards), features, Value::List(cols)]) => {
                    let columns = cols
                        .iter()
                        .map(|v| v.as_ground().ok_or_else(error))
                        .collect::<Result<Vec<_>, _>>()?;
                    let ranker = self
                        .live_ranker
                        .as_ref()
                        .map(Ranker::Live)
                        .or_else(|| self.scorer.as_ref().map(|s| Ranker::Fixed(&s.0)));
                    let result = match features {
                        Value::Pattern(plan) => cards.score(ranker, plan, columns, None),
                        Value::Watch(w) => cards.rank_watch(ranker, w.clone(), columns)?,
                        _ => return Err(error()),
                    };
                    return Ok(Value::Cards(result.into()));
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
