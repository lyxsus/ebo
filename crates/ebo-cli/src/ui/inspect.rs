//! What `ebo app ui inspect` needs from the host: the file and the screen. The
//! program is `lang/inspect.ebo`.
use super::{Result, explain, page};
use crate::system::{
    System,
    values::{field, items, list, record, size, text, word},
};
use ebo_runtime::{
    interactive::{Item, Render, Screen},
    lang::{Host, Tool},
    program::Value,
};
use serde_json::json;

#[derive(Default)]
struct Cards {
    screen: Screen,
    shown: bool,
    system: System,
}

fn finite(value: &str) -> Result<f64> {
    let number = value.parse::<f64>().ok().filter(|x| x.is_finite());
    number.ok_or_else(|| "expected a finite numeric literal".into())
}

fn key(value: &Value) -> Result<Vec<String>> {
    let words = items(value)?.iter();
    words.map(|k| word(k).map(str::to_owned)).collect()
}

impl Cards {
    /// Show the cards of one graph, and say what changed.
    fn show(&mut self, value: &Value) -> Result<Value> {
        let mut cards = vec![];
        for card in items(field(value, "items")?)? {
            cards.push(Item {
                key: key(field(card, "key")?)?,
                occurrence: word(field(card, "occurrence")?)?.into(),
                proof_revision: ebo_modules::content_id(word(field(card, "evidence")?)?.as_bytes()),
                witnesses: size(field(card, "witnesses")?)?,
                rank: size(field(card, "rank")?)?,
                score: Some(finite(word(field(card, "score")?)?)?),
            });
        }
        cards.sort_by(|a, b| a.rank.cmp(&b.rank).then_with(|| a.key.cmp(&b.key)));
        let first = cards[0].key.clone();
        let frame = Render {
            base: word(field(value, "base")?)?.into(),
            ranking: "declared".into(),
            items: cards,
        };
        let changes = self.screen.update(frame).map_err(explain)?;
        if !std::mem::replace(&mut self.shown, true) {
            self.screen.select(first.clone()).map_err(explain)?;
            self.screen.focus(first).map_err(explain)?;
        }
        Ok(record([
            ("display", text(self.screen.describe().to_string())),
            ("changes", text(json!(changes).to_string())),
        ]))
    }
}

impl Host for Cards {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value> {
        match primitive {
            "readData" => crate::neural::read(word(&value)?, 4 << 20).map(text),
            "showCards" => self.show(&value),
            // A number as JSON has it. The program can't write one itself.
            "float" => Ok(text(json!(finite(word(&value)?)?).to_string())),
            "page" => {
                let html = matches!(field(&value, "html")?, Value::Bool(true));
                page(word(field(&value, "text")?)?, html)?;
                Ok(Value::Null)
            }
            _ => self.system.perform(primitive, value),
        }
    }
}

pub(super) fn run(args: &[&str], html: bool) -> Result<bool> {
    let args = list(args.iter().map(|a| text(*a)));
    let mut host = Cards::default();
    Tool::named("inspect").run("start", vec![args, Value::Bool(html)], &mut host)?;
    Ok(true)
}
