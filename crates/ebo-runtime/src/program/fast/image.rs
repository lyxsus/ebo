//! The code of a program that ships with Ebo, lowered beforehand and saved as
//! bytes. Loading it costs far less than linking and lowering the program, and
//! a function is read only when it first runs.
//!
//! Saved code has no places in the source. Only the report of a problem needs
//! them, and then an evaluator runs the call again.
use super::*;
use ebo_syntax::image::{put, take};

/// Changes with the form of the code. Other forms are not read.
const FORM: u8 = 3;

/// The bytes of one function or definition: where they start and end.
#[derive(Clone, Copy)]
pub(super) struct Part(usize, usize);

/// A definition of a block, read when code first refers to it.
struct Known {
    id: BindingId,
    height: usize,
    part: Part,
    read: OnceCell<Rc<Definition>>,
}

pub(super) struct Saved {
    codes: &'static [u8],
    texts: Vec<(&'static str, OnceCell<Text>)>,
    entries: Vec<(usize, usize)>,
    definitions: Vec<Known>,
    /// Functions by their numbers, for those that code uses as values.
    routines: OnceCell<FxHashMap<BindingId, usize>>,
    /// Stands for every place in the source.
    nowhere: At,
}

#[derive(Clone, Copy)]
enum Tag {
    Integer,
    Bool,
    Text,
    Items,
    Function,
    Read,
    Demand,
    Global,
    Closure,
    Call,
    Inline,
    Iterate,
    Native,
    Append,
    Map,
    Combine,
    If,
    Fresh,
    List,
    Tuple,
    Record,
    Extend,
    Member,
    Index,
    Keys,
    Not,
    Negative,
    Gate,
    Equal,
    Order,
    Arithmetic,
    Floor,
    Within,
    Collect,
    Steps,
}

impl Tag {
    const ALL: [Self; 35] = [
        Self::Integer,
        Self::Bool,
        Self::Text,
        Self::Items,
        Self::Function,
        Self::Read,
        Self::Demand,
        Self::Global,
        Self::Closure,
        Self::Call,
        Self::Inline,
        Self::Iterate,
        Self::Native,
        Self::Append,
        Self::Map,
        Self::Combine,
        Self::If,
        Self::Fresh,
        Self::List,
        Self::Tuple,
        Self::Record,
        Self::Extend,
        Self::Member,
        Self::Index,
        Self::Keys,
        Self::Not,
        Self::Negative,
        Self::Gate,
        Self::Equal,
        Self::Order,
        Self::Arithmetic,
        Self::Floor,
        Self::Within,
        Self::Collect,
        Self::Steps,
    ];
}

const MATH: [Math; 4] = [Math::Add, Math::Subtract, Math::Multiply, Math::Divide];
const THAN: [Than; 4] = [Than::Less, Than::AtMost, Than::More, Than::AtLeast];

// ---- Writing ----

#[derive(Default)]
struct Writer {
    codes: Vec<u8>,
    texts: Vec<String>,
    known: HashMap<String, usize>,
    /// Number, height and bytes of each definition that some code reads.
    definitions: Vec<(BindingId, usize, Part)>,
    seen: HashMap<*const Definition, usize>,
    /// Functions that code uses as values.
    values: Vec<BindingId>,
}

/// The code of all functions of a program and of its root module's by name.
/// Nothing if some code has no saved form.
pub(super) fn save(program: &Program) -> Option<Vec<u8>> {
    let pool = Pool {
        whole: true,
        ..Pool::default()
    };
    let mut writer = Writer::default();
    let mut entries = vec![];
    for (name, &id) in &program.module(0).locals {
        if let Some(at) = pool.routine(program, id) {
            entries.extend([writer.text(name), at]);
        }
    }
    let (mut bodies, mut globals) = (vec![], vec![]);
    // Lowering one function finds others.
    loop {
        for id in std::mem::take(&mut writer.values) {
            pool.routine(program, id);
        }
        let next = pool.bodies.borrow().get(bodies.len()).cloned();
        if let Some(body) = next {
            bodies.push(writer.body(program, &pool, &body)?);
            continue;
        }
        let next = pool.globals.borrow().get(globals.len()).cloned();
        let Some(global) = next else { break };
        globals.push(writer.body(program, &pool, &global.body)?);
    }
    let mut out = vec![FORM];
    put(&mut out, writer.texts.len());
    for text in &writer.texts {
        put(&mut out, text.len());
        out.extend(text.as_bytes());
    }
    put(&mut out, entries.len() / 2);
    entries.iter().for_each(|n| put(&mut out, *n));
    for list in [&bodies, &globals] {
        put(&mut out, list.len());
        list.iter().flatten().for_each(|n| put(&mut out, *n));
    }
    put(&mut out, writer.definitions.len());
    for (id, height, Part(start, end)) in &writer.definitions {
        [*id, *height, *start, *end]
            .iter()
            .for_each(|n| put(&mut out, *n));
    }
    out.extend(&writer.codes);
    Some(out)
}

impl Writer {
    fn text(&mut self, text: &str) -> usize {
        if let Some(&at) = self.known.get(text) {
            return at;
        }
        self.texts.push(text.to_owned());
        self.known.insert(text.to_owned(), self.texts.len() - 1);
        self.texts.len() - 1
    }

    fn part(&mut self, code: &[u8]) -> Part {
        let start = self.codes.len();
        self.codes.extend(code);
        Part(start, self.codes.len())
    }

    /// The module function that a body comes from, its parameters, its places
    /// and its bytes, which are none if lowering refused it.
    fn body(&mut self, program: &Program, pool: &Pool, body: &Body) -> Option<[usize; 5]> {
        let mut out = vec![];
        if let Some(code) = body.code(Linked::Now(program), pool) {
            self.code(&mut out, code)?;
        }
        let Part(start, end) = self.part(&out);
        let id = body.id.map_or(0, |id| id + 1);
        Some([id, body.parameters, body.places.get(), start, end])
    }

    fn all<'c>(
        &mut self,
        out: &mut Vec<u8>,
        codes: impl ExactSizeIterator<Item = &'c Code>,
    ) -> Option<()> {
        put(out, codes.len());
        for code in codes {
            self.code(out, code)?;
        }
        Some(())
    }

    fn some(&mut self, out: &mut Vec<u8>, codes: &[Code]) -> Option<()> {
        codes.iter().try_for_each(|code| self.code(out, code))
    }

    fn callee(&mut self, out: &mut Vec<u8>, callee: &Callee) -> Option<()> {
        match callee {
            Callee::Routine(i) => {
                out.push(0);
                put(out, *i);
            }
            Callee::Local(up, i) => {
                out.push(1);
                put(out, *up);
                put(out, *i);
            }
            Callee::Value(code) => {
                out.push(2);
                self.code(out, code)?;
            }
            Callee::Foreign(_) => return None,
        }
        Some(())
    }

    fn native(&mut self, out: &mut Vec<u8>, native: &Native) -> Option<()> {
        out.push(match native {
            Native::Count => 0,
            Native::Concat => 1,
            Native::Take => 2,
            Native::Sum => 3,
            Native::Most(Ordering::Greater) => 4,
            Native::Most(_) => 5,
            Native::Best(Ordering::Greater) => 6,
            Native::Best(_) => 7,
            Native::Arange => 8,
            Native::Format => 9,
            Native::Portable(_) => 10,
            Native::Float(Precision::Float32) => 11,
            Native::Float(Precision::Float64) => 12,
            Native::Floor | Native::Other => return None,
        });
        if let Native::Portable(name) = native {
            let at = self.text(name);
            put(out, at);
        }
        Some(())
    }

    fn definition(&mut self, definition: &Rc<Definition>) -> Option<usize> {
        if let Some(&known) = self.seen.get(&Rc::as_ptr(definition)) {
            return Some(known);
        }
        let mut code = vec![];
        self.code(&mut code, &definition.code.code)?;
        let part = self.part(&code);
        self.definitions
            .push((definition.id, definition.height, part));
        let at = self.definitions.len() - 1;
        self.seen.insert(Rc::as_ptr(definition), at);
        Some(at)
    }

    fn constant(&mut self, out: &mut Vec<u8>, v: &Value) -> Option<()> {
        match v {
            Value::Integer(n) => {
                out.push(Tag::Integer as u8);
                out.extend(n.to_le_bytes());
            }
            Value::Bool(yes) => out.extend([Tag::Bool as u8, (*yes).into()]),
            Value::String(text) => {
                out.push(Tag::Text as u8);
                let at = self.text(text);
                put(out, at);
            }
            Value::List(items) => {
                out.push(Tag::Items as u8);
                put(out, items.len());
                for item in items {
                    self.constant(out, item)?;
                }
            }
            Value::Function(instance, id) => {
                out.push(Tag::Function as u8);
                put(out, *instance);
                put(out, *id);
                self.values.push(*id);
            }
            _ => return None,
        }
        Some(())
    }

    fn code(&mut self, out: &mut Vec<u8>, code: &Code) -> Option<()> {
        stack::roomy(|| self.write(out, code))
    }

    fn write(&mut self, out: &mut Vec<u8>, code: &Code) -> Option<()> {
        let mut tag = |tag: Tag| out.push(tag as u8);
        match code {
            Code::Constant(v) => self.constant(out, v)?,
            Code::Read(up, at) => {
                tag(Tag::Read);
                put(out, *up);
                put(out, *at);
            }
            Code::Demand(up, at, definition) => {
                tag(Tag::Demand);
                put(out, *up);
                put(out, *at);
                let known = self.definition(definition)?;
                put(out, known);
            }
            Code::Global(i) => {
                tag(Tag::Global);
                put(out, *i);
            }
            Code::Closure(up, body) => {
                tag(Tag::Closure);
                put(out, *up);
                put(out, *body);
            }
            Code::Call(callee, args, _) => {
                tag(Tag::Call);
                self.callee(out, callee)?;
                self.all(out, args.iter())?;
            }
            // Only an evaluator asks which function such code comes from.
            Code::Inline(call) if call.places.iter().all(Option::is_none) => {
                self.code(out, &call.code)?;
            }
            Code::Inline(call) => {
                tag(Tag::Inline);
                self.callee(out, &call.callee)?;
                self.all(out, call.args.iter())?;
                for place in &call.places {
                    put(out, place.map_or(0, |at| at + 1));
                }
                self.code(out, &call.code)?;
            }
            Code::Iterate(callee, parts, _) => {
                tag(Tag::Iterate);
                self.callee(out, callee)?;
                self.some(out, &parts[..])?;
            }
            Code::Native(native, args, _) => {
                tag(Tag::Native);
                self.native(out, native)?;
                self.all(out, args.iter())?;
            }
            Code::Append(list, items, _) => {
                tag(Tag::Append);
                self.code(out, list)?;
                self.all(out, items.iter())?;
            }
            Code::Map(parts, ..) => {
                tag(Tag::Map);
                self.some(out, &parts[..])?;
            }
            Code::Combine(parts, _) => {
                tag(Tag::Combine);
                self.some(out, &parts[..])?;
            }
            Code::If(parts, _) => {
                tag(Tag::If);
                self.some(out, &parts[..])?;
            }
            Code::Fresh(places, inner) => {
                tag(Tag::Fresh);
                put(out, places.len());
                places.iter().for_each(|at| put(out, *at));
                self.code(out, inner)?;
            }
            Code::List(items) => {
                tag(Tag::List);
                self.all(out, items.iter())?;
            }
            Code::Tuple(items) => {
                tag(Tag::Tuple);
                self.all(out, items.iter())?;
            }
            Code::Record(names, values) => {
                tag(Tag::Record);
                self.all(out, values.iter())?;
                for name in names.iter() {
                    let at = self.text(name);
                    put(out, at);
                }
            }
            Code::Extend(spreads, names, values) => {
                tag(Tag::Extend);
                self.all(out, spreads.iter())?;
                self.all(out, values.iter())?;
                for name in names.iter() {
                    let at = self.text(name);
                    put(out, at);
                }
            }
            Code::Member(base, name, ..) => {
                tag(Tag::Member);
                self.code(out, base)?;
                let at = self.text(name);
                put(out, at);
            }
            Code::Index(parts, _) => {
                tag(Tag::Index);
                self.some(out, &parts[..])?;
            }
            Code::Keys(base, keys, _) => {
                tag(Tag::Keys);
                self.code(out, base)?;
                self.all(out, keys.iter().map(|(key, _)| key))?;
            }
            Code::Not(inner, _) => {
                tag(Tag::Not);
                self.code(out, inner)?;
            }
            Code::Negative(inner, _) => {
                tag(Tag::Negative);
                self.code(out, inner)?;
            }
            Code::Gate(decided, parts, _) => {
                tag(Tag::Gate);
                out.push((*decided).into());
                self.some(out, &parts[..])?;
            }
            Code::Equal(wanted, parts, _) => {
                tag(Tag::Equal);
                out.push((*wanted).into());
                self.some(out, &parts[..])?;
            }
            Code::Order(than, parts, _) => {
                tag(Tag::Order);
                out.push(*than as u8);
                self.some(out, &parts[..])?;
            }
            Code::Arithmetic(math, parts, _) => {
                tag(Tag::Arithmetic);
                out.push(*math as u8);
                self.some(out, &parts[..])?;
            }
            Code::Floor(parts, ..) => {
                tag(Tag::Floor);
                self.some(out, &parts[..])?;
            }
            Code::Within(parts, _) => {
                tag(Tag::Within);
                self.some(out, &parts[..])?;
            }
            Code::Collect(clauses, element) => {
                tag(Tag::Collect);
                put(out, clauses.len());
                for clause in clauses {
                    match clause {
                        Clause::Each(at, code, _) => {
                            put(out, at + 1);
                            self.code(out, code)?;
                        }
                        Clause::Guard(hot, _) => {
                            put(out, 0);
                            self.code(out, &hot.code)?;
                        }
                    }
                }
                self.code(out, &element.code)?;
            }
            Code::Steps(items, body, _) => {
                tag(Tag::Steps);
                self.code(out, items)?;
                put(out, *body);
            }
            // Only code that has an evaluator holds these.
            Code::Typed(..)
            | Code::Outside(..)
            | Code::Name(..)
            | Code::Positive(..)
            | Code::Implies(..)
            | Code::Product(..)
            | Code::Nested(..) => return None,
        }
        Some(())
    }
}

// ---- Reading ----

/// The functions of a saved program, with none of their code read yet.
pub(super) fn load(bytes: &'static [u8]) -> Option<Pool> {
    let (&form, mut rest) = bytes.split_first()?;
    if form != FORM {
        return None;
    }
    let from = &mut rest;
    let mut texts = vec![];
    for _ in 0..take(from)? {
        let length = take(from)?;
        let (text, more) = from.split_at_checked(length)?;
        *from = more;
        texts.push((std::str::from_utf8(text).ok()?, OnceCell::new()));
    }
    let entries = (0..take(from)?)
        .map(|_| Some((take(from)?, take(from)?)))
        .collect::<Option<_>>()?;
    let mut lists = [vec![], vec![]];
    for list in &mut lists {
        for _ in 0..take(from)? {
            list.push(Rc::new(Body {
                id: take(from)?.checked_sub(1),
                parameters: take(from)?,
                places: Cell::new(take(from)?),
                saved: Some(Part(take(from)?, take(from)?)),
                ..Body::default()
            }));
        }
    }
    let definitions = (0..take(from)?)
        .map(|_| {
            Some(Known {
                id: take(from)?,
                height: take(from)?,
                part: Part(take(from)?, take(from)?),
                read: OnceCell::new(),
            })
        })
        .collect::<Option<_>>()?;
    let [bodies, globals] = lists;
    let globals = globals.into_iter().map(|body| {
        Some(Rc::new(Global {
            id: body.id?,
            body,
            place: RefCell::new(Place::Empty),
        }))
    });
    Some(Pool {
        bodies: RefCell::new(bodies),
        globals: RefCell::new(globals.collect::<Option<_>>()?),
        saved: Some(Saved {
            codes: rest,
            texts,
            entries,
            definitions,
            routines: OnceCell::new(),
            nowhere: nowhere()?,
        }),
        ..Pool::default()
    })
}

fn nowhere() -> Option<At> {
    use ebo_syntax::image::{Piece, build};
    let pieces = [Piece::Open(Kind::Root), Piece::Close];
    let tree = build(ebo_syntax::Entry::Program, pieces, vec![]).ok()?;
    Some(Rc::new((0, tree.root())))
}

impl Saved {
    /// The place of a function of the root module.
    pub fn entry(&self, name: &str) -> Option<usize> {
        let named =
            |(text, _): &&(usize, usize)| self.texts.get(*text).is_some_and(|t| t.0 == name);
        self.entries.iter().find(named).map(|(_, at)| *at)
    }

    /// The place of a function in the pool that this code belongs to.
    pub fn routine(&self, pool: &Pool, id: BindingId) -> Option<usize> {
        let routines = self.routines.get_or_init(|| {
            let bodies = pool.bodies.borrow();
            let known = bodies.iter().enumerate();
            known.filter_map(|(at, b)| Some((b.id?, at))).collect()
        });
        routines.get(&id).copied()
    }

    /// The code of a function, or nothing if lowering refused it.
    pub fn code(&self, part: &Part) -> Option<Code> {
        let mut reader = Reader {
            saved: self,
            rest: self.codes.get(part.0..part.1)?,
        };
        reader.code()
    }
}

struct Reader<'s> {
    saved: &'s Saved,
    rest: &'static [u8],
}

impl Reader<'_> {
    fn byte(&mut self) -> Option<u8> {
        let (&byte, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(byte)
    }

    fn number(&mut self) -> Option<usize> {
        take(&mut self.rest)
    }

    fn at(&self) -> At {
        self.saved.nowhere.clone()
    }

    fn text(&mut self) -> Option<&'static str> {
        let at = self.number()?;
        Some(self.saved.texts.get(at)?.0)
    }

    fn all(&mut self) -> Option<Vec<Code>> {
        let count = self.number()?;
        let mut codes = Vec::with_capacity(count);
        for _ in 0..count {
            codes.push(self.code()?);
        }
        Some(codes)
    }

    fn boxed(&mut self) -> Option<Box<Code>> {
        self.code().map(Box::new)
    }

    fn pair(&mut self) -> Option<Box<[Code; 2]>> {
        Some(Box::new([self.code()?, self.code()?]))
    }

    fn callee(&mut self) -> Option<Callee> {
        Some(match self.byte()? {
            0 => Callee::Routine(self.number()?),
            1 => Callee::Local(self.number()?, self.number()?),
            2 => Callee::Value(self.boxed()?),
            _ => return None,
        })
    }

    fn native(&mut self) -> Option<Native> {
        Some(match self.byte()? {
            0 => Native::Count,
            1 => Native::Concat,
            2 => Native::Take,
            3 => Native::Sum,
            4 => Native::Most(Ordering::Greater),
            5 => Native::Most(Ordering::Less),
            6 => Native::Best(Ordering::Greater),
            7 => Native::Best(Ordering::Less),
            8 => Native::Arange,
            9 => Native::Format,
            10 => Native::Portable(self.text()?),
            11 => Native::Float(Precision::Float32),
            12 => Native::Float(Precision::Float64),
            _ => return None,
        })
    }

    fn definition(&mut self) -> Option<Rc<Definition>> {
        let at = self.number()?;
        let known = self.saved.definitions.get(at)?;
        if let Some(read) = known.read.get() {
            return Some(read.clone());
        }
        let read = Rc::new(Definition {
            id: known.id,
            height: known.height,
            code: self.saved.code(&known.part)?.into(),
            at: self.at(),
        });
        Some(known.read.get_or_init(|| read).clone())
    }

    fn code(&mut self) -> Option<Code> {
        stack::roomy(|| self.read())
    }

    fn read(&mut self) -> Option<Code> {
        let tag = *Tag::ALL.get(usize::from(self.byte()?))?;
        Some(match tag {
            Tag::Integer => {
                let (bytes, rest) = self.rest.split_first_chunk()?;
                self.rest = rest;
                Code::Constant(Value::Integer(i64::from_le_bytes(*bytes)))
            }
            Tag::Bool => Code::Constant(Value::Bool(self.byte()? != 0)),
            Tag::Text => {
                let at = self.number()?;
                let (text, shared) = self.saved.texts.get(at)?;
                let shared = shared.get_or_init(|| (*text).into());
                Code::Constant(Value::String(shared.clone()))
            }
            Tag::Items => {
                let items = constants(&self.all()?)?;
                Code::Constant(Value::List(items.into()))
            }
            Tag::Function => Code::Constant(Value::Function(self.number()?, self.number()?)),
            Tag::Read => Code::Read(self.number()?, self.number()?),
            Tag::Demand => Code::Demand(self.number()?, self.number()?, self.definition()?),
            Tag::Global => Code::Global(self.number()?),
            Tag::Closure => Code::Closure(self.number()?, self.number()?),
            Tag::Call => Code::Call(self.callee()?, self.all()?, self.at()),
            Tag::Inline => {
                let callee = self.callee()?;
                let args = self.all()?;
                let mut places = Vec::with_capacity(args.len());
                for _ in &args {
                    places.push(self.number()?.checked_sub(1));
                }
                Code::Inline(Box::new(Inline {
                    callee,
                    args,
                    at: self.at(),
                    places,
                    code: self.code()?,
                }))
            }
            Tag::Iterate => Code::Iterate(self.callee()?, self.pair()?, self.at()),
            Tag::Native => Code::Native(self.native()?, self.all()?, self.at()),
            Tag::Append => Code::Append(self.boxed()?, self.all()?, self.at()),
            Tag::Map => Code::map(self.pair()?, self.at()),
            Tag::Combine => Code::Combine(self.pair()?, self.at()),
            Tag::If => Code::If(
                Box::new([self.code()?, self.code()?, self.code()?]),
                self.at(),
            ),
            Tag::Fresh => {
                let count = self.number()?;
                let places = (0..count).map(|_| self.number()).collect::<Option<_>>()?;
                Code::Fresh(places, self.boxed()?)
            }
            Tag::List => Code::List(self.all()?),
            Tag::Tuple => Code::Tuple(self.all()?),
            Tag::Record => {
                let values = self.all()?;
                let names = values.iter().map(|_| self.text());
                let names = names.collect::<Option<Vec<_>>>()?;
                Code::Record(super::super::values::shared(&names), values)
            }
            Tag::Extend => {
                let (spreads, values) = (self.all()?, self.all()?);
                let names = values.iter().map(|_| self.text());
                let names = names.collect::<Option<Vec<_>>>()?;
                Code::Extend(spreads, super::super::values::shared(&names), values)
            }
            Tag::Member => {
                let base = self.boxed()?;
                Code::Member(base, self.text()?.into(), Rc::default(), self.at())
            }
            Tag::Index => Code::Index(self.pair()?, self.at()),
            Tag::Keys => {
                let base = self.boxed()?;
                let keys = self.all()?;
                let keys = keys.into_iter().map(|key| (key, self.at())).collect();
                Code::Keys(base, keys, self.at())
            }
            Tag::Not => Code::Not(self.boxed()?, self.at()),
            Tag::Negative => Code::Negative(self.boxed()?, self.at()),
            Tag::Gate => Code::Gate(self.byte()? != 0, self.pair()?, self.at()),
            Tag::Equal => Code::Equal(self.byte()? != 0, self.pair()?, self.at()),
            Tag::Order => {
                let than = *THAN.get(usize::from(self.byte()?))?;
                Code::Order(than, self.pair()?, self.at())
            }
            Tag::Arithmetic => {
                let math = *MATH.get(usize::from(self.byte()?))?;
                Code::Arithmetic(math, self.pair()?, self.at())
            }
            Tag::Floor => Code::Floor(self.pair()?, self.at(), self.at()),
            Tag::Within => Code::Within(self.pair()?, self.at()),
            Tag::Collect => {
                let mut clauses = vec![];
                for _ in 0..self.number()? {
                    clauses.push(match self.number()?.checked_sub(1) {
                        Some(at) => Clause::Each(at, self.code()?, self.at()),
                        None => Clause::Guard(self.code()?.into(), self.at()),
                    });
                }
                Code::Collect(clauses, Box::new(self.code()?.into()))
            }
            Tag::Steps => {
                let items = self.boxed()?;
                Code::Steps(items, self.number()?, self.at())
            }
        })
    }
}
