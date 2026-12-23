//! Writes what the proof kernel was asked, and what it answered, as plain
//! words. The Lean model in `lean/` reads them and has to give the same answer.
//! Every list starts with its length.
use ebo_kernel::{Atom, Error, Rule, Step, Term};
use std::fmt::Write;

/// Whether the premises are ground facts or the body of a proposed rule.
#[derive(Clone, Copy)]
pub enum Kind {
    Check,
    Rule,
}

/// One call of `Theory::new` with `Theory::check` or `Theory::check_rule`.
pub struct Case<'a> {
    pub kind: Kind,
    pub name: &'a str,
    pub rules: &'a [Rule],
    pub facts: &'a [Atom],
    pub goal: &'a Atom,
    pub steps: &'a [Step],
}

impl Case<'_> {
    pub fn write(&self, out: &mut String, answer: &Result<Vec<Atom>, Error>) {
        let kind = match self.kind {
            Kind::Check => "check",
            Kind::Rule => "rule",
        };
        // Case names are ours and contain no spaces.
        let _ = write!(out, "{kind} {}\n{}", self.name, self.rules.len());
        for rule in self.rules {
            out.push('\n');
            atoms(out, &rule.body);
            atom(out, &rule.head);
        }
        out.push('\n');
        atoms(out, self.facts);
        atom(out, self.goal);
        let _ = write!(out, "\n{}", self.steps.len());
        for step in self.steps {
            match step {
                Step::Assume(n) => {
                    let _ = write!(out, " assume {n}");
                }
                Step::Apply { rule, inputs } => {
                    let _ = write!(out, " apply {rule} {}", inputs.len());
                    for i in inputs {
                        let _ = write!(out, " {i}");
                    }
                }
            }
        }
        out.push('\n');
        match answer {
            Ok(trace) => {
                out.push_str("accepted ");
                atoms(out, trace);
            }
            Err(error) => {
                let (name, step) = match error {
                    Error::Limit => ("Limit", None),
                    Error::Empty => ("Empty", None),
                    Error::FreeVariable => ("FreeVariable", None),
                    Error::NonGround => ("NonGround", None),
                    Error::WrongGoal => ("WrongGoal", None),
                    Error::Assumption(i) => ("Assumption", Some(i)),
                    Error::Reference(i) => ("Reference", Some(i)),
                    Error::UnknownRule(i) => ("UnknownRule", Some(i)),
                    Error::Mismatch(i) => ("Mismatch", Some(i)),
                    Error::Unused(i) => ("Unused", Some(i)),
                };
                out.push_str(name);
                if let Some(i) = step {
                    let _ = write!(out, " {i}");
                }
            }
        }
        out.push('\n');
    }
}

fn atoms(out: &mut String, atoms: &[Atom]) {
    let _ = write!(out, "{}", atoms.len());
    for a in atoms {
        atom(out, a);
    }
}

fn atom(out: &mut String, atom: &Atom) {
    let _ = write!(out, " {} {}", atom.relation, atom.terms.len());
    for term in &atom.terms {
        let _ = match term {
            Term::Constant(n) => write!(out, " c{n}"),
            Term::Slot(n) => write!(out, " s{n}"),
        };
    }
}
