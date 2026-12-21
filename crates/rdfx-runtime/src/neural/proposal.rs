//! Model evidence has no assertion authority. An approval is supplied by
//! the host for one exact proposal. The journal checks its base under lock.
use super::{Execution, Frame, Model, Result, VOCABULARY, denied, frame::iri, invalid, mismatch};
use crate::store::{Document, Edit, Revision, Store};
use rdfx_data::Dataset;
use rdfx_modules::content_id;
use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    statement: [String; 3],
    frame: String,
    snapshot: String,
    model: String,
    revision: String,
    query: String,
    draw: String,
    response: String,
    score: f64,
}

/// A host decision separate from the message. No deserializer is provided.
pub struct Approval(String);
impl Approval {
    pub fn for_proposal(id: impl Into<String>) -> Self {
        Self(id.into())
    }
}

impl Model {
    pub fn propose(
        &self,
        input: &Frame,
        subject: &str,
        predicate: &str,
        object: &str,
    ) -> Result<Proposal> {
        self.propose_on(input, subject, predicate, object, None)
    }
    pub(crate) fn propose_on(
        &self,
        input: &Frame,
        subject: &str,
        predicate: &str,
        object: &str,
        device: Option<&super::device::Runner>,
    ) -> Result<Proposal> {
        input.header().require(&self.expected)?;
        iri(predicate)?;
        iri(object)?;
        let row = self.expected.axes[0]
            .iter()
            .position(|key| key == subject)
            .ok_or_else(|| mismatch("proposal subject has no feature row"))?;
        if !self.expected.mask[row] {
            return Err(denied("cannot propose from a masked row"));
        }
        // A proposal ID commits to the response bits. As with ranking, a
        // small numerical discrepancy can change an observable decision.
        let scores = match device {
            Some(runner) => runner.exact_scores(self, input)?,
            None => self.forward(input, Execution::Full)?.scores().clone(),
        };
        let h = input.header();
        Ok(Proposal {
            statement: [subject.into(), predicate.into(), object.into()],
            frame: h.id.clone(),
            snapshot: h.snapshot.clone(),
            model: h.model.clone(),
            revision: h.revision.clone(),
            query: h.query.clone(),
            draw: h.draw.clone(),
            response: scores.encode()?.id(),
            score: scores.values()[row],
        })
    }
}

impl Proposal {
    pub fn id(&self) -> String {
        content_id(&serde_json::to_vec(self).expect("finite checked proposal"))
    }
    pub fn snapshot_for(revision: &Revision) -> String {
        format!("urn:rdfx:revision:{}", revision.id)
    }
    fn triple(&self) -> String {
        let [s, p, o] = &self.statement;
        format!("<{s}> <{p}> <{o}>")
    }
    /// Emit an RDF 1.2 triple term as the object of rdf:reifies. Its
    /// subject, predicate and object are all validated absolute IRIs.
    pub fn as_rdfx(&self) -> Result<String> {
        let text = format!(
            concat!(
                "nn:: = <{}>.\n",
                "rdf:: = <http://www.w3.org/1999/02/22-rdf-syntax-ns#>.\n",
                "<urn:rdfx:proposal:{}>: nn::Hypothesis {{\n",
                "    rdf::reifies <<({})>>;\n",
                "    nn::frame <{}>; nn::snapshot <{}>; nn::model <{}>;\n",
                "    nn::revision <{}>; nn::query <{}>; nn::draw <{}>;\n",
                "    nn::response <urn:sha256:{}>; nn::score {:e}\n",
                "}}.\n"
            ),
            VOCABULARY,
            self.id(),
            self.triple(),
            self.frame,
            self.snapshot,
            self.model,
            self.revision,
            self.query,
            self.draw,
            self.response,
            self.score
        );
        Dataset::parse(&text).map_err(|d| invalid(d.message))?;
        Ok(text)
    }
    pub fn accept(&self, journal: &Store, decision: &Approval) -> Result<Revision> {
        let id = self.id();
        if decision.0 != id {
            return Err(denied("host approval does not match this proposal"));
        }
        let latest = journal.head()?;
        if self.snapshot != Self::snapshot_for(&latest) {
            return Err(mismatch("stale proposal or non-journal snapshot"));
        }
        journal.apply(
            &latest.id,
            &format!("approve {id}"),
            Edit {
                add: Some(Document::new(
                    format!("{id}.rdfx"),
                    format!("{}.\n", self.triple()),
                )),
                ..Edit::default()
            },
        )
    }
}
