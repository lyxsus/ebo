//! Generation restricted to a finite set of answers, or to a JSON record whose
//! fields each have one. Every permitted value is a token sequence, and only a
//! token that extends one of them can be selected.
use super::*;
use serde::de::{Deserializer, Error, MapAccess, Visitor};
use std::ops::Range;
use tokenizers::Tokenizer;

/// The Ebo expression that picks the next ID. A constrained choice gathers
/// the allowed scores first, so the others never reach the sampler and the
/// top-k and top-p limits apply to the allowed IDs alone.
pub(super) fn selection(sample: bool, constrained: bool) -> String {
    let row = if constrained {
        "logits[count(tokens) - 1][eboAllowed]"
    } else {
        "logits[count(tokens) - 1]"
    };
    let pick = if sample {
        format!("sampleToken({row},eboTemp,eboK,eboP,eboSeed)")
    } else {
        format!("argmax({row})")
    };
    if constrained {
        format!("eboAllowed[{pick}]")
    } else {
        pick
    }
}

/// The command-line option that supplies a constraint.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Form {
    Choices,
    Record,
}
impl Form {
    pub fn of(flag: &str) -> Self {
        if flag == "--record" {
            Self::Record
        } else {
            Self::Choices
        }
    }
    pub fn flag(self) -> &'static str {
        match self {
            Self::Choices => "--choices",
            Self::Record => "--record",
        }
    }
}

/// Record fields in the order written, which is the order generated.
struct Fields(Vec<(String, Vec<Json>)>);
impl<'de> serde::Deserialize<'de> for Fields {
    fn deserialize<D: Deserializer<'de>>(source: D) -> std::result::Result<Self, D::Error> {
        struct Ordered;
        impl<'de> Visitor<'de> for Ordered {
            type Value = Fields;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object from field names to arrays of allowed values")
            }
            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Fields, M::Error> {
                let mut fields: Vec<(String, Vec<Json>)> = vec![];
                while let Some((name, values)) = map.next_entry()? {
                    if fields.iter().any(|(other, _)| *other == name) {
                        return Err(M::Error::custom(format!("field {name:?} repeats")));
                    }
                    fields.push((name, values));
                }
                Ok(Fields(fields))
            }
        }
        source.deserialize_map(Ordered)
    }
}

/// One decision between complete values.
struct Slot {
    // Sorted by token IDs, so the values sharing a prefix are adjacent.
    items: Vec<(Vec<i64>, Json)>,
    // Tokens that may follow a complete value which a longer one begins with.
    ends: Vec<i64>,
}
impl Slot {
    fn new(mut items: Vec<(Vec<i64>, Json)>, ends: Vec<i64>) -> Result<Self> {
        if items.is_empty() {
            return Err("the set of allowed values is empty".into());
        }
        items.sort_by(|a, b| a.0.cmp(&b.0));
        let slot = Self { items, ends };
        for (i, pair) in slot.items.windows(2).enumerate() {
            if pair[0].0 == pair[1].0 {
                return Err(format!("choices {} and {} repeat", pair[0].1, pair[1].1));
            }
            if slot.continues(i) && slot.ends.is_empty() {
                return Err(format!(
                    "choice {} begins {} and the model has no stop token to tell them apart",
                    pair[0].1, pair[1].1
                ));
            }
        }
        Ok(slot)
    }
    /// Whether a longer value begins with this one.
    fn continues(&self, i: usize) -> bool {
        self.items
            .get(i + 1)
            .is_some_and(|next| next.0.starts_with(&self.items[i].0))
    }
}

pub(super) struct Choices {
    slots: Vec<Slot>,
    // Fixed text around the slots, always one more than there are slots.
    literals: Vec<Vec<i64>>,
    // Empty for a plain choice.
    names: Vec<String>,
}
impl Choices {
    /// Read a constraint, inline or from @FILE. Choices are a JSON array of
    /// strings when there is a tokenizer and of token ID arrays otherwise.
    /// A record is an object from field names to arrays of scalars.
    pub fn parse(
        form: Form,
        text: &str,
        tokenizer: Option<&Tokenizer>,
        stops: &BTreeSet<i64>,
        vocab: i64,
    ) -> Result<Self> {
        let file;
        let text = match text.strip_prefix('@') {
            Some(path) => {
                file = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
                &file
            }
            None => text,
        };
        let bad = |e| format!("bad {}: {e}", form.flag());
        let check = |ids: Vec<i64>, what: &dyn std::fmt::Display| {
            if ids.iter().any(|i| !(0..vocab).contains(i)) {
                return Err(format!("{what} is outside the vocabulary"));
            }
            if ids.iter().any(|i| stops.contains(i)) {
                return Err(format!("{what} contains a stop token"));
            }
            Ok(ids)
        };
        let encode = |tokenizer: &Tokenizer, text: &str| {
            let ids = investigate::encode(tokenizer, text)?;
            if decode(tokenizer, &ids)? != text {
                return Err(format!("the tokenizer cannot reproduce {text:?}"));
            }
            check(ids, &format_args!("{text:?}"))
        };
        if form == Form::Record {
            let tokenizer = tokenizer.ok_or("--record requires --prompt")?;
            let Fields(fields) = serde_json::from_str(text).map_err(bad)?;
            return Self::record(fields, |text| encode(tokenizer, text));
        }
        let mut items = vec![];
        for value in serde_json::from_str::<Vec<Json>>(text).map_err(bad)? {
            let ids = match (tokenizer, &value) {
                (Some(tokenizer), Json::String(text)) => encode(tokenizer, text)?,
                (None, Json::Array(_)) => check(
                    serde_json::from_value(value.clone())
                        .map_err(|e| format!("choice {value}: {e}"))?,
                    &value,
                )?,
                (Some(_), _) => return Err(format!("expected a string choice, not {value}")),
                (None, _) => return Err(format!("expected a token ID array, not {value}")),
            };
            if ids.is_empty() {
                return Err("a choice needs at least one token".into());
            }
            items.push((ids, value));
        }
        let ends = stops.iter().copied().filter(|i| (0..vocab).contains(i));
        Ok(Self {
            slots: vec![Slot::new(items, ends.collect())?],
            literals: vec![vec![], vec![]],
            names: vec![],
        })
    }
    /// JSON spaced as models usually write it. Quotes shared by every value
    /// of a field belong to the fixed text, and the token after a value then
    /// tells `doc-1` from `doc-17`. Otherwise the space belongs to the value,
    /// since tokenizers join it to `null`, a number or an opening quote.
    /// Without it a model can prefer `null` to every quoted string.
    fn record(
        fields: Vec<(String, Vec<Json>)>,
        encode: impl Fn(&str) -> Result<Vec<i64>>,
    ) -> Result<Self> {
        if fields.is_empty() {
            return Err("--record needs at least one field".into());
        }
        let mut literals = vec![];
        let mut sets = vec![];
        let mut names = vec![];
        let mut before = "{".to_string();
        for (name, values) in fields {
            let quoted = values.iter().all(Json::is_string);
            let (opening, quote) = if quoted { (" \"", "\"") } else { ("", "") };
            literals.push(encode(&format!("{before}{}:{opening}", json!(name)))?);
            let mut items = vec![];
            for value in values {
                if value.is_array() || value.is_object() || value.is_f64() {
                    return Err(format!(
                        "field {name:?} allows strings, integers, booleans and null, not {value}"
                    ));
                }
                let text = value.to_string();
                let written = if quoted {
                    text[1..text.len() - 1].to_string()
                } else {
                    format!(" {text}")
                };
                items.push((encode(&written)?, value));
            }
            sets.push(items);
            names.push(name);
            before = format!("{quote}, ");
        }
        before.truncate(before.len() - ", ".len());
        literals.push(encode(&format!("{before}}}"))?);
        let slots = sets
            .into_iter()
            .zip(&literals[1..])
            .zip(&names)
            .map(|((items, after), name)| {
                Slot::new(items, after[..1].to_vec()).map_err(|e| format!("field {name:?}: {e}"))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            slots,
            literals,
            names,
        })
    }
    /// Tokens that complete any answer, with a stop token where one is needed.
    pub fn longest(&self) -> usize {
        let fixed: usize = self.literals.iter().map(Vec::len).sum();
        let slot = |s: &Slot| {
            (0..s.items.len())
                .map(|i| {
                    let stop = self.names.is_empty() && s.continues(i);
                    s.items[i].0.len() + usize::from(stop)
                })
                .max()
                .unwrap_or(0)
        };
        fixed + self.slots.iter().map(slot).sum::<usize>()
    }
    pub fn start(&self) -> Cursor<'_> {
        let mut cursor = Cursor {
            choices: self,
            picked: vec![],
            literal: 0,
            range: 0..self.slots[0].items.len(),
            depth: 0,
        };
        cursor.settle();
        cursor
    }
}

fn decode(tokenizer: &Tokenizer, ids: &[i64]) -> Result<String> {
    let ids: Vec<_> = ids.iter().map(|&i| i as u32).collect();
    tokenizer.decode(&ids, false).map_err(|e| e.to_string())
}

/// The values that agree with the tokens selected so far.
pub(super) struct Cursor<'a> {
    choices: &'a Choices,
    // The value of each finished slot.
    picked: Vec<usize>,
    // Tokens read from the fixed text before the current slot.
    literal: usize,
    range: Range<usize>,
    depth: usize,
}
impl Cursor<'_> {
    /// The rest of the fixed text at this point.
    fn fixed(&self) -> &[i64] {
        &self.choices.literals[self.picked.len()][self.literal..]
    }
    fn live(&self) -> &[(Vec<i64>, Json)] {
        &self.choices.slots[self.picked.len()].items[self.range.clone()]
    }
    /// Move past the current slot with its first live value.
    fn pick(&mut self) {
        self.picked.push(self.range.start);
        self.literal = 0;
        self.depth = 0;
        let next = self.choices.slots.get(self.picked.len());
        self.range = 0..next.map_or(0, |s| s.items.len());
    }
    /// Finish every slot that needs no further token.
    fn settle(&mut self) {
        while self.fixed().is_empty()
            && !self.finished()
            && matches!(self.live(), [(ids, _)] if ids.len() == self.depth)
        {
            self.pick();
        }
    }
    pub fn finished(&self) -> bool {
        self.picked.len() == self.choices.slots.len() && self.fixed().is_empty()
    }
    /// Ascending, so equal scores resolve as they do without a constraint.
    /// A token that ends a value is allowed only where one is complete.
    pub fn allowed(&self) -> Vec<i64> {
        if let Some(&id) = self.fixed().first() {
            return vec![id];
        }
        let mut ids = vec![];
        for (item, _) in self.live() {
            match item.get(self.depth) {
                Some(id) => ids.push(*id),
                None => ids.extend(&self.choices.slots[self.picked.len()].ends),
            }
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    }
    pub fn advance(&mut self, id: i64) -> Result<()> {
        let outside = || Err("generated token outside the allowed choices".into());
        if let Some(&next) = self.fixed().first() {
            if next != id {
                return outside();
            }
            self.literal += 1;
        } else if self.finished() {
            return outside();
        } else if self.live()[0].0.len() == self.depth
            && self.choices.slots[self.picked.len()].ends.contains(&id)
        {
            self.pick();
            // In a record this token already begins the next fixed text.
            self.literal = usize::from(!self.fixed().is_empty());
        } else {
            let live = self.live();
            let depth = self.depth;
            // A complete value sorts first and has no token here.
            let from = live.partition_point(|c| c.0.get(depth) < Some(&id));
            let to = live.partition_point(|c| c.0.get(depth) <= Some(&id));
            if from == to {
                return outside();
            }
            self.range = self.range.start + from..self.range.start + to;
            self.depth += 1;
        }
        self.settle();
        Ok(())
    }
    /// Take the next token if there is only one.
    pub fn forced(&mut self) -> Result<Option<i64>> {
        if self.finished() {
            return Ok(None);
        }
        let &[id] = self.allowed().as_slice() else {
            return Ok(None);
        };
        self.advance(id)?;
        Ok(Some(id))
    }
    /// The selected answer. A record must also be what its tokens spell.
    pub fn result(&self, tokenizer: Option<&Tokenizer>, ids: &[i64]) -> Result<Json> {
        if !self.finished() {
            return Err("incomplete choice".into());
        }
        let mut values = self
            .picked
            .iter()
            .zip(&self.choices.slots)
            .map(|(&i, slot)| slot.items[i].1.clone());
        if self.choices.names.is_empty() {
            return values.next().ok_or("incomplete choice".into());
        }
        let record = Json::Object(self.choices.names.iter().cloned().zip(values).collect());
        let text = decode(tokenizer.ok_or("--record requires --prompt")?, ids)?;
        if serde_json::from_str::<Json>(&text).ok().as_ref() != Some(&record) {
            return Err(format!("the generated tokens spell {text:?}, not {record}"));
        }
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(text: &str, stops: &[i64]) -> Result<Choices> {
        let stops = stops.iter().copied().collect();
        Choices::parse(Form::Choices, text, None, &stops, 10)
    }
    fn answer(c: &Cursor) -> Option<Json> {
        c.result(None, &[]).ok()
    }
    #[test]
    fn a_prefix_choice_needs_a_stop_and_shared_tokens_are_forced() {
        let choices = parse("[[4,5,6],[1,2],[1,2,3,0]]", &[9]).unwrap();
        assert_eq!(choices.longest(), 4);
        let mut c = choices.start();
        assert_eq!(c.allowed(), [1, 4]);
        assert_eq!(c.forced(), Ok(None));
        c.advance(1).unwrap();
        assert_eq!(c.forced(), Ok(Some(2)));
        assert_eq!((c.allowed(), answer(&c)), (vec![3, 9], None));
        c.advance(9).unwrap();
        assert_eq!(answer(&c), Some(json!([1, 2])));
        assert_eq!(c.forced(), Ok(None));

        let mut c = choices.start();
        for id in [1, 2, 3, 0] {
            c.advance(id).unwrap();
        }
        assert_eq!(answer(&c), Some(json!([1, 2, 3, 0])));
        assert!(choices.start().advance(2).is_err());
        assert!(choices.start().advance(9).is_err());
    }
    #[test]
    fn ambiguous_or_impossible_choices_refuse() {
        for (text, why) in [
            ("[]", "empty"),
            ("{}", "sequence"),
            ("[[]]", "at least one"),
            ("[[1],[1]]", "repeat"),
            ("[[10]]", "vocabulary"),
            ("[[1,9]]", "stop token"),
            (r#"["a"]"#, "token ID array"),
        ] {
            let error = parse(text, &[9]).err().unwrap();
            assert!(error.contains(why), "{text}: {error}");
        }
        assert!(parse("[[1],[1,2]]", &[]).err().unwrap().contains("no stop"));
    }

    /// One token per byte.
    fn record(text: &str) -> Result<Choices> {
        let Fields(fields) = serde_json::from_str(text).map_err(|e| e.to_string())?;
        Choices::record(fields, |s| Ok(s.bytes().map(i64::from).collect()))
    }
    /// Every text the constraint accepts.
    fn spell(choices: &Choices) -> Vec<String> {
        let mut found = vec![];
        let mut open = vec![vec![]];
        while let Some(ids) = open.pop() {
            let mut c = choices.start();
            for &id in &ids {
                c.advance(id).unwrap();
            }
            if c.finished() {
                assert!(ids.len() <= choices.longest());
                found.push(String::from_utf8(ids.iter().map(|&i| i as u8).collect()).unwrap());
                continue;
            }
            for id in c.allowed() {
                open.push([ids.as_slice(), &[id]].concat());
            }
        }
        found.sort();
        found
    }
    #[test]
    fn a_record_accepts_exactly_the_products_of_its_fields() {
        let sets = [
            ("source", json!(["doc-1", "doc-17", "", "a\"b"])),
            ("n", json!([1, 10, null, "1"])),
            ("a", json!([true])),
        ];
        let text = format!(
            r#"{{"source":{},"n":{},"a":{}}}"#,
            sets[0].1, sets[1].1, sets[2].1
        );
        let mut expected = vec![];
        for source in sets[0].1.as_array().unwrap() {
            for n in sets[1].1.as_array().unwrap() {
                expected.push(format!(r#"{{"source": {source}, "n": {n}, "a": true}}"#));
            }
        }
        expected.sort();
        assert_eq!(spell(&record(&text).unwrap()), expected);
    }
    #[test]
    fn malformed_records_refuse() {
        for (text, why) in [
            ("{}", "at least one field"),
            ("[]", "object"),
            (r#"{"a":[]}"#, "empty"),
            (r#"{"a":"b"}"#, "sequence"),
            (r#"{"a":["b"],"a":["c"]}"#, "repeats"),
            (r#"{"a":["b","b"]}"#, "repeat"),
            (r#"{"a":[1.5]}"#, "not 1.5"),
            (r#"{"a":[["b"]]}"#, "not [\"b\"]"),
        ] {
            let error = record(text).err().unwrap();
            assert!(error.contains(why), "{text}: {error}");
        }
    }
}
