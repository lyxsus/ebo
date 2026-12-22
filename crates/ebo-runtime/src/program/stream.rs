//! Pure counter-addressed randomness. Explicitly split a stream to request
//! independent draws. Reordering calls or replaying a binding has no effect.
use super::{Engine, Env, Value, calls::Args, labeled, neural::LIMIT, ordered, tensor};
use crate::Ground;
use ebo_binary::{Scalar, Tensor, elements};
use ebo_syntax::Node;
use sha2::{Digest, Sha256};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stream([u8; 32]);

pub(super) fn signature(name: &str, n: usize) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "random" => (1, &[]),
        "uniform" if n == 2 => (2, &[]),
        "split" | "normal" | "shuffle" => (2, &[]),
        "bernoulli" => (3, &[]),
        _ => return None,
    })
}
fn field(h: &mut Sha256, tag: u8, data: &[u8]) {
    h.update([tag]);
    h.update((data.len() as u64).to_le_bytes());
    h.update(data)
}
fn term(h: &mut Sha256, k: &Ground) -> Result<()> {
    ordered::stable(k)?;
    field(
        h,
        if matches!(k, Ground::Iri(_)) { 1 } else { 2 },
        k.text().as_bytes(),
    );
    Ok(())
}
fn encode(h: &mut Sha256, v: &Value) -> Result<()> {
    if let Value::List(xs) = v {
        field(h, 3, &(xs.len() as u64).to_le_bytes());
        for x in xs {
            encode(h, x)?
        }
        Ok(())
    } else {
        term(
            h,
            &v.as_ground()
                .ok_or("stream keys must be RDF terms or tuples")?,
        )
    }
}

impl Stream {
    pub fn seed(seed: u64) -> Self {
        let mut h = Sha256::new();
        h.update(b"ebo-stream/1");
        h.update(seed.to_le_bytes());
        Self(h.finalize().into())
    }
    pub fn id(&self) -> String {
        format!("{:x}", Sha256::digest(self.0))
    }
    fn derive(self, domain: &str) -> Sha256 {
        let mut h = Sha256::new();
        h.update(self.0);
        field(&mut h, 0, domain.as_bytes());
        h
    }
    pub fn split(self, key: &Value) -> Result<Self> {
        let mut h = self.derive("split");
        encode(&mut h, key)?;
        Ok(Self(h.finalize().into()))
    }
    fn counter(self, domain: &str) -> Counter {
        Counter(u64::from_le_bytes(
            self.derive(domain).finalize()[..8].try_into().unwrap(),
        ))
    }
}

// SplitMix64. This stream is for reproducible numerical programs.
struct Counter(u64);
impl Counter {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        // 24 bits ensure that converting to Float32 cannot round up to 1.
        (self.next() >> 40) as f64 / 16777216.
    }
    fn below(&mut self, n: u64) -> usize {
        let cutoff = n.wrapping_neg() % n;
        loop {
            let x = self.next();
            if x >= cutoff {
                return (x % n) as usize;
            }
        }
    }
    fn sample(&mut self, name: &str, p: f64) -> f64 {
        match name {
            "uniform" => self.unit(),
            "bernoulli" => f64::from(self.unit() < p),
            "normal" => {
                libm::sqrt(-2. * libm::log(1. - self.unit()))
                    * libm::cos(std::f64::consts::TAU * self.unit())
            }
            _ => unreachable!(),
        }
    }
}

pub(super) fn draw(name: &str, s: Stream, p: f64, shape: &[Value]) -> Result<Value> {
    let (dims, axes) = labeled::dimensions(shape)?;
    let len = elements(&dims)?;
    if len > LIMIT || dims.len() > 64 {
        return Err("random tensor budget exceeded".into());
    }
    let mut samples = Vec::with_capacity(len);
    let mut rng = s.counter(name);
    let keyed = axes.iter().any(Option::is_some);
    for flat in 0..len {
        let x = if keyed {
            let mut h = s.derive(name);
            let mut offset = flat;
            // Address keyed dimensions by identity, positional dimensions by index.
            for (n, axis) in dims.iter().zip(&axes).rev() {
                let i = offset % n;
                offset /= n;
                if let Some(a) = axis {
                    field(&mut h, 4, a.space().as_bytes());
                    term(&mut h, &a.keys()[i])?;
                } else {
                    field(&mut h, 5, &(i as u64).to_le_bytes());
                }
            }
            Counter(u64::from_le_bytes(h.finalize()[..8].try_into().unwrap())).sample(name, p)
        } else {
            rng.sample(name, p)
        };
        samples.push(Scalar::Float(x));
    }
    labeled::wrap(
        Tensor::from_values("Float32".parse()?, dims, &samples)?,
        axes,
    )
}

fn apply(name: &str, xs: &[Value]) -> Result<Value> {
    match (name, xs) {
        ("random", [seed]) => Ok(Value::Stream(Stream::seed(
            tensor::natural(seed).map_err(|e| e.message)?,
        ))),
        ("split", [Value::Stream(s), key]) => s.split(key).map(Value::Stream),
        ("shuffle", [Value::Stream(s), v]) => {
            let Value::List(mut items) = ordered::apply("ordered", std::slice::from_ref(v))? else {
                unreachable!()
            };
            let mut rng = s.counter("shuffle");
            for i in (1..items.len()).rev() {
                items.swap(i, rng.below(i as u64 + 1))
            }
            Ok(Value::List(items))
        }
        ("uniform" | "normal", [Value::Stream(s), Value::List(shape)]) => draw(name, *s, 0., shape),
        ("bernoulli", [Value::Stream(s), p, Value::List(shape)]) => {
            let p = tensor::cast(p, crate::tensor::Precision::Float64)
                .map_err(|e| e.message)?
                .value();
            if !(0.0..=1.0).contains(&p) {
                return Err("probability outside [0,1]".into());
            }
            draw(name, *s, p, shape)
        }
        _ => Err(format!("invalid stream arguments to {name}")),
    }
}

impl Engine<'_> {
    pub(super) fn stream_builtin(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> ebo_modules::Result<Value> {
        let xs = args
            .positional
            .iter()
            .map(|n| self.eval(env, n))
            .collect::<ebo_modules::Result<Vec<_>>>()?;
        // `split` divides text at a separator or a stream by key.
        if name == "split" && matches!(xs.first(), Some(Value::String(_))) {
            return super::portable::apply(name, &xs).map_err(|e| self.error(env, node, "K001", e));
        }
        apply(name, &xs).map_err(|e| self.error(env, node, "O002", e))
    }
}
