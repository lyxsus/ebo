//! The names around a function of a block that its code reads.
use super::super::super::Definition;
use super::*;

/// A name of a frame around a function.
pub(super) struct Capture {
    /// How far out the frame is from the function's own.
    pub up: usize,
    pub at: usize,
    /// The code of a block definition.
    definition: Option<Rc<Definition>>,
}

impl Capture {
    /// Code that reads the name where the function is made. The frame around
    /// the function is `up` frames out from there.
    pub fn code(&self, up: usize) -> Code {
        let up = up + self.up - 1;
        match &self.definition {
            Some(definition) => Code::Demand(up, self.at, definition.clone()),
            None => Code::Read(up, self.at),
        }
    }
}

/// What a function needs from around it.
#[derive(Clone)]
pub(super) struct Around {
    pub names: Rc<[Capture]>,
    /// How many frames there have to be.
    pub depth: usize,
}

/// All names that a function needs, with those that the functions which it
/// makes or calls need. `None` if some code is not for here.
pub(super) fn captures(run: &Run<'_, '_>, routine: usize) -> Option<Around> {
    let mut search = Search {
        run,
        routines: vec![],
        definitions: vec![],
        found: vec![],
        depth: 0,
    };
    search.routine(routine, 0)?;
    Some(Around {
        names: search.found.into(),
        depth: search.depth,
    })
}

/// Frames have numbers here: 0 for the function's own, one more for each frame
/// further out, and less for the functions inside of it.
struct Search<'r, 'a, 'p> {
    run: &'r Run<'a, 'p>,
    routines: Vec<usize>,
    definitions: Vec<Rc<Definition>>,
    found: Vec<Capture>,
    depth: usize,
}

impl Search<'_, '_, '_> {
    fn routine(&mut self, routine: usize, frame: isize) -> Option<()> {
        if self.routines.contains(&routine) {
            return Some(());
        }
        self.routines.push(routine);
        let body = self.run.pool.body(routine);
        self.code(body.code(self.run.program, self.run.pool)?, frame)
    }

    /// A function in the frame with this number.
    fn inside(&mut self, routine: usize, frame: isize) -> Option<()> {
        self.depth = self.depth.max(usize::try_from(frame).unwrap_or(0));
        self.routine(routine, frame - 1)
    }

    fn name(&mut self, frame: isize, at: usize, definition: Option<&Rc<Definition>>) -> Option<()> {
        if let Ok(up) = usize::try_from(frame)
            && up > 0
        {
            self.depth = self.depth.max(up);
            if !self.found.iter().any(|c| c.up == up && c.at == at) {
                let definition = definition.cloned();
                self.found.push(Capture { up, at, definition });
            }
            return Some(());
        }
        let Some(definition) = definition else {
            return Some(());
        };
        if self.definitions.iter().any(|d| Rc::ptr_eq(d, definition)) {
            return Some(());
        }
        self.definitions.push(definition.clone());
        self.code(&definition.code.code, frame)
    }

    fn all(&mut self, codes: &[Code], frame: isize) -> Option<()> {
        codes.iter().try_for_each(|code| self.code(code, frame))
    }

    fn callee(&mut self, callee: &Callee, frame: isize) -> Option<()> {
        match callee {
            Callee::Routine(_) => Some(()),
            Callee::Local(up, i) => self.inside(*i, frame + *up as isize),
            Callee::Value(code) => self.code(code, frame),
            Callee::Foreign(_) => None,
        }
    }

    fn code(&mut self, code: &Code, frame: isize) -> Option<()> {
        match code {
            Code::Constant(_) | Code::Global(_) => Some(()),
            Code::Read(up, at) => self.name(frame + *up as isize, *at, None),
            Code::Demand(up, at, definition) => {
                self.name(frame + *up as isize, *at, Some(definition))
            }
            Code::Closure(up, i) => self.inside(*i, frame + *up as isize),
            Code::Call(callee, args, _) => {
                self.callee(callee, frame)?;
                self.all(args, frame)
            }
            Code::Iterate(callee, parts, _) => {
                self.callee(callee, frame)?;
                self.all(&parts[..], frame)
            }
            Code::Inline(call) => {
                self.all(&call.args, frame)?;
                self.code(&call.code, frame)
            }
            Code::If(parts, _) => self.all(&parts[..], frame),
            Code::Map(parts, ..) => self.all(&parts[..], frame),
            Code::Fresh(_, inner)
            | Code::Member(inner, ..)
            | Code::Not(inner, _)
            | Code::Negative(inner, _)
            | Code::Positive(inner, _)
            | Code::Nested(inner, ..) => self.code(inner, frame),
            Code::Record(_, items)
            | Code::List(items)
            | Code::Tuple(items)
            | Code::Native(_, items, _) => self.all(items, frame),
            Code::Append(list, items, _) => {
                self.code(list, frame)?;
                self.all(items, frame)
            }
            Code::Index(parts, _)
            | Code::Gate(_, parts, _)
            | Code::Equal(_, parts, _)
            | Code::Order(_, parts, _)
            | Code::Arithmetic(_, parts, _)
            | Code::Floor(parts, ..)
            | Code::Within(parts, _) => self.all(&parts[..], frame),
            Code::Collect(clauses, element) => {
                for clause in clauses {
                    match clause {
                        Clause::Each(_, source, _) => self.code(source, frame)?,
                        Clause::Guard(test, _) => self.code(&test.code, frame)?,
                    }
                }
                self.code(&element.code, frame)
            }
            _ => None,
        }
    }
}
