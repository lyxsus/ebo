//! Derive a finite representation from what a consumer observes now and
//! after each permitted edit. Keep the logical quotient independent of the
//! physical cost of encoding, updating and decoding a register.
mod layout;
pub mod lookup;
mod machine;
pub mod packing;
pub mod routes;

use crate::{
    discovery::{CountPlan, Edits, Result},
    execution::{QueryPlan, digest, revision},
    view::View,
};
use layout::Layout;
use machine::Machine;
use serde::Serialize;
use serde_json::{Value as Json, json};
use std::{collections::BTreeSet, rc::Rc};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[repr(u8)]
pub enum Strategy {
    #[default]
    Auto,
    Bitmap,
    Index,
    Quotient,
    Residual,
    Predictor,
}

const STRATEGIES: [Strategy; 5] = [
    Strategy::Bitmap,
    Strategy::Index,
    Strategy::Quotient,
    Strategy::Residual,
    Strategy::Predictor,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Policy {
    Snapshot,
    Insert,
    Remove,
    Mutable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Edit {
    pub bit: usize,
    pub present: bool,
}

impl Edit {
    fn apply(self, mask: usize) -> usize {
        if self.present {
            mask | (1 << self.bit)
        } else {
            mask & !(1 << self.bit)
        }
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    pub strategy: Strategy,
    /// Number of records that share a single deployed layout.
    pub copies: usize,
    pub max_bits: Option<usize>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            strategy: Strategy::Auto,
            copies: 1,
            max_bits: None,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct SetSpec {
    pub contains: Vec<String>,
    pub enumerate: bool,
    pub size: bool,
    pub complete: bool,
}

fn distinct(values: &[String]) -> bool {
    values.iter().collect::<BTreeSet<_>>().len() == values.len()
}

impl SetSpec {
    fn observe(&self, keys: &[String], mask: usize) -> Json {
        let selected: Vec<_> = keys
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, key)| key)
            .collect();
        let mut out = json!({"complete":self.complete});
        if self.enumerate {
            out["enumerate"] = json!(selected);
        }
        if self.size {
            if self.complete {
                out["size"] = json!(selected.len());
            } else {
                out["lowerBound"] = json!(selected.len());
            }
        }
        for key in &self.contains {
            let yes = selected.contains(&key);
            out["contains"][key] = json!((yes || self.complete).then_some(yes));
        }
        out
    }
}

enum Source {
    Set(Vec<String>, SetSpec),
    Count(Rc<CountPlan>),
    Query(Rc<QueryPlan>),
}

impl Source {
    fn keys(&self) -> Option<&[String]> {
        match self {
            Self::Set(k, _) => Some(k),
            Self::Count(p) => Some(p.domain()),
            Self::Query(_) => None,
        }
    }
    fn value(&self, m: usize) -> Json {
        match self {
            Self::Set(keys, spec) => spec.observe(keys, m),
            Self::Count(p) => json!(p.raw(m)),
            Self::Query(p) => json!(p.classes()[p.table()[m]]),
        }
    }
}

/// Immutable checked layout. Neither optimizer scores nor compiler reports
/// can create live read permission.
pub struct Representation {
    source: Source,
    n: usize,
    edits: Vec<Edit>,
    labels: Vec<Json>,
    machine: Machine,
    layout: Layout,
    id: String,
    report: Json,
}

impl Representation {
    pub fn set(
        keys: Vec<String>,
        spec: SetSpec,
        policy: Policy,
        options: Options,
    ) -> Result<Rc<Self>> {
        if !(1..=8).contains(&keys.len())
            || !distinct(&keys)
            || keys
                .iter()
                .any(|k| oxrdf::NamedNode::new(k.as_str()).is_err())
        {
            return Err("finite set needs 1..8 distinct IRI keys".into());
        }
        if !distinct(&spec.contains)
            || spec.contains.iter().any(|k| !keys.contains(k))
            || (!spec.size && !spec.enumerate && spec.contains.is_empty())
        {
            return Err("declare size, enumerate or distinct contains keys from the domain".into());
        }
        let desc = json!({"kind":"set","keys":keys,"spec":spec});
        Self::derive(keys.len(), Source::Set(keys, spec), desc, policy, options)
    }

    pub fn count(plan: Rc<CountPlan>, options: Options) -> Result<Rc<Self>> {
        let policy = match plan.edits() {
            Edits::Snapshot => Policy::Snapshot,
            Edits::Insert => Policy::Insert,
            Edits::Mutable => Policy::Mutable,
        };
        let desc = json!({"kind":"count","keys":plan.domain(),"consumer":plan.summary()});
        Self::derive(
            plan.domain().len(),
            Source::Count(plan),
            desc,
            policy,
            options,
        )
    }

    pub fn query(plan: Rc<QueryPlan>, policy: Policy, options: Options) -> Result<Rc<Self>> {
        if plan.report()["policy"]["allowed"] != plan.table().len() - 1 {
            return Err(
                "building a query index requires an unrestricted assertion contract".into(),
            );
        }
        let desc = json!({"kind":"query","id":plan.id(),"keys":plan.report()["bits"],"observe":plan.observation()});
        Self::derive(
            plan.axes().len(),
            Source::Query(plan),
            desc,
            policy,
            options,
        )
    }

    fn derive(
        n: usize,
        source: Source,
        desc: Json,
        policy: Policy,
        options: Options,
    ) -> Result<Rc<Self>> {
        if !(1..=1_000_000).contains(&options.copies) {
            return Err("copies must be 1..1000000".into());
        }
        let edits: Vec<_> = [true, false]
            .into_iter()
            .filter(|&present| match policy {
                Policy::Snapshot => false,
                Policy::Insert => present,
                Policy::Remove => !present,
                Policy::Mutable => true,
            })
            .flat_map(|present| (0..n).map(move |bit| Edit { bit, present }))
            .collect();
        let mut labels = vec![];
        let outputs: Vec<_> = (0..1 << n)
            .map(|mask| {
                let value = source.value(mask);
                let id = labels.iter().position(|v| v == &value).unwrap_or_else(|| {
                    labels.push(value);
                    labels.len() - 1
                });
                id as u8
            })
            .collect();
        let machine = Machine::derive(&outputs, &edits)?;
        let mut reports = vec![];
        let mut best = None;
        for strategy in STRATEGIES {
            let layout = Layout::build(strategy, &outputs, &machine);
            let (cost, mut report) = layout.certificate(&outputs, &edits, options.copies)?;
            let allowed = (options.strategy == Strategy::Auto || options.strategy == strategy)
                && options.max_bits.is_none_or(|b| layout.width(n) <= b);
            report["allowed"] = json!(allowed);
            reports.push(report);
            if allowed && best.as_ref().is_none_or(|(score, _)| cost < *score) {
                best = Some((cost, layout));
            }
        }
        let Some((cost, layout)) = best else {
            return Err(format!(
                "no allowed representation fits the bit bound, {} distinct states required",
                machine.decoder.len()
            ));
        };
        let manifest = json!({"version":1,"source":desc,"policy":policy,"strategy":layout.strategy(),"outputs":outputs});
        let id = digest(&manifest);
        let mut report = json!({"domain":"representation","id":id,"status":"verified","source":desc,"edits":policy,
            "states":machine.decoder.len(),"initialStates":labels.len(),"refinement":machine.levels,
            "answers":labels,"width":layout.width(n),"strategy":layout.strategy(),"copies":options.copies,
            "maxBits":options.max_bits,"costBytes":cost,"candidates":reports,
            "cost":"layout bytes plus packed worst-case payload, shared metadata excluded",
            "authority":"none","scope":"point edits in the declared finite domain, observation only"});
        if let Some((a, b)) = (0..outputs.len()).find_map(|a| {
            (a + 1..outputs.len())
                .find(|&b| outputs[a] == outputs[b] && machine.encoder[a] != machine.encoder[b])
                .map(|b| (a, b))
        }) {
            let path = machine
                .distinguish(a, b, &edits)?
                .expect("different classes");
            report["collision"] = json!({"worlds":[a,b],"separatedBy":path});
        }
        Ok(Rc::new(Self {
            source,
            n,
            edits,
            labels,
            machine,
            layout,
            id,
            report,
        }))
    }

    pub fn report(&self) -> &Json {
        &self.report
    }
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn states(&self) -> usize {
        self.machine.decoder.len()
    }
    pub fn edits(&self) -> &[Edit] {
        &self.edits
    }
    pub fn keys(&self) -> Option<&[String]> {
        self.source.keys()
    }
    pub fn query_plan(&self) -> Option<&QueryPlan> {
        if let Source::Query(p) = &self.source {
            Some(p)
        } else {
            None
        }
    }

    pub fn key(&self, name: &str) -> Result<usize> {
        self.keys()
            .and_then(|keys| keys.iter().position(|k| k == name))
            .ok_or_else(|| format!("key outside set domain: {name}"))
    }
    pub fn mask<'a>(&self, keys: impl Iterator<Item = &'a str>) -> Result<usize> {
        if self.keys().is_none() {
            return Err("query representation expects a snapshot".into());
        }
        keys.map(|s| self.key(s))
            .try_fold(0, |m, i| Ok(m | (1 << i?)))
    }
    fn valid(&self, mask: usize) -> Result<()> {
        if mask >= 1 << self.n {
            return Err("mask outside finite contract".into());
        }
        Ok(())
    }

    pub fn distinguish(&self, a: usize, b: usize) -> Result<Json> {
        self.valid(a)?;
        self.valid(b)?;
        let path = self.machine.distinguish(a, b, &self.edits)?;
        let mut end = [a, b];
        for op in path.iter().flatten() {
            end = end.map(|x| op.apply(x));
        }
        let keys = &self.report["source"]["keys"];
        let changes: Vec<_> = path
            .iter()
            .flatten()
            .map(|e| json!([if e.present { "add" } else { "remove" }, keys[e.bit]]))
            .collect();
        Ok(
            json!({"domain":"distinguish","equivalent":path.is_none(),"edits":changes,
            "before":([a,b].map(|m|self.source.value(m))),"answers":end.map(|m|self.source.value(m))}),
        )
    }

    pub fn index(self: &Rc<Self>, mask: usize) -> Result<Index> {
        self.valid(mask)?;
        Ok(Index {
            plan: self.clone(),
            code: self.layout.encode(mask),
            revision: digest(&(&self.id, mask)),
        })
    }
    pub fn from_view(self: &Rc<Self>, view: &View) -> Result<Index> {
        let plan = self.query_plan().ok_or("expected query representation")?;
        let mut index = self.index(plan.world(view)?)?;
        index.revision = revision(view);
        Ok(index)
    }

    /// Pack complete records without a per-record byte-alignment penalty.
    /// Payloads are interpreted only alongside a trusted plan and count.
    pub fn pack(&self, masks: &[usize]) -> Result<Vec<u8>> {
        if masks.len() > 1_000_000 {
            return Err("batch exceeds record limit".into());
        }
        self.layout.pack(self.n, masks)
    }

    /// Validate the whole payload first. Visiting a large batch reuses the
    /// answer dictionary and requires one label byte per record.
    pub fn visit(&self, bytes: &[u8], count: usize, mut emit: impl FnMut(&Json)) -> Result<()> {
        if count > 1_000_000 {
            return Err("batch exceeds record limit".into());
        }
        for label in self.layout.unpack(self.n, bytes, count)? {
            emit(&self.labels[label as usize]);
        }
        Ok(())
    }

    pub fn unpack(&self, bytes: &[u8], count: usize) -> Result<Vec<Json>> {
        if count > 4096 {
            return Err("use visit for more than 4096 decoded records".into());
        }
        let mut values = Vec::with_capacity(count);
        self.visit(bytes, count, |v| values.push(v.clone()))?;
        Ok(values)
    }

    pub fn packed_report(&self, masks: &[usize]) -> Result<Json> {
        let data = self.pack(masks)?;
        let values = self.unpack(&data, masks.len())?;
        if !masks
            .iter()
            .map(|&m| self.source.value(m))
            .eq(values.iter().cloned())
        {
            return Err("physical roundtrip mismatch".into());
        }
        Ok(
            json!({"domain":"packed","status":"verified","plan":self.id,"records":masks.len(),
            "bytes":data.len(),"payload":data,"observations":values}),
        )
    }
}

/// Stores only the physical register, its version and the shared program.
/// No hidden raw history is needed for an update.
#[derive(Clone)]
pub struct Index {
    plan: Rc<Representation>,
    code: Vec<u8>,
    revision: String,
}

impl Index {
    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn plan(&self) -> &Rc<Representation> {
        &self.plan
    }
    pub fn observe(&self) -> &Json {
        &self.plan.labels[self.plan.layout.read(&self.code).0 as usize]
    }
    pub fn report(&self) -> Json {
        let (_, repair) = self.plan.layout.read(&self.code);
        json!({"domain":"index","plan":self.plan.id,"revision":self.revision,"register":self.code,
            "strategy":self.plan.layout.strategy(),"answer":self.observe(),"corrected":repair})
    }
    pub fn update(&self, base: &str, changes: &[Edit]) -> Result<Self> {
        if base != self.revision {
            return Err("stale index revision".into());
        }
        if changes.len() > 4096 {
            return Err("too many edits".into());
        }
        let mut next = self.clone();
        for e in changes {
            let slot = self
                .plan
                .edits
                .iter()
                .position(|x| x == e)
                .ok_or("edit outside declared policy")?;
            next.code = self.plan.layout.update(&next.code, &self.plan.edits, slot);
            next.revision = digest(&(&next.revision, e));
        }
        Ok(next)
    }
    /// Check the physical register against a fresh encoding. A layout can
    /// retain more distinctions than the minimal quotient.
    pub fn matches(&self, mask: usize) -> Result<bool> {
        self.plan.valid(mask)?;
        let expected = self.plan.layout.encode(mask);
        Ok(self.code == expected && *self.observe() == self.plan.source.value(mask))
    }
    pub fn matches_view(&self, view: &View) -> Result<bool> {
        let plan = self
            .plan
            .query_plan()
            .ok_or("expected query representation")?;
        Ok(self.matches(plan.world(view)?)? && *self.observe() == json!(plan.reference(view)?))
    }
}
