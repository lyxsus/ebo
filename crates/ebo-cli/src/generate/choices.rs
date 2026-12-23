//! Generation restricted to a finite set of answers. Every choice is a token
//! sequence, and only a token that extends one of them can be selected.
use super::*;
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

pub(super) struct Choices {
    // Sorted by token IDs, so the choices sharing a prefix are adjacent.
    items: Vec<(Vec<i64>, Json)>,
    stops: Vec<i64>,
}
impl Choices {
    /// Read a JSON array, inline or from @FILE. It holds strings when there is
    /// a tokenizer and arrays of token IDs otherwise.
    pub fn parse(
        text: &str,
        tokenizer: Option<&Tokenizer>,
        stops: &BTreeSet<i64>,
        vocab: i64,
    ) -> Result<Self> {
        let json = match text.strip_prefix('@') {
            Some(path) => json_file(Path::new(path))?,
            None => serde_json::from_str(text).map_err(|e| format!("bad --choices: {e}"))?,
        };
        let Json::Array(values) = json else {
            return Err("--choices expects a JSON array".into());
        };
        let mut items = vec![];
        for value in values {
            let ids = match (tokenizer, &value) {
                (Some(tokenizer), Json::String(text)) => {
                    let ids = investigate::encode(tokenizer, text)?;
                    let raw: Vec<_> = ids.iter().map(|&i| i as u32).collect();
                    if tokenizer.decode(&raw, false).map_err(|e| e.to_string())? != *text {
                        return Err(format!("the tokenizer cannot reproduce choice {value}"));
                    }
                    ids
                }
                (None, Json::Array(_)) => serde_json::from_value(value.clone())
                    .map_err(|e| format!("choice {value}: {e}"))?,
                (Some(_), _) => return Err(format!("expected a string choice, not {value}")),
                (None, _) => return Err(format!("expected a token ID array, not {value}")),
            };
            if ids.is_empty() {
                return Err("a choice needs at least one token".into());
            }
            if ids.iter().any(|i| !(0..vocab).contains(i)) {
                return Err(format!("choice {value} is outside the vocabulary"));
            }
            if ids.iter().any(|i| stops.contains(i)) {
                return Err(format!("choice {value} contains a stop token"));
            }
            items.push((ids, value));
        }
        if items.is_empty() {
            return Err("--choices is empty".into());
        }
        items.sort_by(|a, b| a.0.cmp(&b.0));
        let result = Self {
            items,
            stops: stops
                .iter()
                .copied()
                .filter(|i| (0..vocab).contains(i))
                .collect(),
        };
        for (i, pair) in result.items.windows(2).enumerate() {
            if pair[0].0 == pair[1].0 {
                return Err(format!("choices {} and {} repeat", pair[0].1, pair[1].1));
            }
            if result.continues(i) && result.stops.is_empty() {
                return Err(format!(
                    "choice {} begins {} and the model has no stop token to tell them apart",
                    pair[0].1, pair[1].1
                ));
            }
        }
        Ok(result)
    }
    /// Whether a longer choice begins with this one.
    fn continues(&self, i: usize) -> bool {
        self.items
            .get(i + 1)
            .is_some_and(|next| next.0.starts_with(&self.items[i].0))
    }
    /// Tokens that complete any choice, with a stop token where one is needed.
    pub fn longest(&self) -> usize {
        (0..self.items.len())
            .map(|i| self.items[i].0.len() + usize::from(self.continues(i)))
            .max()
            .unwrap_or(0)
    }
    pub fn start(&self) -> Cursor<'_> {
        Cursor {
            choices: self,
            range: 0..self.items.len(),
            depth: 0,
        }
    }
}

/// The choices that agree with the tokens selected so far.
pub(super) struct Cursor<'a> {
    choices: &'a Choices,
    range: Range<usize>,
    depth: usize,
}
impl Cursor<'_> {
    /// Ascending, so equal scores resolve as they do without a constraint.
    /// A stop token is allowed only where a choice is complete.
    pub fn allowed(&self) -> Vec<i64> {
        let mut ids = vec![];
        for (item, _) in &self.choices.items[self.range.clone()] {
            match item.get(self.depth) {
                Some(id) => ids.push(*id),
                None => ids.extend(&self.choices.stops),
            }
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    }
    pub fn advance(&mut self, id: i64) -> Result<()> {
        let live = &self.choices.items[self.range.clone()];
        let (from, to) = if live[0].0.len() == self.depth && self.choices.stops.contains(&id) {
            (0, 1)
        } else {
            let depth = self.depth;
            // A complete choice sorts first and has no token here.
            let from = live.partition_point(|c| c.0.get(depth) < Some(&id));
            let to = live.partition_point(|c| c.0.get(depth) <= Some(&id));
            self.depth += 1;
            (from, to)
        };
        if from == to {
            return Err("generated token outside the allowed choices".into());
        }
        self.range = self.range.start + from..self.range.start + to;
        Ok(())
    }
    /// Take the next token if the choices leave only one.
    pub fn forced(&mut self) -> Result<Option<i64>> {
        if self.result().is_some() {
            return Ok(None);
        }
        let &[id] = self.allowed().as_slice() else {
            return Ok(None);
        };
        self.advance(id)?;
        Ok(Some(id))
    }
    /// The selected choice, once it is complete.
    pub fn result(&self) -> Option<&Json> {
        match &self.choices.items[self.range.clone()] {
            [(ids, value)] if ids.len() == self.depth => Some(value),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(text: &str, stops: &[i64]) -> Result<Choices> {
        Choices::parse(text, None, &stops.iter().copied().collect(), 10)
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
        assert_eq!((c.allowed(), c.result()), (vec![3, 9], None));
        c.advance(9).unwrap();
        assert_eq!(c.result(), Some(&json!([1, 2])));
        assert_eq!(c.forced(), Ok(None));

        let mut c = choices.start();
        for id in [1, 2, 3, 0] {
            c.advance(id).unwrap();
        }
        assert_eq!(c.result(), Some(&json!([1, 2, 3, 0])));
        assert!(choices.start().advance(2).is_err());
        assert!(choices.start().advance(9).is_err());
    }
    #[test]
    fn ambiguous_or_impossible_choices_refuse() {
        for (text, why) in [
            ("[]", "empty"),
            ("{}", "array"),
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
}
