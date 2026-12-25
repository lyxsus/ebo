//! `docs/ebo.gbnf` is for constrained decoding, so what it produces must parse.
use ebo_runtime as _;
use ebo_syntax::{Entry, parse};
use std::collections::{HashMap, HashSet};

#[derive(Debug)]
enum Part {
    Text(Vec<char>),
    /// Ranges, and whether to take what is outside them.
    Class(Vec<(char, char)>, bool),
    Rule(String),
    Choice(Vec<Vec<Part>>),
    /// The least and whether there may be more than one.
    Repeat(Box<Part>, usize, bool),
}

/// As much of GBNF as the file uses.
struct Reader<'a>(std::iter::Peekable<std::str::Chars<'a>>);
impl Reader<'_> {
    fn space(&mut self) {
        while self.0.next_if(|&c| c == ' ').is_some() {}
    }
    fn char(&mut self) -> char {
        match self.0.next().unwrap() {
            '\\' => match self.0.next().unwrap() {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'x' => {
                    let hex: String = self.0.by_ref().take(2).collect();
                    char::from(u8::from_str_radix(&hex, 16).unwrap())
                }
                c => c,
            },
            c => c,
        }
    }
    fn choice(&mut self) -> Part {
        let mut all = vec![Vec::new()];
        loop {
            self.space();
            let part = match self.0.peek() {
                None | Some(')') => return Part::Choice(all),
                Some('|') => {
                    self.0.next();
                    all.push(Vec::new());
                    continue;
                }
                Some('"') => {
                    self.0.next();
                    let mut text = Vec::new();
                    while self.0.peek() != Some(&'"') {
                        text.push(self.char());
                    }
                    self.0.next();
                    Part::Text(text)
                }
                Some('[') => {
                    self.0.next();
                    let outside = self.0.next_if_eq(&'^').is_some();
                    let mut ranges = Vec::new();
                    while self.0.peek() != Some(&']') {
                        let low = self.char();
                        let mut high = low;
                        if self.0.next_if_eq(&'-').is_some() {
                            if self.0.peek() == Some(&']') {
                                ranges.push(('-', '-'));
                            } else {
                                high = self.char();
                            }
                        }
                        ranges.push((low, high));
                    }
                    self.0.next();
                    Part::Class(ranges, outside)
                }
                Some('(') => {
                    self.0.next();
                    let inner = self.choice();
                    assert_eq!(self.0.next(), Some(')'));
                    inner
                }
                Some(_) => {
                    let mut name = String::new();
                    while let Some(c) = self.0.next_if(|c| c.is_alphanumeric() || *c == '-') {
                        name.push(c);
                    }
                    assert!(!name.is_empty());
                    Part::Rule(name)
                }
            };
            let part = match self.0.next_if(|c| "*+?".contains(*c)) {
                Some('*') => Part::Repeat(Box::new(part), 0, true),
                Some('+') => Part::Repeat(Box::new(part), 1, true),
                Some('?') => Part::Repeat(Box::new(part), 0, false),
                _ => part,
            };
            all.last_mut().unwrap().push(part);
        }
    }
}

type Rules = HashMap<String, Part>;

fn grammar() -> Rules {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/ebo.gbnf"))
        .unwrap();
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| {
            let (name, body) = line.split_once("::=").unwrap();
            let mut reader = Reader(body.chars().peekable());
            (name.trim().to_owned(), reader.choice())
        })
        .collect()
}

/// The fewest nested rules that finish `part`.
fn height(part: &Part, known: &HashMap<String, usize>) -> usize {
    match part {
        Part::Text(_) | Part::Class(..) => 0,
        Part::Rule(name) => known.get(name).map_or(usize::MAX, |h| h.saturating_add(1)),
        Part::Choice(all) => all
            .iter()
            .map(|seq| seq.iter().map(|p| height(p, known)).max().unwrap_or(0))
            .min()
            .unwrap(),
        Part::Repeat(inner, least, _) => {
            if *least == 0 {
                0
            } else {
                height(inner, known)
            }
        }
    }
}

struct Sampler {
    rules: Rules,
    heights: HashMap<String, usize>,
    seed: u64,
}
impl Sampler {
    fn new(rules: Rules) -> Self {
        let mut heights = HashMap::new();
        loop {
            let mut changed = false;
            for (name, part) in &rules {
                let h = height(part, &heights);
                if h < *heights.get(name).unwrap_or(&usize::MAX) {
                    heights.insert(name.clone(), h);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        assert_eq!(heights.len(), rules.len(), "a rule never ends");
        Self {
            rules,
            heights,
            seed: 1,
        }
    }
    fn below(&mut self, n: usize) -> usize {
        self.seed = self
            .seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        usize::try_from(self.seed >> 33).unwrap() % n
    }
    /// Write one text of `part`, nesting rules at most about `room` deep.
    fn write(&mut self, part: &Part, room: usize, out: &mut String) {
        match part {
            Part::Text(text) => out.extend(text),
            Part::Class(ranges, outside) => {
                if *outside {
                    out.push(['a', 'é', ' ', '.', '(', '{', '#'][self.below(7)]);
                } else {
                    let (low, high) = ranges[self.below(ranges.len())];
                    let span = high as u32 - low as u32 + 1;
                    let at = u32::try_from(self.below(span as usize)).unwrap();
                    out.push(char::from_u32(low as u32 + at).unwrap());
                }
            }
            Part::Rule(name) => {
                let body =
                    std::mem::replace(self.rules.get_mut(name).unwrap(), Part::Text(Vec::new()));
                // A rule that is being written has no body left to borrow, so
                // hand out a copy.
                let copy = copy(&body);
                self.rules.insert(name.clone(), body);
                self.write(&copy, room.saturating_sub(1), out);
            }
            Part::Choice(all) => {
                let cost = |seq: &Vec<Part>| {
                    seq.iter()
                        .map(|p| height(p, &self.heights))
                        .max()
                        .unwrap_or(0)
                };
                let least = all.iter().map(cost).min().unwrap();
                let fit: Vec<_> = all
                    .iter()
                    .filter(|seq| cost(seq) <= room.max(least))
                    .collect();
                for p in fit[self.below(fit.len())] {
                    self.write(p, room, out);
                }
            }
            Part::Repeat(inner, least, many) => {
                let more = if height(inner, &self.heights) >= room {
                    0
                } else if *many {
                    self.below(3)
                } else {
                    self.below(2)
                };
                for _ in 0..(*least + more) {
                    self.write(inner, room, out);
                }
            }
        }
    }
}

fn copy(part: &Part) -> Part {
    match part {
        Part::Text(t) => Part::Text(t.clone()),
        Part::Class(r, outside) => Part::Class(r.clone(), *outside),
        Part::Rule(n) => Part::Rule(n.clone()),
        Part::Choice(all) => Part::Choice(
            all.iter()
                .map(|seq| seq.iter().map(copy).collect())
                .collect(),
        ),
        Part::Repeat(p, least, many) => Part::Repeat(Box::new(copy(p)), *least, *many),
    }
}

/// Every place where `part` can end if it starts at `at`.
fn ends<'a>(
    rules: &'a Rules,
    part: &'a Part,
    text: &[char],
    at: usize,
    memo: &mut HashMap<(&'a str, usize), HashSet<usize>>,
) -> HashSet<usize> {
    match part {
        Part::Text(word) => text[at..]
            .starts_with(word)
            .then_some(at + word.len())
            .into_iter()
            .collect(),
        Part::Class(ranges, outside) => text
            .get(at)
            .filter(|c| ranges.iter().any(|(l, h)| (l..=h).contains(c)) != *outside)
            .map(|_| at + 1)
            .into_iter()
            .collect(),
        Part::Rule(name) => {
            if let Some(found) = memo.get(&(name.as_str(), at)) {
                return found.clone();
            }
            // No rule of this grammar starts with itself.
            memo.insert((name, at), HashSet::new());
            let found = ends(rules, &rules[name], text, at, memo);
            memo.insert((name, at), found.clone());
            found
        }
        Part::Choice(all) => {
            let mut found = HashSet::new();
            for seq in all {
                let mut now = HashSet::from([at]);
                for p in seq {
                    now = now
                        .iter()
                        .flat_map(|&i| ends(rules, p, text, i, memo))
                        .collect();
                    if now.is_empty() {
                        break;
                    }
                }
                found.extend(now);
            }
            found
        }
        Part::Repeat(inner, least, many) => {
            let mut found = HashSet::new();
            let mut now = HashSet::from([at]);
            let mut count = 0;
            while !now.is_empty() {
                if count >= *least {
                    now.retain(|i| found.insert(*i));
                }
                if !*many && count == 1 {
                    break;
                }
                now = now
                    .iter()
                    .flat_map(|&i| ends(rules, inner, text, i, memo))
                    .collect();
                count += 1;
            }
            found
        }
    }
}

fn accepts(rules: &Rules, source: &str) -> bool {
    let text: Vec<char> = source.chars().collect();
    let root = Part::Rule("root".into());
    ends(rules, &root, &text, 0, &mut HashMap::new()).contains(&text.len())
}

#[test]
fn what_the_grammar_produces_parses() {
    let mut sampler = Sampler::new(grammar());
    let mut failures = Vec::new();
    let mut bytes = 0;
    for i in 0..4000 {
        let mut source = String::new();
        sampler.write(&Part::Rule("root".into()), 8 + i % 14, &mut source);
        bytes += source.len();
        // A grammar cannot say that a name is bound only once.
        let errors: Vec<_> = parse(&source, Entry::Program)
            .diagnostics
            .into_iter()
            .filter(|d| !d.message.starts_with("duplicate "))
            .collect();
        if let Some(d) = errors.first() {
            failures.push((source.len(), d.message.clone(), source));
        }
    }
    failures.sort();
    for (_, message, source) in failures.iter().take(8) {
        println!("--- {message}\n{source}");
    }
    assert!(
        failures.is_empty(),
        "{} of 4000 do not parse",
        failures.len()
    );
    assert!(bytes > 300_000, "the samples are too small: {bytes} bytes");
}

#[test]
fn ordinary_programs_are_in_the_grammar() {
    let rules = grammar();
    for source in [
        "...std::prelude.\ntotal = 1 + 2 * 3.\n",
        "{ tensor } = std::tensor.\nmain = tensor(\"Float64\", [1, 2.5e3]).\n",
        "square(x: Int): Int = x * x.\nmain = [square(x) for x in xs if x > 0 & x in ys].\n",
        "alice knows bob.\nbob: Person.\n",
        "alice { knows bob, carol; age 30 }.\n",
        "main = {\n  n = count(rows).\n  if {\n    n == 0 => \"none\";\n    else => format(n)\n  }\n}.\n",
        "r = (name: \"a\", ok: true).\nmain = r::name.\n",
        "# people\nfound = pattern(?p, ?a) {\n  ?p age ?a.\n  ?a > 30.\n}.\n",
        ":: = <urn:team:>.\nteam = graph {\n  ada { knows bo; age 36 }.\n}.\n",
        "twice = x => x * 2.\nnone = ().\none = (1,).\n",
    ] {
        assert_eq!(
            parse(source, Entry::Program)
                .diagnostics
                .first()
                .map(|d| d.message.clone()),
            None,
            "{source}"
        );
        assert!(accepts(&rules, source), "{source}");
    }
    for source in ["main = (1 + .", "if = 1.", "main = a < b < c.", "main = 1"] {
        assert!(!accepts(&rules, source), "{source}");
    }
}
