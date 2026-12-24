//! Reading RDF files and requests into numbered quads, ready to become a layer.
use crate::{
    R,
    data::{self, Data, NONE, Tree},
};
use ebo_binary::{Archive, Bytes, Tensor};
use ebo_runtime::program::Stores;
use oxrdf::{GraphName, NamedNode, NamedOrBlankNode, Quad, Term};
use oxrdfio::{RdfFormat, RdfParser};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{BufReader, Read},
    path::Path,
    sync::Arc,
};

pub type Row = [i64; 4];

/// What a commit changes. Terms and quads already have their final numbers,
/// so applying it again changes nothing.
#[derive(Clone, Default)]
pub struct Delta {
    /// The identifier of the first new term. The others follow it.
    pub first: usize,
    pub terms: Vec<Box<str>>,
    pub added: Vec<Row>,
    pub removed: Vec<Row>,
    /// What the derived facts gain and lose with it.
    pub derived_added: Vec<Row>,
    pub derived_removed: Vec<Row>,
}
impl Delta {
    /// Whether it changes no quad.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.derived_added.is_empty()
            && self.derived_removed.is_empty()
    }
    /// One change that does the same as several in a row.
    pub fn joined(deltas: Vec<Self>) -> R<Self> {
        let mut out = Self::default();
        let plain = deltas.iter().all(|d| d.removed.is_empty());
        // What happened last to each quad.
        let mut there: HashMap<Row, bool> = HashMap::new();
        let mut derived: HashMap<Row, bool> = HashMap::new();
        for d in deltas {
            derived.extend(d.derived_removed.into_iter().map(|r| (r, false)));
            derived.extend(d.derived_added.into_iter().map(|r| (r, true)));
            if out.terms.is_empty() {
                out.first = d.first;
            } else if !d.terms.is_empty() && d.first != out.first + out.terms.len() {
                return Err("the numbers of new terms do not continue".into());
            }
            out.terms.extend(d.terms);
            if plain {
                out.added.extend(d.added);
            } else {
                there.extend(d.removed.into_iter().map(|r| (r, false)));
                there.extend(d.added.into_iter().map(|r| (r, true)));
            }
        }
        for (row, there) in there {
            if there {
                out.added.push(row);
            } else {
                out.removed.push(row);
            }
        }
        for (row, there) in derived {
            if there {
                out.derived_added.push(row);
            } else {
                out.derived_removed.push(row);
            }
        }
        Ok(out)
    }
    /// Leave out the terms that a store already has.
    pub fn after(mut self, known: usize) -> R<Self> {
        if !self.terms.is_empty() && self.first > known {
            return Err("the store lacks terms that the log refers to".into());
        }
        let old = known.saturating_sub(self.first).min(self.terms.len());
        self.terms.drain(..old);
        self.first = known;
        Ok(self)
    }
    /// The columns that `change` of store.ebo reads. `texts` are those of the
    /// store that this changes.
    pub fn columns(&self, texts: &Stores) -> R<Tree> {
        let quads = |rows: &[Row]| -> R<Tree> {
            let column = |k: usize| Ok(Tree::Cells(data::ints(rows.iter().map(|r| r[k]))?));
            Ok(Tree::List((0..4).map(column).collect::<R<_>>()?))
        };
        let terms = if self.terms.is_empty() {
            vec![]
        } else {
            let new: HashMap<&str, usize> = self.terms.iter().map(|t| &**t).zip(0..).collect();
            let find = |key: &str| -> R<i64> {
                if let Some(id) = data::inline_key(key) {
                    return Ok(id);
                }
                let found = match new.get(key) {
                    Some(i) => Some(self.first + i),
                    None => texts.find(key)?,
                };
                Ok(found.ok_or("a part of a triple term is missing")? as i64)
            };
            vec![data::term_columns(self.first as i64, &self.terms, find)?]
        };
        // What only rules see is told apart by its predicate.
        let helping = crate::reason::HELPERS
            .iter()
            .map(|name| -> R<Option<i64>> {
                let key = data::key(&NamedNode::new(*name)?.into())?;
                let here = self.terms.iter().position(|t| **t == *key);
                let found = match here {
                    Some(i) => Some(self.first + i),
                    None => texts.find(&key)?,
                };
                Ok(found.map(|id| id as i64))
            })
            .collect::<R<Vec<_>>>()?;
        let split = |rows: &[Row]| -> (Vec<Row>, Vec<Row>) {
            rows.iter().partition(|row| helping.contains(&Some(row[1])))
        };
        let (helper_added, derived_added) = split(&self.derived_added);
        let (helper_removed, derived_removed) = split(&self.derived_removed);
        Ok(Tree::record([
            ("terms", Tree::List(terms)),
            ("added", quads(&self.added)?),
            ("removed", quads(&self.removed)?),
            ("derivedAdded", quads(&derived_added)?),
            ("derivedRemoved", quads(&derived_removed)?),
            ("helperAdded", quads(&helper_added)?),
            ("helperRemoved", quads(&helper_removed)?),
        ]))
    }
}

/// Collects quads to add and remove. Terms that the store lacks are numbered
/// after its own, in the order they were first seen.
pub struct Loader {
    texts: Arc<Stores>,
    ids: HashMap<Box<str>, i64>,
    /// How many terms are new.
    new: usize,
    rows: Vec<Row>,
    gone: Vec<Row>,
    /// The last subject and predicate, which files tend to repeat.
    last: [Option<(Term, i64)>; 2],
}
impl Loader {
    pub fn new(data: &Data) -> Self {
        Self {
            texts: data.texts.clone(),
            ids: HashMap::new(),
            new: 0,
            rows: vec![],
            gone: vec![],
            last: [None, None],
        }
    }
    fn id(&mut self, term: &Term) -> R<i64> {
        if let Some(id) = data::inline(term) {
            return Ok(id);
        }
        // The parts of a triple term are terms of the store too.
        if let Term::Triple(t) = term {
            self.id(&t.subject.clone().into())?;
            self.id(&t.predicate.clone().into())?;
            self.id(&t.object)?;
        }
        let key = data::key(term)?;
        if let Some(id) = self.ids.get(key.as_str()) {
            return Ok(*id);
        }
        let id = self.texts.find(&key)?.unwrap_or_else(|| {
            self.new += 1;
            self.texts.len() + self.new - 1
        }) as i64;
        self.ids.insert(key.into(), id);
        Ok(id)
    }
    fn repeated(&mut self, slot: usize, term: Term) -> R<i64> {
        if let Some((seen, id)) = &self.last[slot]
            && *seen == term
        {
            return Ok(*id);
        }
        let id = self.id(&term)?;
        self.last[slot] = Some((term, id));
        Ok(id)
    }
    fn terms(quad: Quad) -> [Option<Term>; 4] {
        let node = |n| match n {
            NamedOrBlankNode::NamedNode(n) => Term::from(n),
            NamedOrBlankNode::BlankNode(b) => b.into(),
        };
        [
            Some(node(quad.subject)),
            Some(quad.predicate.into()),
            Some(quad.object),
            match quad.graph_name {
                GraphName::DefaultGraph => None,
                GraphName::NamedNode(n) => Some(n.into()),
                GraphName::BlankNode(b) => Some(b.into()),
            },
        ]
    }
    /// Number a term that no quad need have.
    pub fn name(&mut self, term: &Term) -> R<()> {
        self.id(term).map(drop)
    }
    pub fn insert(&mut self, quad: Quad) -> R<()> {
        let [s, p, o, g] = Self::terms(quad);
        let mut row = [NONE; 4];
        if let (Some(s), Some(p), Some(o)) = (s, p, &o) {
            row[0] = self.repeated(0, s)?;
            row[1] = self.repeated(1, p)?;
            row[2] = self.id(o)?;
        }
        if let Some(g) = &g {
            row[3] = self.id(g)?;
        }
        self.rows.push(row);
        Ok(())
    }
    /// The identifier of a term, if the store has it.
    pub fn known(&self, term: &Term) -> R<Option<i64>> {
        Ok(match data::inline(term) {
            Some(id) => Some(id),
            None => self.texts.find(&data::key(term)?)?.map(|id| id as i64),
        })
    }
    /// A quad with a term that the store lacks cannot be there.
    pub fn remove(&mut self, quad: Quad) -> R<()> {
        let mut row = [NONE; 4];
        for (slot, term) in row.iter_mut().zip(Self::terms(quad)) {
            let Some(term) = term else { continue };
            match self.known(&term)? {
                Some(id) => *slot = id,
                None => return Ok(()),
            }
        }
        self.gone.push(row);
        Ok(())
    }
    pub fn remove_row(&mut self, row: Row) {
        self.gone.push(row);
    }
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    /// Read one document. Its blank nodes are kept apart from all others.
    pub fn read(
        &mut self,
        format: RdfFormat,
        base: Option<&str>,
        graph: Option<&NamedNode>,
        input: impl Read,
    ) -> R<()> {
        let mut parser = RdfParser::from_format(format).rename_blank_nodes();
        if let Some(base) = base {
            parser = parser.with_base_iri(base)?;
        }
        if let Some(graph) = graph {
            parser = parser.with_default_graph(graph.clone());
        }
        for quad in parser.for_reader(input) {
            self.insert(quad?)?;
        }
        Ok(())
    }
    /// Read a file, going by its extension. A final .gz is unpacked.
    pub fn read_file(&mut self, path: &Path, graph: Option<&NamedNode>) -> R<()> {
        let name = path.to_string_lossy();
        let packed = name.strip_suffix(".gz");
        let extension = Path::new(packed.unwrap_or(&name))
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_owned();
        let format = match extension.as_str() {
            "owl" => Some(RdfFormat::RdfXml),
            e => RdfFormat::from_extension(e),
        }
        .ok_or_else(|| {
            format!(
                "{name}: expected .nt, .nq, .ttl, .trig, .rdf, .owl or .jsonld, optionally with .gz"
            )
        })?;
        let base = url::Url::from_file_path(fs::canonicalize(path)?)
            .map_err(|()| "expected a file path")?;
        let file = BufReader::with_capacity(1 << 20, File::open(path)?);
        let result = if packed.is_some() {
            let input = BufReader::new(flate2::bufread::MultiGzDecoder::new(file));
            self.read(format, Some(base.as_str()), graph, input)
        } else {
            self.read(format, Some(base.as_str()), graph, file)
        };
        result.map_err(|e| format!("{name}: {e}").into())
    }
    /// Number the new terms in text order. A quad that is both removed and
    /// added stays.
    pub fn finish(self) -> R<Delta> {
        let known = self.texts.len();
        let mut terms: Vec<(Box<str>, i64)> = self
            .ids
            .into_iter()
            .filter(|(_, id)| *id >= known as i64 && data::stored(*id))
            .collect();
        terms.sort_unstable();
        let mut place = vec![0; terms.len()];
        for (i, (_, id)) in terms.iter().enumerate() {
            place[*id as usize - known] = (known + i) as i64;
        }
        let mut rows = self.rows;
        for id in rows.iter_mut().flatten() {
            if data::stored(*id) && *id >= known as i64 {
                *id = place[*id as usize - known];
            }
        }
        let mut removed = self.gone;
        if !removed.is_empty() {
            let added: HashSet<&Row> = rows.iter().collect();
            removed.retain(|r| !added.contains(r));
        }
        Ok(Delta {
            first: known,
            terms: terms.into_iter().map(|t| t.0).collect(),
            added: rows,
            removed,
            ..Delta::default()
        })
    }
}

/// Number a whole store again, without the terms that no quad uses. `text`
/// reads the key of an old identifier, and `columns` hold the old quads.
fn renumbered(
    columns: &[Vec<i64>],
    text: impl Fn(i64) -> R<String>,
    find: impl Fn(&str) -> R<i64>,
) -> R<Delta> {
    let mut used: Vec<i64> = columns
        .iter()
        .flatten()
        .copied()
        .filter(|id| data::stored(*id))
        .collect();
    used.sort_unstable();
    used.dedup();
    // A triple term that is used keeps its parts.
    let mut inside: Vec<String> = used.iter().map(|id| text(*id)).collect::<R<_>>()?;
    let mut held = HashSet::new();
    while let Some(key) = inside.pop() {
        for part in data::parts(&key).into_iter().flatten() {
            if data::inline_key(part).is_none() {
                held.insert(find(part)?);
                inside.push(part.to_owned());
            }
        }
    }
    used.extend(held);
    used.sort_unstable();
    used.dedup();
    let mut ids = HashMap::with_capacity(used.len());
    let mut terms = vec![];
    for id in used {
        let key = text(id)?;
        if let Some(value) = data::inline_key(&key) {
            ids.insert(id, value);
        } else {
            terms.push((key.into_boxed_str(), id));
        }
    }
    terms.sort_unstable();
    for (i, (_, id)) in terms.iter().enumerate() {
        ids.insert(*id, i as i64);
    }
    let new = |id: i64| ids.get(&id).copied().unwrap_or(id);
    Ok(Delta {
        first: 0,
        terms: terms.into_iter().map(|t| t.0).collect(),
        added: (0..columns[0].len())
            .map(|i| [0, 1, 2, 3].map(|k| new(columns[k][i])))
            .collect(),
        ..Delta::default()
    })
}
/// Everything in a store that has one layer.
pub fn compacted(data: &Data) -> R<Delta> {
    let columns = match data.layers.as_slice() {
        [] => return Ok(Delta::default()),
        [layer] => layer.added()?,
        _ => return Err("the layers have to be joined first".into()),
    };
    renumbered(
        &columns,
        |id| Ok(data.texts.get(id)?.ok_or("a term is missing")?.into_owned()),
        |key| Ok(data.texts.find(key)?.ok_or("a term is missing")? as i64),
    )
}

/// The one file of a database written before there were layers.
pub const OLD_FILE: &str = "data.safetensors";
pub fn converted(dir: &Path) -> R<Delta> {
    /// The centre of the whole numbers in that format.
    const WHOLE: i64 = 1 << 61;
    let archive = Archive::decode(Bytes::snapshot(&dir.join(OLD_FILE))?)?;
    if archive.metadata().get("format").map(String::as_str) != Some("ebo.database.2") {
        return Err("only an ebo.database.2 file can be converted; import the data again".into());
    }
    let tensors = archive.tensors();
    let column = |name: &str| tensors.get(name).ok_or("the old file is damaged");
    // Its last text stands for terms outside the dictionary.
    let texts = Stores::new(vec![ebo_runtime::program::Store::read(|name| {
        let wanted = ["heap", "starts", "prefixes"].contains(&name);
        tensors.get(name).filter(|_| wanted).cloned()
    })?]);
    let mut columns = vec![];
    for k in 0..4 {
        let t: &Tensor = column(&format!("spo{k}"))?;
        columns.push(
            data::cells(t)
                .into_iter()
                .map(|id| {
                    if id > WHOLE / 2 {
                        data::whole(id - WHOLE)
                    } else {
                        id
                    }
                })
                .collect(),
        );
    }
    renumbered(
        &columns,
        |id| Ok(texts.get(id)?.ok_or("a term is missing")?.into_owned()),
        |key| Ok(texts.find(key)?.ok_or("a term is missing")? as i64),
    )
}
