//! Term texts stored end to end, with each shared prefix kept once, and a
//! trigram index over the string literals among them.
//!
//! The prefix table is its own column: the number of prefixes, then each as a
//! length and its bytes. In the heap, text `i` runs from `starts[i]` to
//! `starts[i + 1]` and begins with the number of its prefix, counted from one,
//! or zero for none.
//!
//! A store's texts may be in any order. If they are not sorted, `order` lists
//! their rows by rising text and `place` is where each row stands in that list.
//! Several stores read as one, each continuing the rows of the one before it.
//!
//! A string literal is stored as "S", U+0001 and the string, or as "L", U+0001,
//! the string, U+0001 and a language tag.
use super::packed::{Parts, Short, View, boundary};
use super::{Value, columns::record};
use ebo_binary::{BlockAccess, BlockBytes, BlockPolicy, Bytes, Tensor};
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

fn bytes(cells: Vec<u8>) -> Checked<Value> {
    Tensor::new("UInt8".parse()?, vec![cells.len()], cells.into())
        .map(|v| Value::Dense(Box::new(v)))
}
fn vector(cells: &[u64]) -> Checked<Value> {
    let highest = cells.par_iter().copied().max().unwrap_or(0);
    Short::pack(highest, cells.par_iter().copied()).map(|v| Value::Dense(Box::new(v)))
}

/// Store texts in the order given, as the fields of a store without an index.
pub fn pack_texts<'a>(
    n: usize,
    text: impl Fn(usize) -> Checked<Cow<'a, str>>,
) -> Checked<Vec<(&'static str, Value)>> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for i in 0..n {
        let t = text(i)?;
        let p = prefix(&t);
        match counts.get_mut(p) {
            Some(n) => *n += 1,
            None => drop(counts.insert(p.to_owned(), 1)),
        }
    }
    let mut shared: Vec<(String, usize)> = counts
        .into_iter()
        .filter(|(p, n)| !p.is_empty() && *n >= SHARED)
        .collect();
    shared.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    shared.truncate(usize::from(u16::MAX));
    let mut prefixes = (shared.len() as u32).to_le_bytes().to_vec();
    let mut codes = HashMap::new();
    for (i, (p, _)) in shared.iter().enumerate() {
        prefixes.extend_from_slice(&(p.len() as u16).to_le_bytes());
        prefixes.extend_from_slice(p.as_bytes());
        codes.insert(p.as_str(), i as u16 + 1);
    }
    let mut heap = vec![];
    let mut starts = Vec::with_capacity(n + 1);
    for i in 0..n {
        let t = text(i)?;
        starts.push(heap.len() as u64);
        let head = prefix(&t);
        let (code, rest) = codes.get(head).map_or((0, &*t), |c| (*c, &t[head.len()..]));
        heap.extend_from_slice(&code.to_le_bytes());
        heap.extend_from_slice(rest.as_bytes());
    }
    starts.push(heap.len() as u64);
    Ok(vec![
        ("heap", bytes(heap)?),
        ("starts", vector(&starts)?),
        ("prefixes", bytes(prefixes)?),
    ])
}

const FRONT_ROWS: usize = 16;
const FRONT_MAX: usize = 4 << 20;

/// Physically compress the heap and postings of a packed text store. Keep the
/// ordinary layout as a fallback and compare a row-ID preserving front-coded
/// candidate, including its restart directory. Existing compact prefix codes
/// are still useful when IDs are not lexically ordered.
pub fn compress_text_store(value: &Value, policy: BlockPolicy) -> Checked<Value> {
    compress_text_store_with(value, policy, true)
}
/// Opt out of front coding on text-heavy segments; block compression still
/// preserves the ordinary namespace-prefix representation and exact row IDs.
pub fn compress_text_store_with(
    value: &Value,
    policy: BlockPolicy,
    front_coding: bool,
) -> Checked<Value> {
    let Value::Record(original) = value else {
        return Err("expected text store".into());
    };
    if policy.codec == ebo_binary::BlockCodec::Raw
        || original.contains_key("frontRows")
        || original.contains_key("heapBlocks")
        || original.contains_key("postingsBlocks")
    {
        return Ok(value.clone());
    }
    let mut fields = original.clone();
    let compress = |fields: &mut super::Fields, name: &str, blocks: &str| -> Checked<()> {
        if let Some(Value::Dense(t)) = fields.get(name) {
            if let Some(encoded) = BlockBytes::encode(t.bytes().as_slice(), 1, policy)? {
                fields.remove(name);
                let value = Tensor::new("UInt8".parse()?, vec![encoded.len()], encoded)?;
                fields.insert(blocks.to_owned(), Value::Dense(Box::new(value)));
            }
        }
        Ok(())
    };
    compress(&mut fields, "heap", "heapBlocks")?;
    compress(&mut fields, "postings", "postingsBlocks")?;
    if !front_coding {
        return Ok(Value::Record(fields));
    }
    // Front coding operates on the same immutable logical rows, not sorted IDs.
    let Some(Value::Dense(old_heap)) = original.get("heap") else {
        return Ok(Value::Record(fields));
    };
    if old_heap.byte_len() < policy.min_bytes {
        return Ok(Value::Record(fields));
    }
    let store = Store::of(value)?;
    let mut raw = Vec::new();
    let mut starts = Vec::new();
    let mut previous = String::new();
    let mut group = 0usize;
    for i in 0..store.len() {
        let text = store.get(i)?;
        if i % FRONT_ROWS == 0 {
            group = raw.len();
            starts.push(group as u64);
            previous.clear();
        }
        let lcp = previous
            .bytes()
            .zip(text.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let tail = &text.as_bytes()[lcp..];
        if raw.len() - group + 8 + tail.len() > FRONT_MAX || text.len() > FRONT_MAX {
            return Ok(Value::Record(fields));
        }
        raw.extend_from_slice(&(lcp as u32).to_le_bytes());
        raw.extend_from_slice(&(tail.len() as u32).to_le_bytes());
        raw.extend_from_slice(tail);
        previous.clear();
        previous.push_str(&text);
    }
    starts.push(raw.len() as u64);
    let mut front = fields.clone();
    for name in ["heap", "heapBlocks", "starts", "prefixes"] {
        front.remove(name);
    }
    front.insert("frontHeap".into(), bytes(raw)?);
    front.insert("frontStarts".into(), vector(&starts)?);
    front.insert("frontRows".into(), vector(&[store.len() as u64])?);
    compress(&mut front, "frontHeap", "frontHeapBlocks")?;
    let size = |f: &super::Fields| {
        f.values()
            .map(|v| match v {
                Value::Dense(t) => t.byte_len(),
                _ => 0,
            })
            .sum::<usize>()
    };
    if size(&front) < size(&fields) {
        fields = front;
    }
    Ok(Value::Record(fields))
}

/// Where each prefix lies in a prefix table.
fn prefixes(table: &[u8]) -> Checked<Vec<Range<usize>>> {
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

/// The date that many days after 1970-01-01.
pub fn date(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let part = z.rem_euclid(146_097);
    let year = (part - part / 1460 + part / 36524 - part / 146_096) / 365;
    let within = part - (365 * year + year / 4 - year / 100);
    let marched = (5 * within + 2) / 153;
    let month = if marched < 10 {
        marched + 3
    } else {
        marched - 9
    };
    format!(
        "{:04}-{month:02}-{:02}",
        year + era * 400 + i64::from(month < 3),
        within - (153 * marched + 2) / 5 + 1
    )
}
/// The time that many milliseconds after 1970, in UTC, without needless zeros.
pub fn moment(n: i64) -> String {
    let (day, time) = (n.div_euclid(86_400_000), n.rem_euclid(86_400_000));
    let (second, rest) = (time / 1000, time % 1000);
    let fraction = if rest == 0 {
        String::new()
    } else {
        format!(".{rest:03}").trim_end_matches('0').to_owned()
    };
    format!(
        "{}T{:02}:{:02}:{:02}{fraction}Z",
        date(day),
        second / 3600,
        second / 60 % 60,
        second % 60
    )
}
/// A store of typed literals that numbers stand for. The kinds are 0 for an
/// integer, 1 for a boolean, 2 for a date in days since 1970 and 3 for a time
/// in UTC in milliseconds since then.
pub fn value_texts(kinds: &[[u8; 8]], numbers: &[[u8; 8]]) -> Checked<Value> {
    // The years 0001 to 9999, so that no text needs a longer year.
    const DAYS: Range<i64> = -719_162..2_932_897;
    if kinds.len() != numbers.len() {
        return Err("columns differ in length".into());
    }
    let text = |i: usize| {
        let n = i64::from_le_bytes(numbers[i]);
        let (name, text) = match i64::from_le_bytes(kinds[i]) {
            0 => ("integer", n.to_string()),
            1 => ("boolean", (n != 0).to_string()),
            2 if DAYS.contains(&n) => ("date", date(n)),
            3 if DAYS.contains(&n.div_euclid(86_400_000)) => ("dateTime", moment(n)),
            _ => return Err(format!("no literal for {n}")),
        };
        Ok(format!("T{MARK}http://www.w3.org/2001/XMLSchema#{name}{MARK}{text}").into())
    };
    pack_texts(kinds.len(), text).map(record)
}

enum ByteStore {
    Raw(Bytes),
    Blocks(BlockBytes),
}
impl ByteStore {
    fn read(field: &impl Fn(&str) -> Option<Tensor>, raw: &str, blocks: &str) -> Checked<Self> {
        match (field(raw), field(blocks)) {
            (Some(t), None) => Ok(Self::Raw(t.bytes())),
            (None, Some(t)) => {
                let value = BlockBytes::read(t.bytes())?;
                if value.width() != 1 {
                    return Err("expected byte blocks".into());
                }
                Ok(Self::Blocks(value))
            }
            _ => Err(format!("expected exactly one of {raw} or {blocks}")),
        }
    }
    fn range(&self, range: Range<usize>) -> Checked<Cow<'_, [u8]>> {
        self.range_as(range, BlockAccess::Point)
    }
    fn range_as(&self, range: Range<usize>, access: BlockAccess) -> Checked<Cow<'_, [u8]>> {
        match self {
            Self::Raw(bytes) => bytes
                .as_slice()
                .get(range)
                .map(Cow::Borrowed)
                .ok_or_else(|| "text range outside heap".into()),
            Self::Blocks(blocks) => Ok(Cow::Owned(
                blocks.range_as(range, access)?.as_slice().to_vec(),
            )),
        }
    }
    fn len(&self) -> usize {
        match self {
            Self::Raw(v) => v.len(),
            Self::Blocks(v) => v.len(),
        }
    }
}
struct Index {
    grams: Short,
    ends: Short,
    postings: ByteStore,
}
// Across all immutable dictionaries, including snapshots pinned by readers.
// Contention or exhausted space only changes the choice of search algorithm.
const ROW_MASK: u32 = (1 << 20) - 1;
const LOOKUP_BYTES: usize = 320 << 20;
static USED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct SearchSlots(Vec<u32>);

impl SearchSlots {
    fn allocate(count: usize) -> Option<Self> {
        use std::sync::atomic::Ordering::Relaxed;
        let bytes = count.checked_mul(4)?;
        USED.fetch_update(Relaxed, Relaxed, |old| {
            old.checked_add(bytes).filter(|n| *n <= LOOKUP_BYTES)
        })
        .ok()?;
        let mut slots = Vec::new();
        if slots.try_reserve_exact(count).is_err() {
            USED.fetch_sub(bytes, Relaxed);
            return None;
        }
        slots.resize(count, 0);
        Some(Self(slots))
    }
}
impl Drop for SearchSlots {
    fn drop(&mut self) {
        USED.fetch_sub(self.0.len() * 4, std::sync::atomic::Ordering::Relaxed);
    }
}

/// One packed heap with what is known about it.
pub struct Store {
    heap: ByteStore,
    starts: Short,
    table: Bytes,
    prefixes: Vec<Range<usize>>,
    /// Front-coded strings restart every FRONT_ROWS; starts index groups,
    /// not individual strings. Logical row IDs never change.
    front: bool,
    size: usize,
    /// The rows in text order, and where each row stands in it.
    sorted: Option<(Short, Short)>,
    index: Option<Index>,
    search_slots: std::sync::OnceLock<Option<SearchSlots>>,
    probes: std::sync::atomic::AtomicUsize,
}
impl Store {
    /// Read a store from its named columns.
    pub fn read(field: impl Fn(&str) -> Option<Tensor>) -> Checked<Self> {
        let need = |name: &str| field(name).ok_or_else(|| format!("a text store lacks {name}"));
        let short = |name: &str| Short::of(&need(name)?);
        let front = field("frontRows").is_some();
        let (table, starts, size, heap) = if front {
            if field("heap").is_some()
                || field("heapBlocks").is_some()
                || field("starts").is_some()
                || field("prefixes").is_some()
            {
                return Err("ambiguous front-coded text store".into());
            }
            let rows = short("frontRows")?;
            let size = usize::try_from(rows.view().get(0).ok_or("missing front row count")?)
                .map_err(|_| "front row count out of range")?;
            let starts = short("frontStarts")?;
            if rows.view().len() != 1 || starts.view().len() != size.div_ceil(FRONT_ROWS) + 1 {
                return Err("invalid front-coded text store shape".into());
            }
            (
                vec![0; 4].into(),
                starts,
                size,
                ByteStore::read(&field, "frontHeap", "frontHeapBlocks")?,
            )
        } else {
            let table = need("prefixes")?.bytes();
            let starts = short("starts")?;
            let size = starts.view().len().saturating_sub(1);
            (
                table,
                starts,
                size,
                ByteStore::read(&field, "heap", "heapBlocks")?,
            )
        };
        let view = starts.view();
        if view.get(0) != Some(0)
            || view.get(view.len().saturating_sub(1)) != Some(heap.len() as u64)
        {
            return Err("text heap boundary mismatch".into());
        }
        let sorted = if field("order").is_some() {
            let (order, place) = (short("order")?, short("place")?);
            if order.view().len() != size || place.view().len() != size {
                return Err("the order of a text store has the wrong length".into());
            }
            Some((order, place))
        } else {
            None
        };
        let index = if field("grams").is_some() {
            Some(Index {
                grams: short("grams")?,
                ends: short("ends")?,
                postings: ByteStore::read(&field, "postings", "postingsBlocks")?,
            })
        } else {
            None
        };
        Ok(Self {
            heap,
            starts,
            prefixes: prefixes(table.as_slice())?,
            table,
            front,
            size,
            sorted,
            search_slots: Default::default(),
            probes: Default::default(),
            index,
        })
    }
    fn of(v: &Value) -> Checked<Self> {
        let Value::Record(r) = v else {
            return Err("expected a text store".into());
        };
        Self::read(|name| match r.get(name) {
            Some(Value::Dense(t)) => Some(*t.clone()),
            _ => None,
        })
    }
    pub fn len(&self) -> usize {
        self.size
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn parts(&self, i: usize) -> Checked<(&[u8], Cow<'_, [u8]>)> {
        if i >= self.size {
            return Err(format!("no text at position {i}"));
        }
        let starts = self.starts.view();
        if self.front {
            let group = i / FRONT_ROWS;
            let from = usize::try_from(starts.get(group).ok_or("missing front group")?)
                .map_err(|_| "front group offset too large")?;
            let to = usize::try_from(starts.get(group + 1).ok_or("missing front group end")?)
                .map_err(|_| "front group offset too large")?;
            if to.saturating_sub(from) > FRONT_MAX {
                return Err("front group too large".into());
            }
            let decode = |bytes: &[u8]| -> Checked<Vec<u8>> {
                let mut at = 0;
                let mut text = Vec::new();
                for _ in 0..=i % FRONT_ROWS {
                    let fields = bytes.get(at..at + 8).ok_or("damaged front group")?;
                    let lcp = u32::from_le_bytes(fields[..4].try_into().unwrap()) as usize;
                    let n = u32::from_le_bytes(fields[4..].try_into().unwrap()) as usize;
                    at += 8;
                    if lcp > text.len() || lcp.checked_add(n).is_none_or(|n| n > FRONT_MAX) {
                        return Err("damaged front prefix".into());
                    }
                    text.truncate(lcp);
                    let tail = bytes.get(at..at + n).ok_or("damaged front suffix")?;
                    text.extend_from_slice(tail);
                    at += n;
                }
                Ok(text)
            };
            let text = match &self.heap {
                ByteStore::Raw(bytes) => decode(
                    bytes
                        .as_slice()
                        .get(from..to)
                        .ok_or("front range outside heap")?,
                )?,
                ByteStore::Blocks(blocks) => {
                    decode(blocks.range_as(from..to, BlockAccess::Point)?.as_slice())?
                }
            };
            return Ok((&[], Cow::Owned(text)));
        }
        let from = usize::try_from(starts.get(i).ok_or("missing text offset")?)
            .map_err(|_| "text offset too large")?;
        let to = usize::try_from(starts.get(i + 1).ok_or("missing text end")?)
            .map_err(|_| "text offset too large")?;
        let entry = self.heap.range(from..to)?;
        let prefix_code = entry.get(..2).ok_or("damaged text prefix")?;
        let prefix = match u16::from_le_bytes(prefix_code.try_into().unwrap()) {
            0 => &[][..],
            n => self
                .table
                .as_slice()
                .get(
                    self.prefixes
                        .get(usize::from(n) - 1)
                        .ok_or("bad text prefix code")?
                        .clone(),
                )
                .ok_or("bad text prefix")?,
        };
        let rest = match entry {
            Cow::Borrowed(bytes) => Cow::Borrowed(&bytes[2..]),
            Cow::Owned(mut bytes) => {
                bytes.drain(..2);
                Cow::Owned(bytes)
            }
        };
        Ok((prefix, rest))
    }
    pub fn get(&self, i: usize) -> Checked<Cow<'_, str>> {
        let (prefix, rest) = self.parts(i)?;
        if prefix.is_empty() {
            return match rest {
                Cow::Borrowed(bytes) => std::str::from_utf8(bytes)
                    .map(Cow::Borrowed)
                    .map_err(|_| "a text is not UTF-8".into()),
                Cow::Owned(bytes) => String::from_utf8(bytes)
                    .map(Cow::Owned)
                    .map_err(|_| "a text is not UTF-8".into()),
            };
        }
        let head = std::str::from_utf8(prefix).map_err(|_| "a text is not UTF-8".to_string())?;
        let tail =
            std::str::from_utf8(rest.as_ref()).map_err(|_| "a text is not UTF-8".to_string())?;
        Ok(Cow::Owned([head, tail].concat()))
    }
    fn compare(&self, i: usize, wanted: &[u8]) -> Checked<Ordering> {
        let (prefix, rest) = self.parts(i)?;
        let (head, tail) = wanted.split_at(prefix.len().min(wanted.len()));
        Ok(prefix.cmp(head).then_with(|| rest.as_ref().cmp(tail)))
    }
    // Compact open addressing for repeatedly searched heaps. The low
    // 20 bits store the physical row plus one. A tag never proves equality.
    fn search_hash(text: &str) -> usize {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut h);
        h.finish() as usize
    }

    fn build_slots(&self) -> Option<SearchSlots> {
        // Keep at least one empty slot for termination. Rounding 2*n up to
        // a power of two wastes most of the shared budget on large heaps.
        let mut index = SearchSlots::allocate(self.size + self.size.div_ceil(2))?;
        let slots = &mut index.0;
        let order = self.sorted.as_ref().map(|(order, _)| order.view());
        let mut previous = None;
        for position in 0..self.size {
            let row = order.map_or(position, |o| o.at(position) as usize);
            let text = self.get(row).ok()?;
            // Bare packed heaps can be unordered. Do not change binary-search
            // semantics for those, invalid permutations, or duplicate keys.
            if let Some(last) = previous
                && last >= text
            {
                return None;
            }
            let h = Self::search_hash(&text);
            previous = Some(text);
            let tag = h as u32 & !ROW_MASK;
            let mut i = h % slots.len();
            while slots[i] != 0 {
                i = if i + 1 == slots.len() { 0 } else { i + 1 };
            }
            slots[i] = tag | (row as u32 + 1);
        }
        Some(index)
    }

    /// The row of a text.
    pub fn find(&self, wanted: &str) -> Checked<Option<usize>> {
        if (1..=524288).contains(&self.size)
            && !self.front
            && matches!(self.heap, ByteStore::Raw(_))
            && (self.search_slots.get().is_some()
                || self
                    .probes
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    >= (self.size / 256).max(128))
            && let Some(slots) = self.search_slots.get_or_init(|| self.build_slots())
        {
            let slots = &slots.0;
            let h = Self::search_hash(wanted);
            let mut i = h % slots.len();
            while slots[i] != 0 {
                let row = (slots[i] as usize & ROW_MASK as usize) - 1;
                if (slots[i] ^ h as u32) & !ROW_MASK == 0
                    && self.compare(row, wanted.as_bytes())? == Ordering::Equal
                {
                    return Ok(Some(row));
                }
                i = if i + 1 == slots.len() { 0 } else { i + 1 };
            }
            return Ok(None);
        }
        self.binary_find(wanted)
    }

    fn binary_find(&self, wanted: &str) -> Checked<Option<usize>> {
        let order = self.sorted.as_ref().map(|(order, _)| order.view());
        let (mut low, mut high) = (0, self.len());
        while low < high {
            let mid = low + (high - low) / 2;
            let row = order.map_or(mid, |o| o.at(mid) as usize);
            match self.compare(row, wanted.as_bytes())? {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => return Ok(Some(row)),
            }
        }
        Ok(None)
    }
}

/// Stores that read as one.
pub struct Stores(Parts<Store>);
impl Stores {
    pub fn new(stores: Vec<Store>) -> Self {
        Self(Parts::new(stores, Store::len))
    }
    pub fn of(v: &Value) -> Checked<Self> {
        let Value::List(stores) = v else {
            return Err("expected a list of text stores".into());
        };
        Ok(Self::new(
            stores.iter().map(Store::of).collect::<Checked<_>>()?,
        ))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// The text at a row, or nothing outside the stores.
    pub fn get(&self, row: i64) -> Checked<Option<Cow<'_, str>>> {
        self.0
            .find(row)
            .map(|(k, i)| self.0.parts[k].get(i))
            .transpose()
    }
    pub fn find(&self, wanted: &str) -> Checked<Option<usize>> {
        for (store, from) in self.0.parts.iter().zip(&self.0.from) {
            if let Some(i) = store.find(wanted)? {
                return Ok(Some(from + i));
            }
        }
        Ok(None)
    }
    fn each<T: Send>(
        rows: &[[u8; 8]],
        f: impl Fn(i64) -> Checked<T> + Sync + Send,
    ) -> Checked<Vec<T>> {
        let f = |row: &[u8; 8]| f(i64::from_le_bytes(*row));
        if rows.len() < PARALLEL {
            rows.iter().map(f).collect()
        } else {
            rows.par_iter().map(f).collect()
        }
    }

    /// Test the text at each row. A row outside the stores gives -1.
    ///
    /// Each immutable dictionary ID has the same answer to this particular
    /// test. For cold stores, evaluate repeated IDs once in a bounded chunk;
    /// stop memoizing nearly unique chunks so a high-cardinality scan does
    /// not build a second dictionary. No cache survives the test call.
    pub fn test(&self, rows: &[[u8; 8]], test: &Test) -> Checked<Vec<i64>> {
        const PROBE: usize = 128;
        const MIN_HITS: usize = 8;
        const MAX_MEMO: usize = 512;
        let evaluate =
            |row| -> Checked<i64> { Ok(self.get(row)?.map_or(-1, |text| test.apply(&text))) };
        let cold = self
            .0
            .parts
            .iter()
            .any(|store| store.front || matches!(&store.heap, ByteStore::Blocks(_)));
        if !cold || rows.len() < PROBE {
            return Self::each(rows, evaluate);
        }
        let mut out = vec![-1; rows.len()];
        let run = |(rows, out): (&[[u8; 8]], &mut [i64])| -> Checked<()> {
            let mut memo = HashMap::with_capacity(PROBE);
            let mut hits = 0;
            let mut enabled = true;
            for (i, (row, slot)) in rows.iter().zip(out.iter_mut()).enumerate() {
                let row = i64::from_le_bytes(*row);
                if i == PROBE && hits < MIN_HITS {
                    enabled = false;
                    memo.clear();
                }
                if row < 0 {
                    *slot = -1;
                    continue;
                }
                if enabled && let Some(result) = memo.get(&row) {
                    *slot = *result;
                    hits += 1;
                    continue;
                }
                // A damaged compressed text still fails the whole call.
                let result = evaluate(row)?;
                if enabled && memo.len() < MAX_MEMO {
                    memo.insert(row, result);
                }
                *slot = result;
            }
            Ok(())
        };
        if rows.len() < PARALLEL {
            run((rows, &mut out))?;
        } else {
            rows.par_chunks(PARALLEL)
                .zip(out.par_chunks_mut(PARALLEL))
                .try_for_each(run)?;
        }
        Ok(out)
    }

    /// The rising rows of the string literals that pass a test of kind
    /// "contains", "starts" or "ends".
    pub fn search(&self, test: &Test) -> Checked<Vec<i64>> {
        if test.any || test.fold.is_some() || !["contains", "starts", "ends"].contains(&test.mode) {
            return Err(format!("cannot search for {}", test.mode));
        }
        let mut out = vec![];
        for (store, from) in self.0.parts.iter().zip(&self.0.from) {
            out.extend(search(store, test)?.into_iter().map(|i| i + *from as i64));
        }
        Ok(out)
    }

    /// Numbers that rise with the text people read in a term, equal for equal
    /// texts. A language tag or datatype decides between equal texts.
    pub fn rank(&self, rows: &[[u8; 8]]) -> Checked<Vec<i64>> {
        // Terms of one kind in one indexed store are already sorted. A store
        // that was only packed may be in any order.
        let kind = |row: i64| -> Checked<Option<(usize, u8)>> {
            let Some((k, i)) = self.0.find(row) else {
                return Ok(None);
            };
            let (prefix, rest) = self.0.parts[k].parts(i)?;
            Ok(prefix.first().or(rest.first()).map(|b| (k, *b)))
        };
        let first = rows
            .iter()
            .map(|r| kind(i64::from_le_bytes(*r)))
            .find_map(|k| k.transpose())
            .transpose()?;
        let Some(first) = first else {
            return Ok(vec![-1; rows.len()]);
        };
        let same = |row: &[u8; 8]| {
            kind(i64::from_le_bytes(*row)).is_ok_and(|k| k.is_none_or(|k| k == first))
        };
        let known = self.0.parts[first.0].index.is_some();
        if known && first.1 != b'T' && rows.par_iter().all(same) {
            let place = self.0.parts[first.0].sorted.as_ref();
            let place = place.map(|(_, place)| place.view());
            return Self::each(rows, |row| {
                Ok(self.0.find(row).map_or(-1, |(_, i)| {
                    place.map_or(i as i64, |p: View| p.at(i) as i64)
                }))
            });
        }
        let mut used: Vec<i64> = rows.iter().map(|r| i64::from_le_bytes(*r)).collect();
        used.par_sort_unstable();
        used.dedup();
        let texts = used
            .par_iter()
            .map(|row| self.get(*row))
            .collect::<Checked<Vec<_>>>()?;
        let keys: Vec<(&str, &str)> = texts
            .par_iter()
            .map(|t| t.as_deref().map_or(("", ""), readable))
            .collect();
        let mut order: Vec<usize> = (0..used.len()).collect();
        order.par_sort_unstable_by_key(|i| keys[*i]);
        let mut ranks = vec![0; used.len()];
        let mut rank = 0;
        for (i, at) in order.iter().enumerate() {
            rank += i64::from(i > 0 && keys[order[i - 1]] != keys[*at]);
            ranks[*at] = rank;
        }
        Self::each(rows, |row| {
            Ok(used
                .binary_search(&row)
                .map_or(-1, |i| if texts[i].is_some() { ranks[i] } else { -1 }))
        })
    }

    /// One store with the same texts at the same rows, sorted and indexed.
    pub fn join(&self) -> Checked<Value> {
        let n = self.len();
        let size = u32::try_from(n).map_err(|_| "too many texts in one store")?;
        let entry = |i: usize| {
            let (k, i) = self.0.part(i).ok_or("no such text")?;
            self.0.parts[k].parts(i)
        };
        let mut fields = pack_texts(n, |i| Ok(self.get(i as i64)?.unwrap_or_default()))?;
        // A damaged text fails above, so none does here.
        let less = |a: usize, b: usize| match (entry(a), entry(b)) {
            (Ok(a), Ok(b)) => {
                let a = (a.0, a.1.as_ref());
                let b = (b.0, b.1.as_ref());
                let bytes = |x: (&'_ [u8], &'_ [u8])| x.0.len() + x.1.len();
                let read = |x: (&[u8], &[u8]), i: usize| {
                    if i < x.0.len() {
                        x.0[i]
                    } else {
                        x.1[i - x.0.len()]
                    }
                };
                if a.0 == b.0 {
                    return a.1.cmp(b.1);
                }
                let shared = bytes(a).min(bytes(b));
                (0..shared)
                    .map(|i| read(a, i).cmp(&read(b, i)))
                    .find(|o| o.is_ne())
                    .unwrap_or_else(|| bytes(a).cmp(&bytes(b)))
            }
            _ => Ordering::Equal,
        };
        if !(1..n).into_par_iter().all(|i| less(i - 1, i).is_lt()) {
            let mut order: Vec<u32> = (0..size).collect();
            order.par_sort_by(|a, b| less(*a as usize, *b as usize));
            let mut place = vec![0u64; n];
            for (i, row) in order.iter().enumerate() {
                place[*row as usize] = i as u64;
            }
            let order = Short::pack(u64::from(size), order.par_iter().map(|x| u64::from(*x)))?;
            fields.push(("order", Value::Dense(Box::new(order))));
            fields.push(("place", vector(&place)?));
        }
        let index = index_texts(self)?;
        fields.push(("grams", vector(&index.grams)?));
        fields.push(("ends", vector(&index.ends)?));
        fields.push(("postings", bytes(index.postings)?));
        Ok(record(fields))
    }
}

/// The text people read in a term, then its language tag or datatype.
fn readable(key: &str) -> (&str, &str) {
    let Some((kind, rest)) = key.split_once(MARK) else {
        return (key, "");
    };
    match kind {
        "L" => rest.rsplit_once(MARK).unwrap_or((rest, "")),
        "T" => rest.split_once(MARK).map_or((rest, ""), |(q, x)| (x, q)),
        _ => (rest, ""),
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
    /// Change the case before testing, as LCASE and UCASE do.
    fold: Option<bool>,
    pattern: &'a str,
    regex: Option<std::sync::Arc<regex::Regex>>,
}
impl<'a> Test<'a> {
    /// `mode` is "contains", "starts", "ends", "equals", "regex", "language"
    /// or "length", which counts characters instead of testing. The prefix
    /// "str:" also tests IRIs and typed literals by their own text, and then
    /// "lower:" or "upper:" changes the case first.
    pub fn new(mode: &'a str, pattern: &'a str) -> Checked<Self> {
        let (mode, any) = mode
            .strip_prefix("str:")
            .map_or((mode, false), |m| (m, true));
        let (mode, fold) = if let Some(m) = mode.strip_prefix("lower:") {
            (m, Some(false))
        } else if let Some(m) = mode.strip_prefix("upper:") {
            (m, Some(true))
        } else {
            (mode, None)
        };
        let known = [
            "contains", "starts", "ends", "equals", "regex", "language", "length",
        ];
        if !known.contains(&mode) {
            return Err(format!("unknown text test {mode}"));
        }
        let regex = (mode == "regex")
            .then(|| super::portable::regex(pattern).map_err(|e| e.to_string()))
            .transpose()?;
        Ok(Self {
            mode,
            any,
            fold,
            pattern,
            regex,
        })
    }
    fn holds(&self, text: &str) -> bool {
        match self.mode {
            "contains" => text.contains(self.pattern),
            "starts" => text.starts_with(self.pattern),
            "ends" => text.ends_with(self.pattern),
            "equals" => text == self.pattern,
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
        let Some(text) = text else {
            return -1;
        };
        let text = match self.fold {
            None => text.into(),
            Some(false) => std::borrow::Cow::Owned(text.to_lowercase()),
            Some(true) => std::borrow::Cow::Owned(text.to_uppercase()),
        };
        match self.mode {
            "length" => text.chars().count() as i64,
            // A text with a language tag equals no plain text.
            "equals" if found.is_some_and(|(_, tag)| !tag.is_empty()) => 0,
            _ => i64::from(self.holds(&text)),
        }
    }
}

/// For every run of three bytes in a string literal, the texts that hold it.
/// Each list is the gaps between rising positions, seven bits to a byte.
struct Trigrams {
    grams: Vec<u64>,
    /// Where each list ends, after a leading zero.
    ends: Vec<u64>,
    postings: Vec<u8>,
}

fn grams(text: &[u8]) -> impl Iterator<Item = u64> + '_ {
    text.windows(3)
        .map(|w| u64::from(w[0]) << 16 | u64::from(w[1]) << 8 | u64::from(w[2]))
}

fn index_texts(texts: &Stores) -> Checked<Trigrams> {
    let mut lists: HashMap<u64, (u32, Vec<u8>)> = HashMap::new();
    let mut seen = vec![];
    for i in 0..texts.len() {
        let key = texts.get(i as i64)?.unwrap_or_default();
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
        out.ends.push(out.postings.len() as u64);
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

/// The rising rows of one store whose string literals pass a test. The index
/// narrows what has to be read once the pattern has three bytes.
fn search(store: &Store, test: &Test) -> Checked<Vec<i64>> {
    let mut lists = vec![];
    if let Some(index) = &store.index {
        let (keys, ends) = (index.grams.view(), index.ends.view());
        for gram in grams(test.pattern.as_bytes()) {
            let k = boundary(0, keys.len(), |i| keys.at(i) < gram);
            if keys.get(k) != Some(gram) {
                return Ok(vec![]);
            }
            let (a, b) = ends
                .get(k)
                .zip(ends.get(k + 1))
                .ok_or("the text index is damaged")?;
            let range = usize::try_from(a).map_err(|_| "postings offset too large")?
                ..usize::try_from(b).map_err(|_| "postings offset too large")?;
            if range.start > range.end || range.end > index.postings.len() {
                return Err("the text index is damaged".into());
            }
            lists.push((&index.postings, range));
        }
    }
    lists.sort_unstable_by_key(|(_, range)| range.len());
    let mut found: Option<Vec<usize>> = None;
    for (postings, range) in lists {
        // Reading candidate texts is cheaper than inflating a far longer list.
        if found.as_ref().is_some_and(|f| range.len() / 16 > f.len()) {
            break;
        }
        let list = postings.range_as(range, BlockAccess::Scan)?;
        found = Some(match found {
            None => decode(list.as_ref()).collect(),
            Some(found) => {
                let mut other = decode(list.as_ref()).peekable();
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
    let candidates = found.unwrap_or_else(|| (0..store.len()).collect());
    let check = |i: usize| -> Checked<Option<i64>> {
        Ok((test.apply(&store.get(i)?) == 1).then_some(i as i64))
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

    fn store(texts: &[String]) -> Value {
        record(pack_texts(texts.len(), |i| Ok(Cow::Borrowed(texts[i].as_str()))).unwrap())
    }
    fn cells(xs: impl IntoIterator<Item = i64>) -> Vec<[u8; 8]> {
        xs.into_iter().map(i64::to_le_bytes).collect()
    }

    #[test]
    fn indexed_find_matches_binary_rows_and_misses() {
        for n in [1, 127, 512, 4096, 4097, 70001] {
            let mut rows = (0..n)
                .rev()
                .map(|i| format!("I\u{1}urn:δοκιμή/{i}"))
                .collect::<Vec<_>>();
            let unordered = Store::of(&store(&rows)).unwrap();
            for key in rows.iter().cycle().take(512) {
                assert_eq!(unordered.find(key), unordered.binary_find(key));
            }
            rows.sort();
            for duplicate in [false, true] {
                if duplicate {
                    rows.push(rows.last().unwrap().clone());
                }
                let heap = Store::of(&store(&rows)).unwrap();
                for i in 0..(n + 512) {
                    let key = format!("I\u{1}urn:δοκιμή/{}", (i * 73) % (n + 193));
                    assert_eq!(heap.find(&key), heap.binary_find(&key));
                }
                for key in &rows {
                    assert_eq!(heap.find(key), heap.binary_find(key));
                }
                if !duplicate {
                    assert!(matches!(heap.search_slots.get(), Some(Some(_))));
                }
            }
        }
    }

    #[test]
    fn values_are_spelled() {
        let kinds = cells([0, 1, 2, 2, 3, 3]);
        let numbers = cells([-7, 1, -1, 19_782, -1, 1_709_201_472_050]);
        let store = Store::of(&value_texts(&kinds, &numbers).unwrap()).unwrap();
        let read = |i| readable(&store.get(i).unwrap()).0.to_owned();
        assert_eq!(
            (0..6).map(read).collect::<Vec<_>>(),
            [
                "-7",
                "true",
                "1969-12-31",
                "2024-02-29",
                "1969-12-31T23:59:59.999Z",
                "2024-02-29T10:11:12.05Z"
            ]
        );
        assert!(value_texts(&cells([2]), &cells([i64::MAX])).is_err());
    }

    #[test]
    fn stores_find_search_rank_and_join() {
        let texts: Vec<String> = (0..3000)
            .map(|i| match i % 4 {
                0 => format!("I\u{1}http://example.org/thing/{i}"),
                1 => format!("S\u{1}name {} of {i}", ["Berlin", "Tbilisi", "Bern"][i % 3]),
                2 => format!("L\u{1}berliner {i}\u{1}de"),
                _ => format!("T\u{1}http://www.w3.org/2001/XMLSchema#date\u{1}{i}"),
            })
            .collect();
        let raw = |list: Vec<Value>| Stores::of(&Value::List(list.into())).unwrap();
        let mut sorted = texts.clone();
        sorted.sort();
        let all = cells(0..3000);
        // One sorted store, one in any order, and several of both.
        let one = |xs: &[String]| raw(vec![store(xs)]).join().unwrap();
        for (texts, stores) in [
            (sorted.clone(), raw(vec![one(&sorted)])),
            (texts.clone(), raw(vec![one(&texts)])),
            (
                texts.clone(),
                raw(vec![
                    one(&texts[..2000]),
                    one(&texts[2000..2001]),
                    one(&texts[2001..]),
                ]),
            ),
        ] {
            for (i, t) in texts.iter().enumerate() {
                assert_eq!(stores.get(i as i64).unwrap().unwrap(), t.as_str());
                assert_eq!(stores.find(t).unwrap(), Some(i));
            }
            assert_eq!(stores.get(3000).unwrap(), None);
            for missing in ["", "I\u{1}http://example.org/thing/", "Z"] {
                assert_eq!(stores.find(missing).unwrap(), None);
            }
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
                    let scan = stores.test(&all, &test).unwrap();
                    let scan: Vec<i64> = (0..3000).filter(|i| scan[*i as usize] == 1).collect();
                    assert_eq!(stores.search(&test).unwrap(), scan, "{mode} {pattern}");
                }
            }
            let packed = raw(vec![store(&texts)]);
            for (stores, kinds) in ["ISLT", "S", "SL"]
                .iter()
                .flat_map(|k| [(&stores, k), (&packed, k)])
            {
                let rows: Vec<i64> = (0..3000)
                    .filter(|i| kinds.contains(&texts[*i as usize][..1]))
                    .collect();
                let ranks = stores.rank(&cells(rows.clone())).unwrap();
                let mut by_rank: Vec<usize> = (0..rows.len()).collect();
                by_rank.sort_by_key(|i| ranks[*i]);
                let read = |i: &usize| readable(&texts[rows[*i] as usize]);
                assert!(by_rank.windows(2).all(|w| read(&w[0]) < read(&w[1])));
            }
        }
        let test = Test::new("str:contains", "thing/4").unwrap();
        assert!(
            raw(vec![one(&sorted)])
                .test(&all, &test)
                .unwrap()
                .contains(&1)
        );
        let size = |v: Value| Store::of(&v).unwrap().heap.len();
        assert!(size(one(&sorted)) < sorted.iter().map(String::len).sum::<usize>() * 3 / 4);
    }
    #[test]
    fn compressed_texts_preserve_exact_rows_lookup_and_postings() {
        let mut texts: Vec<_> = (0..4096)
            .map(|i| match i % 4 {
                0 => format!("I\u{1}urn:example:history:resource:{i:08}"),
                1 => format!(
                    "S\u{1}A long shared description with Unicode λ and phrase number {i:08}"
                ),
                2 => format!(
                    "L\u{1}A long shared description with Unicode λ and number {i:08}\u{1}en"
                ),
                _ => format!("T\u{1}http://www.w3.org/2001/XMLSchema#decimal\u{1}00{i}.00"),
            })
            .collect();
        // Exercise unsorted IDs and order/place.
        texts.rotate_left(37);
        let joined = Stores::of(&Value::List(vec![store(&texts)].into()))
            .unwrap()
            .join()
            .unwrap();
        let raw = Stores::of(&Value::List(vec![joined.clone()].into())).unwrap();
        for codec in [ebo_binary::BlockCodec::Lz4, ebo_binary::BlockCodec::Zstd] {
            let policy = BlockPolicy {
                codec,
                block_bytes: 4096,
                min_bytes: 0,
            };
            let compressed = compress_text_store(&joined, policy).unwrap();
            let Value::Record(f) = &compressed else {
                panic!()
            };
            assert!(f.contains_key("heapBlocks") || f.contains_key("frontRows"));
            let got = Stores::of(&Value::List(vec![compressed].into())).unwrap();
            for (i, expected) in texts.iter().enumerate() {
                assert_eq!(
                    got.get(i as i64).unwrap().as_deref(),
                    Some(expected.as_str())
                );
                assert_eq!(got.find(expected).unwrap(), Some(i));
            }
            for pattern in ["Unicode", "phrase number", "λ", "notfound", "000010"] {
                let test = Test::new("contains", pattern).unwrap();
                assert_eq!(got.search(&test).unwrap(), raw.search(&test).unwrap());
            }
            assert_eq!(
                got.rank(&cells([0, 3, 10, 100, 4095])).unwrap(),
                raw.rank(&cells([0, 3, 10, 100, 4095])).unwrap()
            );
        }
    }
    #[test]
    fn cold_text_match_memo_and_no_front_preserve_exact_results() {
        let texts: Vec<_> = (0..4096)
            .map(|i| format!("S\u{1}repeated text λ {i:08}"))
            .collect();
        let joined = Stores::of(&Value::List(vec![store(&texts)].into()))
            .unwrap()
            .join()
            .unwrap();
        let raw = Stores::of(&Value::List(vec![joined.clone()].into())).unwrap();
        let policy = BlockPolicy {
            codec: ebo_binary::BlockCodec::Zstd,
            block_bytes: 4096,
            min_bytes: 0,
        };
        let test = Test::new("regex", "λ 0000000[0-9]$").unwrap();
        let repeated = cells((0..20000).map(|i| if i % 13 == 0 { -1 } else { (i % 20) as i64 }));
        let unique = cells((0..4096).chain([99_999, -1]));
        let expected = raw.test(&repeated, &test).unwrap();
        assert!([-1, 0, 1].iter().all(|result| expected.contains(result)));
        for front in [false, true] {
            let packed = compress_text_store_with(&joined, policy, front).unwrap();
            let Value::Record(fields) = &packed else {
                panic!()
            };
            if !front {
                assert!(!fields.contains_key("frontRows"));
                assert!(fields.contains_key("heapBlocks"));
            }
            let cold = Stores::of(&Value::List(vec![packed].into())).unwrap();
            assert_eq!(cold.test(&repeated, &test).unwrap(), expected);
            assert_eq!(
                cold.test(&unique, &test).unwrap(),
                raw.test(&unique, &test).unwrap()
            );
            for i in [0, 17, 4000, 4095] {
                assert_eq!(cold.get(i).unwrap(), raw.get(i).unwrap());
            }
        }
    }
}
