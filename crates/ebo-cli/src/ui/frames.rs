//! An application can attach presentation data to a card set without
//! obtaining any host privileges. Inspect and check the keyed data here.
use super::{Cards, Json, Ranker, Render, Result, Value, details, explain, host, results};
use serde_json::json;
use std::rc::Rc;

pub(super) struct Frame {
    pub render: Render,
    pub info: Json,
    pub cards: Option<Rc<Cards>>,
    pub action: Option<String>,
}

impl Frame {
    fn read(value: Value, ranker: Option<Ranker<'_>>, html: bool) -> Result<Self> {
        let (value, record) = match value {
            Value::Record(mut fields) => (
                fields.remove("cards").ok_or("screen needs cards")?,
                Some(fields),
            ),
            other => (other, None),
        };
        let mut action = None;
        let (render, fresh, cards, mut info) = match value {
            Value::Watch(w) if record.is_none() => {
                let base = w.view().identity();
                let expected = w.verified_rows().map_err(explain)?;
                (
                    Render::from_rows(base, &[], &w.current()).map_err(explain)?,
                    Render::from_rows(base, &[], &expected).map_err(explain)?,
                    None,
                    details(&w.current(), None, Some(&w), None, html),
                )
            }
            Value::Cards(c) => {
                let detail = details(&c.rows(), Some(c.scope()), c.watch(), Some(&c), html);
                (
                    c.render().clone(),
                    c.rebuild_with(ranker).map_err(explain)?,
                    Some(c),
                    detail,
                )
            }
            _ => return Err("history items must be watches, cards or screen records".into()),
        };
        if render != fresh {
            return Err("display differs from a fresh render".into());
        }
        if let Some(fields) = record {
            let cards = cards.as_ref().ok_or("screen needs cards")?;
            if let Some(a) = fields.get("action") {
                let Value::Iri(predicate) = a else {
                    return Err("screen action must be an IRI".into());
                };
                action = Some(predicate.as_str().to_owned());
                info["action"] = json!(action);
            }
            if let Some(d) = fields.get("details") {
                let Value::Mapped(axis, values) = d else {
                    return Err("screen details must be keyed by the card subject".into());
                };
                cards.check_details(axis).map_err(explain)?;
                if values.len() != axis.keys().len() {
                    return Err("wrong number of screen details".into());
                }
                let mut items = Vec::new();
                for (key, v) in axis.keys().iter().zip(values.iter()) {
                    let Value::Record(fields) = v else {
                        return Err("expected card detail record".into());
                    };
                    let id = key.text();
                    if let Some(label) = fields.get("key")
                        && results::json_value(label) != id
                    {
                        return Err("detail key disagrees with its driving axis".into());
                    }
                    items.push(json!({"key":[cards.scope(),id],"fields":results::json_value(v)}));
                }
                info["details"] = json!(items);
            }
            for key in [
                "title",
                "caption",
                "policyRevision",
                "pairs",
                "leaders",
                "execution",
            ] {
                if let Some(v) = fields.get(key) {
                    info[key] = results::json_value(v)
                }
            }
        }
        Ok(Self {
            render,
            info,
            cards,
            action,
        })
    }

    fn verify_direct(&self, other: &Frame) -> Result<()> {
        if self.render != other.render
            || self
                .info
                .as_object()
                .unwrap()
                .iter()
                .any(|(k, v)| k != "execution" && other.info.get(k) != Some(v))
            || other
                .info
                .as_object()
                .unwrap()
                .keys()
                .any(|k| k != "execution" && self.info.get(k).is_none())
        {
            return Err("card data, evidence or scores differ from direct evaluation".into());
        }
        Ok(())
    }
}

pub(super) fn load(
    file: &str,
    export: &str,
    locked: bool,
    ranker: Option<Ranker<'_>>,
    html: bool,
) -> Result<Vec<Frame>> {
    let read = |reference| {
        let Value::List(list) = host::selected_options(file, export, ranker, locked, reference)?
        else {
            return Err("expected a list of watches, card sets or screen records".to_string());
        };
        if list.is_empty() {
            return Err("empty replay".into());
        }
        list.into_iter()
            .map(|entry| Frame::read(entry, ranker, html))
            .collect::<Result<Vec<_>>>()
    };
    let mut frames = read(false)?;
    if frames
        .iter()
        .any(|f| f.cards.as_deref().is_some_and(Cards::uses_local_scores))
    {
        let direct = read(true)?;
        if direct.len() != frames.len() {
            return Err("direct evaluation produced a different number of revisions".into());
        }
        for (frame, reference) in frames.iter_mut().zip(direct) {
            frame.verify_direct(&reference)?;
            frame.info["directVerified"] = json!(true);
        }
    }
    Ok(frames)
}
