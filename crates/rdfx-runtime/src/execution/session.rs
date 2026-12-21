//! Request/response state machine. The immutable host view is the authority
//! for local reply validation. A transport can reorder or retry a delivery
//! without changing the logical batch or advancing through a stale reply.
use super::{Answer, QueryPlan, Result, View, revision};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

#[derive(Clone, Copy, Debug, Default)]
pub struct Access {
    pub readable: usize,
    pub reference: bool,
    pub limit: usize,
}

impl Access {
    /// The caller owns this full local view. A serialized plan cannot call it.
    pub fn local() -> Self {
        Self {
            readable: usize::MAX,
            reference: true,
            limit: usize::MAX,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub plan: String,
    pub revision: String,
    pub round: usize,
    pub batch: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub request: Request,
    pub values: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Execution {
    plan: String,
    revision: String,
    status: &'static str,
    reason: Option<String>,
    answer: Option<Answer>,
    receipts: Vec<Reply>,
    reads: usize,
}

impl Execution {
    pub fn report(&self) -> Json {
        let mut report = json!(self);
        report["domain"] = json!("executionResult");
        report
    }
    pub fn answer(&self) -> Option<&Answer> {
        self.answer.as_ref()
    }
    pub fn status(&self) -> &'static str {
        self.status
    }
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }
    pub fn receipts(&self) -> &[Reply] {
        &self.receipts
    }
    pub fn reads(&self) -> usize {
        self.reads
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Read(Request),
    Done(Execution),
}

pub struct Session<'a> {
    plan: &'a QueryPlan,
    view: &'a View,
    access: Access,
    stamp: String,
    known: usize,
    bits: usize,
    receipts: Vec<Reply>,
    done: Option<Execution>,
}

impl QueryPlan {
    pub fn start<'a>(&'a self, view: &'a View, access: Access) -> Result<Session<'a>> {
        let mut session = Session {
            plan: self,
            view,
            access,
            stamp: revision(view),
            known: 0,
            bits: 0,
            receipts: vec![],
            done: None,
        };
        if self.report["status"] == "impossible" {
            session.end(
                "denied",
                Some("observation needs a forbidden assertion".into()),
                None,
            );
        } else if let Err(reason) = self.check_scope(view) {
            session.fallback(reason)?;
        } else if self.tree.is_none() {
            session.fallback("search budget exhausted".into())?;
        }
        Ok(session)
    }

    pub fn execute(&self, view: &View, access: Access) -> Result<Execution> {
        self.start(view, access)?.finish()
    }

    /// Replay the trace and independently evaluate the original algebra.
    /// This audit is an explicit full-view operation.
    pub fn verify(&self, view: &View, result: &Execution) -> Result<bool> {
        if result.plan != self.id || result.revision != revision(view) || result.answer.is_none() {
            return Ok(false);
        }
        let mut access = Access::local();
        if result.reason() == Some("read limit reached") {
            access.limit = result.reads;
        }
        Ok(self.execute(view, access)? == *result
            && result.answer() == Some(&self.reference(view)?))
    }
}

impl Session<'_> {
    fn end(&mut self, status: &'static str, reason: Option<String>, answer: Option<Answer>) {
        if self.done.is_none() {
            self.done = Some(Execution {
                plan: self.plan.id.clone(),
                revision: self.stamp.clone(),
                status,
                reason,
                answer,
                receipts: self.receipts.clone(),
                reads: self.known.count_ones() as usize,
            });
        }
    }

    fn fallback(&mut self, reason: String) -> Result<()> {
        if self.access.reference
            && self.access.readable & (self.plan.table.len() - 1) == self.plan.table.len() - 1
        {
            let answer = self.plan.reference(self.view)?;
            self.end("fallback", Some(reason), Some(answer));
        } else {
            self.end("residual", Some(reason), None);
        }
        Ok(())
    }

    pub fn cancel(&mut self) {
        self.end("cancelled", Some("cancelled by host".into()), None);
    }

    /// Polling twice issues the same logical request. Transports own their
    /// individual attempt numbers, timeouts, cancellation and retry budgets.
    pub fn poll(&mut self) -> Result<Step> {
        if let Some(done) = &self.done {
            return Ok(Step::Done(done.clone()));
        }
        let left = self.plan.rounds - self.receipts.len();
        let (batch, leaf) = self.plan.node(self.known, self.bits, left)?;
        if let Some(label) = leaf {
            self.end("executed", None, Some(self.plan.classes[label].clone()));
        } else if batch & !self.access.readable != 0 {
            self.end(
                "denied",
                Some(format!(
                    "missing read permission for mask {}",
                    batch & !self.access.readable
                )),
                None,
            );
        } else if (self.known | batch).count_ones() as usize > self.access.limit {
            self.fallback("read limit reached".into())?;
        } else {
            return Ok(Step::Read(Request {
                plan: self.plan.id.clone(),
                revision: self.stamp.clone(),
                round: self.receipts.len() + 1,
                batch,
            }));
        }
        Ok(Step::Done(self.done.clone().expect("terminal step")))
    }

    /// Resolve only the current, permitted batch from the admitted snapshot.
    pub fn read(&mut self, request: &Request) -> Result<Reply> {
        if !matches!(self.poll()?,Step::Read(ref next) if next==request) {
            return Err("request is not current".into());
        }
        Ok(Reply {
            request: request.clone(),
            values: self.plan.project(self.view, request.batch),
        })
    }

    /// Returns false for an exact duplicate. A malformed or stale response
    /// leaves the state unchanged and cannot trigger an unrestricted read.
    pub fn receive(&mut self, reply: Reply) -> Result<bool> {
        if self.receipts.contains(&reply) {
            return Ok(false);
        }
        if reply.values & !reply.request.batch != 0 {
            return Err("reply exceeds requested mask".into());
        }
        if self.read(&reply.request)? != reply {
            return Err("reply disagrees with snapshot".into());
        }
        self.accept(reply);
        Ok(true)
    }

    fn accept(&mut self, reply: Reply) {
        self.known |= reply.request.batch;
        self.bits |= reply.values;
        self.receipts.push(reply);
    }

    pub fn finish(&mut self) -> Result<Execution> {
        loop {
            match self.poll()? {
                Step::Done(e) => return Ok(e),
                Step::Read(request) => {
                    let values = self.plan.project(self.view, request.batch);
                    self.accept(Reply { request, values });
                }
            }
        }
    }
}
