//! Term texts stored end to end, with each shared prefix kept once, and a
//! trigram index over the string literals among them.
//!
//! The prefix table is its own column: the number of prefixes, then each as a
//! length and its bytes. In the heap, text `i` runs from `starts[i]` to `starts[i + 1]` and begins with the
//! number of its prefix, counted from one, or zero for none.
//!
//! A string literal is stored as "S", U+0001 and the string, or as "L", U+0001,
//! the string, U+0001 and a language tag.
use rayon::prelude::*;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Range;

type Checked<T> = std::result::Result<T, String>;

/// A prefix is kept once when at least this many texts share it.
const SHARED: usize = 16;
const PARALLEL: usize = 1 << 12;
const MARK: char = '\u{1}';

/// The longest prefix worth sharing: an IRI up to its last separator, or the
/// kind and datatype of a typed literal.
fn prefix(text: &str) -> &str {
    let end = match text.get(..2) {
        Some("I\u{1}") => text.rfind(['/', '#', ':']).map(|i| i + 1),
        Some("T\u{1}") => text[2..].find(MARK).map(|i| i + 3),
        _ => None,
    };
    &text[..end
        .filter(|n| (4..=usize::from(u16::MAX)).contains(n))
        .unwrap_or(0)]
}

/// Texts stored end to end.
pub struct Packed {
    pub heap: Vec<u8>,
    /// Where each text starts, with one more for the end.
    pub starts: Vec<i64>,
    pub prefixes: Vec<u8>,
}

/// Store texts in the order given.
pub fn pack_texts<S: AsRef<str>>(texts: &[S]) -> Packed {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for t in texts {
        *counts.entry(prefix(t.as_ref())).or_default() += 1;
    }
    let mut shared: Vec<(&str, usize)> = counts
        .into_iter()
        .filter(|(p, n)| !p.is_empty() && *n >= SHARED)
        .collect();
    shared.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    shared.truncate(usize::from(u16::MAX));
    let mut prefixes = (shared.len() as u32).to_le_bytes().to_vec();
    let mut codes = HashMap::new();
    for (i, (p, _)) in shared.iter().enumerate() {
        prefixes.extend_from_slice(&(p.len() as u16).to_le_bytes());
        prefixes.extend_from_slice(p.as_bytes());
        codes.insert(*p, i as u16 + 1);
    }
    let mut heap = vec![];
    let mut starts = Vec::with_capacity(texts.len() + 1);
    for t in texts {
        let t = t.as_ref();
        starts.push(heap.len() as i64);
        let (code, rest) = codes
            .get(prefix(t))
            .map_or((0, t), |c| (*c, &t[prefix(t).len()..]));
        heap.extend_from_slice(&code.to_le_bytes());
        heap.extend_from_slice(rest.as_bytes());
    }
    starts.push(heap.len() as i64);
    Packed {
        heap,
        starts,
        prefixes,
    }
}

/// Where each prefix lies in a prefix table.
pub fn prefixes(table: &[u8]) -> Checked<Vec<Range<usize>>> {
    let bad = || "not a prefix table".to_string();
    let count = table.first_chunk().ok_or_else(bad)?;
    let count = u32::from_le_bytes(*count);
    if count > u32::from(u16::MAX) {
        return Err(bad());
    }
    let mut at = 4;
    let mut found = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let size = table
            .get(at..)
            .and_then(|h| h.first_chunk())
            .ok_or_else(bad)?;
        at += 2;
        let end = at + usize::from(u16::from_le_bytes(*size));
        if end > table.len() {
            return Err(bad());
        }
        found.push(at..end);
        at = end;
    }
    Ok(found)
}

/// A packed heap. `starts` holds little-endian Int64 cells.
pub struct Texts<'a> {
    heap: &'a [u8],
    starts: &'a [[u8; 8]],
    table: &'a [u8],
    prefixes: Cow<'a, [Range<usize>]>,
}
impl<'a> Texts<'a> {
    pub fn new(heap: &'a [u8], starts: &'a [[u8; 8]], table: &'a [u8]) -> Checked<Self> {
        Ok(Self {
            heap,
            starts,
            table,
            prefixes: Cow::Owned(prefixes(table)?),
        })
    }
    /// Open a heap whose prefix table was already read, to avoid reading it
    /// again for every text.
    pub fn with(
        heap: &'a [u8],
        starts: &'a [[u8; 8]],
        table: &'a [u8],
        prefixes: &'a [Range<usize>],
    ) -> Self {
        Self {
            heap,
            starts,
            table,
            prefixes: Cow::Borrowed(prefixes),
        }
    }
    pub fn len(&self) -> usize {
        self.starts.len().saturating_sub(1)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn parts(&self, i: usize) -> Checked<(&'a [u8], &'a [u8])> {
        let bound = |k: usize| {
            self.starts
                .get(k)
                .and_then(|c| usize::try_from(i64::from_le_bytes(*c)).ok())
        };
        let entry = bound(i)
            .zip(bound(i + 1))
            .and_then(|(a, b)| self.heap.get(a..b));
        let found = entry
            .and_then(|e| e.split_first_chunk())
            .and_then(|(c, rest)| {
                let prefix = match u16::from_le_bytes(*c) {
                    0 => &[][..],
                    n => self
                        .table
                        .get(self.prefixes.get(usize::from(n) - 1)?.clone())?,
                };
                Some((prefix, rest))
            });
        found.ok_or_else(|| format!("no text at position {i}"))
    }
    pub fn get(&self, i: usize) -> Checked<Cow<'a, str>> {
        let (prefix, rest) = self.parts(i)?;
        let text = |b| std::str::from_utf8(b).map_err(|_| "a text is not UTF-8".to_string());
        Ok(if prefix.is_empty() {
            Cow::Borrowed(text(rest)?)
        } else {
            Cow::Owned([text(prefix)?, text(rest)?].concat())
        })
    }
    fn compare(&self, i: usize, wanted: &[u8]) -> Checked<Ordering> {
        let (prefix, rest) = self.parts(i)?;
        let (head, tail) = wanted.split_at(prefix.len().min(wanted.len()));
        Ok(prefix.cmp(head).then_with(|| rest.cmp(tail)))
    }
    /// The position of a text among sorted ones.
    pub fn find(&self, wanted: &str) -> Checked<Option<usize>> {
        let (mut low, mut high) = (0, self.len());
        while low < high {
            let mid = low + (high - low) / 2;
            match self.compare(mid, wanted.as_bytes())? {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => return Ok(Some(mid)),
            }
        }
        Ok(None)
    }
}

/// The string of a literal and its language tag, when the text is one.
fn string(key: &str) -> Option<(&str, &str)> {
    let (kind, rest) = key.split_once(MARK)?;
    match kind {
        "S" => Some((rest, "")),
        "L" => Some(rest.rsplit_once(MARK).unwrap_or((rest, ""))),
        _ => None,
    }
}

/// A test of one text against a constant.
pub struct Test<'a> {
    mode: &'a str,
    /// Also read IRIs and typed literals, as STR does.
    any: bool,
    pattern: &'a str,
    regex: Option<regex::Regex>,
}
impl<'a> Test<'a> {
    /// `mode` is "contains", "starts", "ends", "regex" or "language". The
    /// prefix "str:" also tests IRIs and typed literals by their own text.
    pub fn new(mode: &'a str, pattern: &'a str) -> Checked<Self> {
        let (mode, any) = mode
            .strip_prefix("str:")
            .map_or((mode, false), |m| (m, true));
        if !["contains", "starts", "ends", "regex", "language"].contains(&mode) {
            return Err(format!("unknown text test {mode}"));
        }
        let regex = (mode == "regex")
            .then(|| super::portable::regex(pattern).map_err(|e| e.to_string()))
            .transpose()?;
        Ok(Self {
            mode,
            any,
            pattern,
            regex,
        })
    }
    fn holds(&self, text: &str) -> bool {
        match self.mode {
            "contains" => text.contains(self.pattern),
            "starts" => text.starts_with(self.pattern),
            "ends" => text.ends_with(self.pattern),
            _ => self.regex.as_ref().is_some_and(|r| r.is_match(text)),
        }
    }
    /// 1 or 0, or -1 where the term is of the wrong kind.
    fn apply(&self, key: &str) -> i64 {
        let found = string(key);
        if self.mode == "language" {
            return match found {
                Some((_, tag)) => i64::from(tag.split("--").next() == Some(self.pattern)),
                None if key.starts_with('T') => i64::from(self.pattern.is_empty()),
                None => -1,
            };
        }
        let text = found.map(|(s, _)| s).or_else(|| {
            let (kind, rest) = key.split_once(MARK).filter(|_| self.any)?;
            match kind {
                "I" => Some(rest),
                "T" => rest.split_once(MARK).map(|(_, lexical)| lexical),
                _ => None,
            }
        });
        text.map_or(-1, |t| i64::from(self.holds(t)))
    }
}

/// Test the text at each position.
pub fn match_texts(texts: &Texts, rows: &[[u8; 8]], test: &Test) -> Checked<Vec<i64>> {
    let find = |row: &[u8; 8]| -> Checked<i64> {
        let at = usize::try_from(i64::from_le_bytes(*row))
            .map_err(|_| "no text at a negative position")?;
        Ok(test.apply(&texts.get(at)?))
    };
    if rows.len() < PARALLEL {
        rows.iter().map(find).collect()
    } else {
        rows.par_iter().map(find).collect()
    }
}

/// For every run of three bytes in a string literal, the texts that hold it.
/// Each list is the gaps between rising positions, seven bits to a byte.
pub struct Trigrams {
    pub grams: Vec<i64>,
    /// Where each list ends, after a leading zero.
    pub ends: Vec<i64>,
    pub postings: Vec<u8>,
}

fn grams(text: &[u8]) -> impl Iterator<Item = i64> + '_ {
    text.windows(3)
        .map(|w| i64::from(w[0]) << 16 | i64::from(w[1]) << 8 | i64::from(w[2]))
}

pub fn index_texts(texts: &Texts) -> Checked<Trigrams> {
    u32::try_from(texts.len()).map_err(|_| "too many texts to index")?;
    let mut lists: HashMap<i64, (u32, Vec<u8>)> = HashMap::new();
    let mut seen = vec![];
    for i in 0..texts.len() {
        let key = texts.get(i)?;
        let Some((text, _)) = string(&key) else {
            continue;
        };
        seen.clear();
        seen.extend(grams(text.as_bytes()));
        seen.sort_unstable();
        seen.dedup();
        for gram in &seen {
            let (last, list) = lists.entry(*gram).or_default();
            let mut gap = i as u32 - *last;
            *last = i as u32;
            while gap >= 128 {
                list.push(gap as u8 | 128);
                gap >>= 7;
            }
            list.push(gap as u8);
        }
    }
    let mut lists: Vec<_> = lists.into_iter().collect();
    lists.sort_unstable_by_key(|(gram, _)| *gram);
    let mut out = Trigrams {
        grams: Vec::with_capacity(lists.len()),
        ends: vec![0],
        postings: Vec::with_capacity(lists.iter().map(|l| l.1.1.len()).sum()),
    };
    for (gram, (_, list)) in lists {
        out.grams.push(gram);
        out.postings.extend_from_slice(&list);
        out.ends.push(out.postings.len() as i64);
    }
    Ok(out)
}

fn decode(list: &[u8]) -> impl Iterator<Item = usize> + '_ {
    let (mut at, mut gap, mut shift) = (0, 0, 0);
    list.iter().filter_map(move |b| {
        gap |= usize::from(b & 127) << shift;
        shift += 7;
        (b & 128 == 0).then(|| {
            at += gap;
            (gap, shift) = (0, 0);
            at
        })
    })
}

/// The rising positions of the string literals that pass a test of kind
/// "contains", "starts" or "ends". The index narrows what has to be read once
/// the pattern has three bytes.
pub fn search_texts(
    texts: &Texts,
    index: (&[[u8; 8]], &[[u8; 8]], &[u8]),
    test: &Test,
) -> Checked<Vec<i64>> {
    if test.any || !["contains", "starts", "ends"].contains(&test.mode) {
        return Err(format!("cannot search for {}", test.mode));
    }
    let (keys, ends, postings) = index;
    let cell = |c: &[u8; 8]| i64::from_le_bytes(*c);
    let mut lists = vec![];
    for gram in grams(test.pattern.as_bytes()) {
        let Ok(k) = keys.binary_search_by_key(&gram, cell) else {
            return Ok(vec![]);
        };
        let bound = |k: usize| ends.get(k).and_then(|c| usize::try_from(cell(c)).ok());
        let list = bound(k)
            .zip(bound(k + 1))
            .and_then(|(a, b)| postings.get(a..b))
            .ok_or("the text index is damaged")?;
        lists.push(list);
    }
    lists.sort_unstable_by_key(|l| l.len());
    let mut found: Option<Vec<usize>> = None;
    for list in lists {
        // Reading the texts is cheaper than decoding a far longer list.
        if found.as_ref().is_some_and(|f| list.len() / 16 > f.len()) {
            break;
        }
        found = Some(match found {
            None => decode(list).collect(),
            Some(found) => {
                let mut other = decode(list).peekable();
                found
                    .into_iter()
                    .filter(|x| {
                        while other.next_if(|y| y < x).is_some() {}
                        other.peek() == Some(x)
                    })
                    .collect()
            }
        });
    }
    let candidates = found.unwrap_or_else(|| (0..texts.len()).collect());
    let check = |i: usize| -> Checked<Option<i64>> {
        Ok((test.apply(&texts.get(i)?) == 1).then_some(i as i64))
    };
    let found: Checked<Vec<Option<i64>>> = if candidates.len() < PARALLEL {
        candidates.into_iter().map(check).collect()
    } else {
        candidates.into_par_iter().map(check).collect()
    };
    Ok(found?.into_iter().flatten().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(xs: &[i64]) -> Vec<[u8; 8]> {
        xs.iter().map(|x| x.to_le_bytes()).collect()
    }

    #[test]
    fn packed_texts_keep_their_order_and_the_index_agrees_with_a_scan() {
        let mut texts: Vec<String> = (0..3000)
            .map(|i| match i % 4 {
                0 => format!("I\u{1}http://example.org/thing/{i}"),
                1 => format!("S\u{1}name {} of {i}", ["Berlin", "Tbilisi", "Bern"][i % 3]),
                2 => format!("L\u{1}berliner {i}\u{1}de"),
                _ => format!("T\u{1}http://www.w3.org/2001/XMLSchema#date\u{1}{i}"),
            })
            .collect();
        texts.push("I\u{1}http://example.org/thing".into());
        texts.sort();
        let Packed {
            heap,
            starts,
            prefixes,
        } = pack_texts(&texts);
        assert!(heap.len() < texts.iter().map(String::len).sum::<usize>() * 3 / 4);
        let starts = cells(&starts);
        let stored = Texts::new(&heap, &starts, &prefixes).unwrap();
        for (i, t) in texts.iter().enumerate() {
            assert_eq!(stored.get(i).unwrap(), t.as_str());
            assert_eq!(stored.find(t).unwrap(), Some(i));
        }
        for missing in ["", "I\u{1}http://example.org/thing/", "Z"] {
            assert_eq!(stored.find(missing).unwrap(), None);
        }
        let index = index_texts(&stored).unwrap();
        let (grams, ends) = (cells(&index.grams), cells(&index.ends));
        let all = cells(&(0..texts.len() as i64).collect::<Vec<_>>());
        for mode in ["contains", "starts", "ends"] {
            for pattern in [
                "",
                "B",
                "er",
                "Ber",
                "Berlin",
                "erliner 2",
                "name",
                "7",
                "zzz",
            ] {
                let test = Test::new(mode, pattern).unwrap();
                let scan: Vec<i64> = match_texts(&stored, &all, &test)
                    .unwrap()
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| **x == 1)
                    .map(|(i, _)| i as i64)
                    .collect();
                let found = search_texts(&stored, (&grams, &ends, &index.postings), &test);
                assert_eq!(found.unwrap(), scan, "{mode} {pattern}");
            }
        }
        let str_test = Test::new("str:contains", "thing/4").unwrap();
        assert!(match_texts(&stored, &all, &str_test).unwrap().contains(&1));
    }
}
