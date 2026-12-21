//! Placement over verified read trees. The cost model is finite, and
//! execution authority is supplied separately by the host.
mod peer;
mod schedule;
use crate::{
    discovery::Result,
    execution::{QueryPlan, digest},
};
pub use peer::{Command, Fragment, Shard};
pub use schedule::{Checkpoint, Coordinator, Dispatch, Event, Grant, Preview};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Site {
    pub name: String,
    pub allowed: usize,
    pub capacity: usize,
    /// Modeled cost per contacted worker and per requested bit.
    pub start: u64,
    pub read: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub replicas: usize,
    pub failures: usize,
    pub budget: usize,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            replicas: 1,
            failures: 0,
            budget: 100_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Route {
    pub cost: u64,
    pub parts: Vec<usize>,
}

fn bits(mut flags: usize) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if flags == 0 {
            None
        } else {
            let bit = 1usize << flags.trailing_zeros();
            flags ^= bit;
            Some(bit)
        }
    })
}

fn route(sites: &[Site], copies: &[usize], batch: usize, down: usize) -> Option<Route> {
    // Enumerate contacted site subsets. For a fixed subset, choose the
    // cheapest permitted reader independently per bit. A redundant site
    // can always be removed because all setup costs are nonnegative.
    let mut best = None;
    for group in 1..1 << sites.len() {
        if group & down != 0 {
            continue;
        }
        let mut parts = vec![0; sites.len()];
        let mut cost = 0;
        let mut complete = true;
        for bit in bits(batch) {
            let reader = (0..sites.len())
                .filter(|&i| group & (1 << i) != 0 && copies[i] & bit != 0)
                .min_by_key(|&i| (sites[i].read, i));
            let Some(i) = reader else {
                complete = false;
                break;
            };
            if parts[i] == 0 {
                cost += sites[i].start;
            }
            cost += sites[i].read;
            parts[i] |= bit;
        }
        if complete {
            let candidate = Route { cost, parts };
            if best.as_ref().is_none_or(|b| &candidate < b) {
                best = Some(candidate);
            }
        }
    }
    best
}

fn demands(query: &QueryPlan, world: usize) -> Result<Vec<usize>> {
    let mut known = 0;
    let mut batches = vec![];
    for left in (0..=query.rounds()).rev() {
        let (batch, leaf) = query.node(known, world & known, left)?;
        if let Some(label) = leaf {
            if query.table()[world] != label {
                return Err("tree disagrees with query".into());
            }
            return Ok(batches);
        }
        known |= batch;
        batches.push(batch);
    }
    Err("unterminated decision tree".into())
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Choice {
    total: u64,
    worst_frame: u64,
    copies: Vec<usize>,
}

struct Search<'a> {
    sites: &'a [Site],
    choices: Vec<(usize, Vec<usize>)>,
    demand: BTreeMap<usize, u64>,
    scenarios: Vec<usize>,
    best: Option<Choice>,
    remaining: usize,
    tested: usize,
    exhausted: bool,
}

impl Search<'_> {
    fn find(&mut self, i: usize, copies: &mut [usize]) {
        if i < self.choices.len() {
            let bit = self.choices[i].0;
            for j in 0..self.choices[i].1.len() {
                let group = self.choices[i].1[j];
                if (0..copies.len()).any(|k| {
                    group & (1 << k) != 0
                        && copies[k].count_ones() as usize >= self.sites[k].capacity
                }) {
                    continue;
                }
                for (k, mask) in copies.iter_mut().enumerate() {
                    if group & (1 << k) != 0 {
                        *mask |= bit;
                    }
                }
                self.find(i + 1, copies);
                for mask in copies.iter_mut() {
                    *mask &= !bit;
                }
                if self.exhausted {
                    break;
                }
            }
            return;
        }
        if self.remaining == 0 {
            self.exhausted = true;
            return;
        }
        self.remaining -= 1;
        self.tested += 1;
        let mut candidate = Choice {
            total: 0,
            worst_frame: 0,
            copies: copies.to_vec(),
        };
        for &down in &self.scenarios {
            for (&batch, &times) in &self.demand {
                let Some(r) = route(self.sites, copies, batch, down) else {
                    return;
                };
                candidate.total += times * r.cost;
                candidate.worst_frame = candidate.worst_frame.max(r.cost);
                if self
                    .best
                    .as_ref()
                    .is_some_and(|b| candidate.total > b.total)
                {
                    return;
                }
            }
        }
        if self.best.as_ref().is_none_or(|b| &candidate < b) {
            self.best = Some(candidate);
        }
    }
}

pub struct Deployment {
    query: Rc<QueryPlan>,
    sites: Vec<Site>,
    copies: Vec<usize>,
    scenarios: Vec<usize>,
    id: String,
    report: Json,
}

impl Deployment {
    pub fn place(query: Rc<QueryPlan>, sites: Vec<Site>, options: Options) -> Result<Rc<Self>> {
        if !(1..=4).contains(&sites.len())
            || options.replicas == 0
            || options.replicas > sites.len()
            || options.failures > 1
            || options.failures >= options.replicas
        {
            return Err("expected 1..4 sites, 1..site count replicas, and 0 or 1 tolerated failures below replica count".into());
        }
        let worlds = query.table().len();
        let mut names = BTreeSet::new();
        for site in &sites {
            if site.name.len() > 512
                || oxrdf::NamedNode::new(site.name.as_str()).is_err()
                || !names.insert(&site.name)
                || site.allowed >= worlds
                || site.capacity > 8
                || site.read > 1_000_000
                || site.start > 1_000_000
            {
                return Err("invalid or duplicate site, mask, slot limit or price".into());
            }
        }
        if options.budget > 100_000 {
            return Err("at most 100000 placement candidates".into());
        }
        let mut demand = BTreeMap::new();
        for mask in 0..worlds {
            for batch in demands(&query, mask)? {
                *demand.entry(batch).or_insert(0) += 1;
            }
        }
        let relevant = demand.keys().fold(0, |a, b| a | *b);
        let mut choices = vec![];
        for bit in bits(relevant) {
            let holders: Vec<_> = (1usize..1 << sites.len())
                .filter(|group| {
                    group.count_ones() as usize == options.replicas
                        && sites
                            .iter()
                            .enumerate()
                            .all(|(i, s)| group & (1 << i) == 0 || s.allowed & bit != 0)
                })
                .collect();
            if holders.is_empty() {
                return Err(format!(
                    "no legal replica set for bit {}",
                    bit.trailing_zeros()
                ));
            }
            choices.push((bit, holders));
        }
        choices.sort_by_key(|(_, groups)| groups.len());
        let mut scenarios = vec![0];
        if options.failures == 1 {
            scenarios.extend((0..sites.len()).map(|i| 1 << i));
        }
        let mut search = Search {
            sites: &sites,
            choices,
            demand,
            scenarios: scenarios.clone(),
            best: None,
            remaining: options.budget,
            tested: 0,
            exhausted: false,
        };
        search.find(0, &mut vec![0; sites.len()]);
        let Some(choice) = search.best else {
            return Err(if search.exhausted {
                "placement search budget exhausted"
            } else {
                "no placement satisfies the site capacity bounds"
            }
            .into());
        };
        let copies = choice.copies;
        let id = digest(&("rdfx/placement/1", query.id(), &sites, &copies, &scenarios));
        let report = json!({"domain":"deployment","status":"verified","id":id,"plan":query.id(),
            "assignments":copies,"sites":sites,"replicas":options.replicas,"failures":options.failures,
            "tested":search.tested,"budget":options.budget,"optimal":!search.exhausted,
            "totalCost":choice.total,"worstBatch":choice.worst_frame,"scenarios":scenarios,"worlds":worlds,
            "demand":search.demand,"objective":"sum of per-site startup and bit prices over uniform worlds and declared outages, then worst batch, then masks",
            "authority":"none","scope":"fixed read tree, static replicas and one unavailable site at most"});
        let plan = Rc::new(Self {
            query,
            sites,
            copies,
            scenarios,
            id,
            report,
        });
        plan.validate()?;
        Ok(plan)
    }

    pub fn report(&self) -> &Json {
        &self.report
    }
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn query(&self) -> &QueryPlan {
        &self.query
    }
    pub fn sites(&self) -> &[Site] {
        &self.sites
    }
    pub fn assignments(&self) -> &[usize] {
        &self.copies
    }
    pub fn site(&self, name: &str) -> Result<usize> {
        self.sites
            .iter()
            .position(|s| s.name == name)
            .ok_or_else(|| format!("unknown site {name}"))
    }
    pub fn route(&self, batch: usize, down: usize) -> Result<Route> {
        if batch == 0 || batch >= self.query.table().len() || down >= 1 << self.sites.len() {
            return Err("invalid request or outage mask".into());
        }
        route(&self.sites, &self.copies, batch, down)
            .ok_or_else(|| "no live replica covers the remaining request".into())
    }

    fn validate(&self) -> Result<()> {
        let mut total = 0;
        let mut worst = 0;
        for (site, &mask) in self.sites.iter().zip(&self.copies) {
            if mask & !site.allowed != 0 || mask.count_ones() as usize > site.capacity {
                return Err("invalid worker placement".into());
            }
        }
        for &down in &self.scenarios {
            for world in 0..self.query.table().len() {
                for batch in demands(&self.query, world)? {
                    let r = self.route(batch, down)?;
                    let mut union = 0;
                    for (i, &part) in r.parts.iter().enumerate() {
                        if part & (union | !self.copies[i]) != 0
                            || down & (1 << i) != 0 && part != 0
                        {
                            return Err("illegal or overlapping placement".into());
                        }
                        union |= part;
                    }
                    if union != batch {
                        return Err("incomplete placement".into());
                    }
                    total += r.cost;
                    worst = worst.max(r.cost);
                }
            }
        }
        if self.report["totalCost"] != total || self.report["worstBatch"] != worst {
            return Err("placement cost differs on replay".into());
        }
        Ok(())
    }
}

fn arrivals(
    pieces: &[usize],
    world: usize,
    have: usize,
    value: usize,
    batch: usize,
) -> Result<usize> {
    if pieces.is_empty() {
        if have != batch || value != world & batch {
            return Err("arrival order changed a batch".into());
        }
        return Ok(1);
    }
    let mut orders = 0;
    for (i, &part) in pieces.iter().enumerate() {
        if part & have != 0 {
            return Err("duplicate assignment".into());
        }
        let mut rest = pieces.to_vec();
        rest.remove(i);
        orders += arrivals(&rest, world, have | part, value | (world & part), batch)?;
    }
    Ok(orders)
}

impl Deployment {
    /// Finite audit of all declared static failures and receive orders.
    /// Count independent per-batch permutations by the product rule.
    pub fn audit(&self) -> Result<Json> {
        let mut rows = vec![];
        let mut orders = 0;
        for &down in &self.scenarios {
            for world in 0..self.query.table().len() {
                let mut batches = vec![];
                let mut cost = 0;
                let mut count = 1;
                for batch in demands(&self.query, world)? {
                    let route = self.route(batch, down)?;
                    let parts: Vec<_> = route.parts.iter().copied().filter(|&p| p != 0).collect();
                    count *= arrivals(&parts, world, 0, 0, batch)?;
                    cost += route.cost;
                    batches.push(route.parts);
                }
                orders += count;
                rows.push(json!({"world":world,"offline":down,"cost":cost,"batches":batches,"orders":count,
                    "answer":self.query.classes()[self.query.table()[world]]}));
            }
        }
        Ok(
            json!({"deployment":self.report(),"bits":self.query.report()["bits"],"orders":orders,"rows":rows}),
        )
    }
}
