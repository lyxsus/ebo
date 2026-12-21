//! Stable pooled attention over disjoint token occurrences. A split
//! (maximum, shifted log mass) retains information at large offsets.
use super::{
    Result, VERSION,
    frame::{AXIS, ELEMENTS, iri},
    invalid,
    math::Math,
    mismatch, numeric,
};
use crate::tensor::Precision;
use rdfx_modules::content_id;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Context {
    pub model: String,
    pub revision: String,
    pub snapshot: String,
    pub query: String,
    pub head: String,
    pub space: String,
    pub mask: String,
    pub draw: String,
    pub value_keys: Vec<String>,
    pub precision: Precision,
}
impl Context {
    fn validate(&self) -> Result<()> {
        for id in [
            &self.model,
            &self.revision,
            &self.snapshot,
            &self.query,
            &self.head,
            &self.space,
            &self.mask,
            &self.draw,
        ] {
            iri(id)?;
        }
        if self.value_keys.is_empty() || self.value_keys.len() > AXIS {
            return Err(invalid("invalid attention width"));
        }
        let mut keys = HashSet::new();
        for k in &self.value_keys {
            iri(k)?;
            if !keys.insert(k) {
                return Err(invalid("duplicate attention value key"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Token {
    pub id: String,
    pub logit: f64,
    pub value: Vec<f64>,
    pub active: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shard {
    pub id: String,
    pub tokens: Vec<Token>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pool {
    pub context: Context,
    pub shards: Vec<Shard>,
    pub incoming: Option<Vec<f64>>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Coverage {
    id: String,
    tokens: Vec<String>,
    active: usize,
    origin: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Stats {
    pub peak: f64,
    pub shifted_log_mass: f64,
    pub mean: Vec<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    version: u16,
    context: Context,
    coverage: Vec<Coverage>,
    stats: Option<Stats>,
}

/// Summaries can only be created by checking coverage and numeric invariants.
#[derive(Clone, Debug)]
pub struct Summary(Message);

#[derive(Clone, Debug, Serialize)]
pub struct Gradient {
    pub token: String,
    pub logit: f64,
    pub value: Vec<f64>,
}

fn fingerprint(s: &Shard) -> Result<String> {
    Ok(content_id(&serde_json::to_vec(s).map_err(invalid)?))
}
fn scale(math: Math, local: f64, peak: f64, shift: f64) -> Result<f64> {
    // For opposite finite extremes the subtraction can underflow to -inf.
    // The corresponding relative mass is exactly zero in both wire dtypes.
    let d = math.0.round(local - peak);
    if d == f64::NEG_INFINITY {
        return Ok(0.);
    }
    math.exp(math.add(d, shift)?)
}

impl Shard {
    pub fn summarize(&self, ctx: &Context) -> Result<Summary> {
        ctx.validate()?;
        iri(&self.id)?;
        let width = ctx.value_keys.len();
        if self.tokens.len() > AXIS || self.tokens.len().saturating_mul(width) > ELEMENTS {
            return Err(invalid("attention shard exceeds budget"));
        }
        let mut active = 0;
        let math = Math(ctx.precision);
        let mut peak = f64::NEG_INFINITY;
        for t in &self.tokens {
            iri(&t.id)?;
            if t.value.len() != width {
                return Err(mismatch("attention value dimension mismatch"));
            }
            for &v in &t.value {
                math.cast(v)?;
            }
            let logit = math.cast(t.logit)?;
            if t.active {
                active += 1;
                peak = peak.max(logit);
            }
        }
        let stats = if active == 0 {
            None
        } else {
            let mut total = 0.;
            let mut weights = Vec::with_capacity(active);
            for t in self.tokens.iter().filter(|t| t.active) {
                let w = scale(math, math.cast(t.logit)?, peak, 0.)?;
                weights.push(w);
                total = math.add(total, w)?;
            }
            let mut mean = vec![0.; width];
            for (t, w) in self.tokens.iter().filter(|t| t.active).zip(weights) {
                let alpha = math.div(w, total)?;
                for (x, &v) in mean.iter_mut().zip(&t.value) {
                    *x = math.add(*x, math.mul(alpha, math.cast(v)?)?)?;
                }
            }
            Some(Stats {
                peak,
                shifted_log_mass: math.log(total)?,
                mean,
            })
        };
        let coverage = vec![Coverage {
            id: self.id.clone(),
            tokens: self.tokens.iter().map(|t| t.id.clone()).collect(),
            active,
            origin: fingerprint(self)?,
        }];
        Summary::checked(Message {
            version: VERSION,
            context: ctx.clone(),
            coverage,
            stats,
        })
    }
}

impl Summary {
    fn checked(message: Message) -> Result<Self> {
        let ctx = &message.context;
        ctx.validate()?;
        if message.version != VERSION
            || message.coverage.is_empty()
            || message.coverage.len() > AXIS
        {
            return Err(invalid("invalid summary version or coverage"));
        }
        let mut shards = HashSet::new();
        let mut tokens = HashSet::new();
        let mut active = 0;
        for part in &message.coverage {
            iri(&part.id)?;
            if !shards.insert(&part.id) {
                return Err(mismatch("overlapping attention shards"));
            }
            if part.active > part.tokens.len()
                || part.origin.len() != 64
                || !part.origin.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(invalid("invalid attention coverage"));
            }
            active += part.active;
            for t in &part.tokens {
                iri(t)?;
                if !tokens.insert(t) {
                    return Err(mismatch("overlapping attention token keys"));
                }
                if tokens.len() > AXIS
                    || tokens.len().saturating_mul(ctx.value_keys.len()) > ELEMENTS
                {
                    return Err(invalid("attention pool exceeds budget"));
                }
            }
        }
        match &message.stats {
            None if active == 0 => (),
            Some(s) if active > 0 => {
                if s.mean.len() != ctx.value_keys.len() {
                    return Err(mismatch("summary width mismatch"));
                }
                let slack = super::Tolerance::for_dtype(ctx.precision).absolute;
                if s.shifted_log_mass < 0. || s.shifted_log_mass > (active as f64).ln() + slack {
                    return Err(numeric(
                        "shifted log mass is inconsistent with the active token count",
                    ));
                }
                for &v in s.mean.iter().chain([&s.peak, &s.shifted_log_mass]) {
                    if !v.is_finite() || ctx.precision.round(v) != v {
                        return Err(numeric("summary is inconsistent with its dtype"));
                    }
                }
            }
            _ => {
                return Err(invalid(
                    "empty attention pool must omit numerical statistics",
                ));
            }
        }
        Ok(Self(message))
    }
    pub fn context(&self) -> &Context {
        &self.0.context
    }
    pub fn stats(&self) -> Option<&Stats> {
        self.0.stats.as_ref()
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        let raw = serde_json::to_vec(&self.0).map_err(invalid)?;
        if raw.len() > 16 << 20 {
            return Err(invalid("attention message exceeds 16 MiB"));
        }
        Ok(raw)
    }
    pub fn decode(bytes: &[u8], expected: &Context) -> Result<Self> {
        if bytes.len() > 16 << 20 {
            return Err(invalid("attention message exceeds 16 MiB"));
        }
        let summary = Self::checked(serde_json::from_slice(bytes).map_err(invalid)?)?;
        if summary.context() != expected {
            return Err(mismatch("unexpected attention context"));
        }
        Ok(summary)
    }
    pub fn merge(self, other: Self) -> Result<Self> {
        let mut a = self.0;
        let b = other.0;
        if a.context != b.context {
            return Err(mismatch("different attention contexts"));
        }
        let math = Math(a.context.precision);
        let keys: HashSet<_> = a.coverage.iter().map(|p| &p.id).collect();
        if b.coverage.iter().any(|p| keys.contains(&p.id)) {
            return Err(mismatch("overlapping attention shards"));
        }
        let keys: HashSet<_> = a.coverage.iter().flat_map(|p| &p.tokens).collect();
        if b.coverage
            .iter()
            .flat_map(|p| &p.tokens)
            .any(|k| keys.contains(k))
        {
            return Err(mismatch("overlapping attention token keys"));
        }
        a.coverage.extend(b.coverage);
        a.stats = match (a.stats, b.stats) {
            (None, x) | (x, None) => x,
            (Some(x), Some(y)) => {
                let peak = x.peak.max(y.peak);
                let u = scale(math, x.peak, peak, x.shifted_log_mass)?;
                let v = scale(math, y.peak, peak, y.shifted_log_mass)?;
                let total = math.add(u, v)?;
                let alpha = math.div(u, total)?;
                let beta = math.div(v, total)?;
                let mean = x
                    .mean
                    .iter()
                    .zip(&y.mean)
                    .map(|(&x, &y)| math.add(math.mul(alpha, x)?, math.mul(beta, y)?))
                    .collect::<Result<_>>()?;
                Some(Stats {
                    peak,
                    shifted_log_mass: math.log(total)?,
                    mean,
                })
            }
        };
        Self::checked(a)
    }

    /// Backpropagation needs each local value and logit. The summary
    /// cannot synthesize a lost sender tape.
    pub fn pullback(&self, shard: &Shard, incoming: &[f64]) -> Result<Vec<Gradient>> {
        let actual = shard.summarize(self.context())?;
        if !self.0.coverage.contains(&actual.0.coverage[0]) {
            return Err(mismatch("missing or changed attention source"));
        }
        let ctx = self.context();
        if incoming.len() != ctx.value_keys.len() {
            return Err(mismatch("wrong attention cotangent width"));
        }
        let math = Math(ctx.precision);
        let dy = incoming
            .iter()
            .map(|&x| math.cast(x))
            .collect::<Result<Vec<_>>>()?;
        let stats = self
            .stats()
            .ok_or_else(|| numeric("an all-masked pool has no output or derivative"))?;
        let mut out = vec![];
        for t in &shard.tokens {
            let mut value = vec![0.; dy.len()];
            let mut logit = 0.;
            if t.active {
                let p = scale(
                    math,
                    math.cast(t.logit)?,
                    stats.peak,
                    -stats.shifted_log_mass,
                )?;
                for (k, &g) in dy.iter().enumerate() {
                    value[k] = math.mul(p, g)?;
                    logit = math.add(
                        logit,
                        math.mul(value[k], math.sub(math.cast(t.value[k])?, stats.mean[k])?)?,
                    )?;
                }
            }
            out.push(Gradient {
                token: t.id.clone(),
                value,
                logit,
            });
        }
        Ok(out)
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub stats: Option<Stats>,
    pub gradients: Option<Vec<Gradient>>,
    pub shard_bytes: Vec<usize>,
    pub tokens: usize,
    pub active: usize,
}

impl Pool {
    /// Simulate separate senders with a wire round trip at every leaf.
    /// Balance merges to avoid repeatedly copying a growing coverage set.
    pub fn evaluate(&self) -> Result<Outcome> {
        self.context.validate()?;
        if self.shards.is_empty() || self.shards.len() > 4096 {
            return Err(invalid("expected 1 to 4096 attention shards"));
        }
        let tokens: usize = self.shards.iter().map(|s| s.tokens.len()).sum();
        // Even empty shards send the entire context. Bound the replicated
        // axes and metadata before constructing any sender messages.
        let width = self.context.value_keys.len();
        if tokens > AXIS || tokens.max(self.shards.len()).saturating_mul(width) > ELEMENTS {
            return Err(invalid("attention pool exceeds budget"));
        }
        let bytes = serde_json::to_vec(&self.context).map_err(invalid)?.len();
        if bytes.saturating_mul(self.shards.len()) > 64 << 20 {
            return Err(invalid("replicated attention contexts exceed 64 MiB"));
        }
        fn combine(ctx: &Context, shards: &[Shard], sizes: &mut Vec<usize>) -> Result<Summary> {
            if let [s] = shards {
                let bytes = s.summarize(ctx)?.encode()?;
                sizes.push(bytes.len());
                return Summary::decode(&bytes, ctx);
            }
            let (left, right) = shards.split_at(shards.len() / 2);
            combine(ctx, left, sizes)?.merge(combine(ctx, right, sizes)?)
        }
        let mut shard_bytes = vec![];
        let summary = combine(&self.context, &self.shards, &mut shard_bytes)?;
        let active = summary.0.coverage.iter().map(|c| c.active).sum();
        let gradients = if let Some(dy) = &self.incoming {
            let mut out = Vec::with_capacity(tokens);
            for shard in &self.shards {
                out.extend(summary.pullback(shard, dy)?);
            }
            Some(out)
        } else {
            None
        };
        Ok(Outcome {
            stats: summary.0.stats,
            gradients,
            shard_bytes,
            tokens,
            active,
        })
    }
}
