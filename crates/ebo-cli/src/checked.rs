//! What `ebo check` said about a program, for when nothing in it changed.
//!
//! The linker is a function of the entry and of the answer to each import. A
//! repeated check asks the host for the same imports again, in the same
//! order, and compares the answers in full. So projects, moved files and
//! changed settings need no rules of their own here.
use crate::{host::Host, modules::Execution, write_stdout};
use ebo_modules::Source;
use ebo_runtime::lang::trees;

/// Everything that decided a check.
pub struct Trail {
    /// How the check was called, then each import and its answer.
    seen: Vec<String>,
    /// Models and other data that this doesn't compare.
    other: bool,
}

/// What a check printed.
pub struct Report {
    pub errors: String,
    pub text: String,
    pub ok: bool,
}

/// The parts of a source that the linker sees, unless it is more than text.
fn parts(source: &Source) -> Option<[String; 3]> {
    if source.archive().is_some() || source.rdf_content().is_some() {
        return None;
    }
    let about = format!(
        "{:?} {:?} {}",
        source.profile, source.components, source.location
    );
    Some([about, source.resource_iri.clone(), source.text().into()])
}

/// This build of Ebo, since another one can check differently.
fn build() -> Option<String> {
    let path = std::env::current_exe().ok()?;
    let about = path.metadata().ok()?;
    let changed = about.modified().ok()?;
    let since = changed.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(format!("{} {} {since:?}", path.display(), about.len()))
}

impl Trail {
    pub fn new(path: &str, entry: &Source) -> Self {
        let mut trail = Self {
            seen: vec![path.into()],
            other: false,
        };
        match build() {
            Some(build) => trail.seen.push(build),
            None => trail.other = true,
        }
        trail.add(entry);
        trail
    }

    fn add(&mut self, source: &Source) {
        match parts(source) {
            Some(parts) => self.seen.extend(parts),
            None => self.other = true,
        }
    }

    pub fn import(&mut self, from: &str, request: &str, answer: &Result<Source, String>) {
        self.seen.extend([from.into(), request.into()]);
        match answer {
            Ok(source) => self.add(source),
            // The linker ends here, and there is nothing to keep.
            Err(_) => self.other = true,
        }
    }

    pub fn keep(self, report: &Report) {
        if self.other {
            return;
        }
        let ok = if report.ok { "ok" } else { "" };
        let said = [&report.errors, &report.text, ok];
        let mut bytes = vec![];
        for part in said.into_iter().chain(self.seen.iter().map(|s| s.as_str())) {
            bytes.extend((part.len() as u64).to_le_bytes());
            bytes.extend(part.as_bytes());
        }
        trees::remember(&self.seen[2], bytes);
    }
}

/// The parts of a kept check, in order.
struct Parts<'b>(&'b [u8]);

impl<'b> Iterator for Parts<'b> {
    type Item = &'b str;
    fn next(&mut self) -> Option<&'b str> {
        let (size, rest) = self.0.split_first_chunk()?;
        let size = usize::try_from(u64::from_le_bytes(*size)).ok()?;
        let (part, rest) = rest.split_at_checked(size)?;
        self.0 = rest;
        std::str::from_utf8(part).ok()
    }
}

/// Repeat what the last check said, if it saw the same.
pub fn again(path: &str, source: &str, execution: &Execution) -> Option<bool> {
    let (mut host, mut entry) = Host::open(path, source, false).ok()?;
    host.configure(&mut entry, execution.profile, execution.locked)
        .ok()?;
    let now = Trail::new(path, &entry);
    let bytes = trees::remembered(now.seen.get(2)?)?;
    let mut kept = Parts(&bytes);
    let report = Report {
        errors: kept.next()?.into(),
        text: kept.next()?.into(),
        ok: !kept.next()?.is_empty(),
    };
    if now.other || !now.seen.iter().all(|part| kept.next() == Some(part)) {
        return None;
    }
    while !kept.0.is_empty() {
        let source = host.import(kept.next()?, kept.next()?).ok()?;
        if !parts(&source)?.iter().all(|part| kept.next() == Some(part)) {
            return None;
        }
    }
    eprint!("{}", report.errors);
    write_stdout(&report.text).ok()?;
    Some(report.ok)
}
