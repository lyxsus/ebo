//! What `ebo model neural` needs from the host: the scorer, its packets and the
//! endpoint in another process. The program is `lang/neural.ebo`.
use super::{System, err, field, list, record, text, values::word};
use crate::app::Result;
use ebo_data::Dataset;
use ebo_runtime::{
    lang::{Host, Tool},
    neural::{
        self, Encoding, Execution, Frame, Grant, Header, Model, Packet, Proposal, Tolerance,
        Traffic,
    },
    program::Value,
};
use serde_json::{Value as Json, json};
use std::{
    fs::File,
    io::{self, Read, Write},
    process::{Command, Stdio},
    time::Instant,
};

pub fn run(args: &[String]) -> Result<bool> {
    let arguments = vec![list(args.iter().map(|a| text(a.as_str())))];
    Tool::named("neural").run("start", arguments, &mut Neural::default())?;
    Ok(true)
}

fn explain(e: impl ToString) -> String {
    e.to_string()
}

fn read(path: &str, max: u64) -> Result<String> {
    let mut data = String::new();
    File::open(path)
        .map_err(err)?
        .take(max + 1)
        .read_to_string(&mut data)
        .map_err(err)?;
    if data.len() as u64 > max {
        return Err(format!("{path} exceeds input budget").into());
    }
    Ok(data)
}

/// The members of an object, each as its JSON text.
fn members(object: Json) -> Value {
    let Json::Object(object) = object else {
        return Value::Null;
    };
    Value::Record(
        object
            .into_iter()
            .map(|(name, v)| (name, text(v.to_string())))
            .collect(),
    )
}

#[derive(Default)]
struct Transfer {
    codec: Encoding,
    uncompressed: usize,
    traffic: Traffic,
    packets: Vec<Json>,
    largest_buffer: usize,
}
impl Transfer {
    fn count(&mut self, p: &Packet, h: &Header) {
        let bytes = p.traffic();
        self.traffic += bytes;
        self.uncompressed += h.dimensions[0] * h.dimensions[1] * h.dtype.width();
        self.largest_buffer = self.largest_buffer.max(p.buffer_bytes());
        self.packets
            .push(json!({"id":p.id(),"role":h.role,"encoding":p.encoding(),"traffic":bytes}));
    }
    fn receive(&mut self, rx: impl Read, h: &Header) -> Result<Frame> {
        let p = Packet::read(rx, Some(h)).map_err(explain)?;
        self.count(&p, h);
        p.decode(Some(h)).map_err(explain)
    }
    fn send(&mut self, tx: impl Write, f: &Frame) -> Result<()> {
        let p = f.encode_with(self.codec).map_err(explain)?;
        self.count(&p, f.header());
        p.write(tx).map_err(explain)
    }
}

struct Replies {
    scores: Frame,
    gradients: Option<[Frame; 2]>,
}

fn receive_back(
    m: &Model,
    incoming: &Frame,
    t: &mut Transfer,
    mut rx: impl Read,
) -> Result<[Frame; 2]> {
    let [a, b] = m.gradient_headers(incoming).map_err(explain)?;
    Ok([t.receive(&mut rx, &a)?, t.receive(rx, &b)?])
}

fn local(
    m: &Model,
    x: &Frame,
    dy: Option<&Frame>,
    grant: Option<&Grant>,
    transfer: &mut Transfer,
) -> Result<Replies> {
    let mut request = vec![];
    transfer.send(&mut request, x)?;
    if let Some(v) = dy {
        transfer.send(&mut request, v)?;
    }
    let mut response = vec![];
    neural::serve(m, grant, transfer.codec, &request[..], &mut response).map_err(explain)?;
    let mut rx = &response[..];
    let scores = transfer.receive(&mut rx, &m.score_header(x).map_err(explain)?)?;
    let gradients = dy
        .map(|v| receive_back(m, v, transfer, &mut rx))
        .transpose()?;
    neural::end(rx).map_err(explain)?;
    Ok(Replies { scores, gradients })
}

fn subprocess(
    config: &str,
    route: Option<&str>,
    m: &Model,
    x: &Frame,
    dy: Option<&Frame>,
    transfer: &mut Transfer,
) -> Result<Replies> {
    let mut cmd = Command::new(std::env::current_exe().map_err(explain)?);
    cmd.args(["model", "neural", "serve", config]);
    cmd.env(
        ebo_runtime::memory::VARIABLE,
        ebo_runtime::memory::inherited(),
    );
    if transfer.codec == Encoding::RowDictionary {
        cmd.arg("--compact");
    }
    if let Some(r) = route {
        cmd.args(["--allow-backward", r]);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(explain)?;
    // Drop both pipes even on validation failure so the other endpoint can exit.
    let result = (|| {
        let mut tx = child.stdin.take().unwrap();
        let mut rx = child.stdout.take().unwrap();
        transfer.send(&mut tx, x)?;
        let scores = transfer.receive(&mut rx, &m.score_header(x).map_err(explain)?)?;
        let gradients = if let Some(v) = dy {
            transfer.send(&mut tx, v)?;
            Some(receive_back(m, v, transfer, &mut rx)?)
        } else {
            None
        };
        drop(tx);
        neural::end(rx).map_err(explain)?;
        Ok(Replies { scores, gradients })
    })();
    let status = child.wait().map_err(explain)?;
    if !status.success() {
        return Err(format!("[N005] scorer endpoint exited with {status}"));
    }
    result
}

struct Ran {
    reference: neural::Forward<'static>,
    reuse: neural::Forward<'static>,
    route: Option<String>,
    incoming: Option<Frame>,
    replies: Option<Replies>,
}

#[derive(Default)]
struct Neural {
    // Leaked: a command reads one of each, and its passes borrow them.
    model: Option<&'static Model>,
    frame: Option<&'static Frame>,
    proposal: Option<Proposal>,
    values: Option<Vec<f64>>,
    forward: Option<Ran>,
    system: System,
}

impl Neural {
    fn model(&self) -> Result<&'static Model> {
        self.model.ok_or_else(|| "no model".into())
    }

    fn frame(&self) -> Result<&'static Frame> {
        self.frame.ok_or_else(|| "no frame".into())
    }

    /// Run the reference and the reusing scorer here.
    fn forward(&mut self, route: Option<&str>) -> Result<()> {
        let values = self.values.take();
        let (m, x) = (self.model()?, self.frame()?);
        if let Some(route) = route {
            m.authorize(&Grant::for_route(route)).map_err(explain)?;
        }
        let reference = m.forward(x, Execution::Full).map_err(explain)?;
        let reuse = m.forward(x, Execution::Reuse).map_err(explain)?;
        let incoming = values
            .map(|values| Frame::new(m.cotangent_header(reference.scores())?, values))
            .transpose()
            .map_err(explain)?;
        self.forward = Some(Ran {
            reference,
            reuse,
            route: route.map(Into::into),
            incoming,
            replies: None,
        });
        Ok(())
    }

    /// Send the input to a scorer and take its answers.
    fn exchange(&mut self, value: &Value) -> Result<Value> {
        let codec = codec(field(value, "compact")?);
        let process = matches!(field(value, "process")?, Value::Bool(true));
        let config = word(field(value, "config")?)?;
        let (m, x) = (self.model()?, self.frame()?);
        let f = self.forward.as_ref().ok_or("nothing has run")?;
        let route = f.route.as_deref();
        let dy = f.incoming.as_ref();
        let start = Instant::now();
        let mut t = Transfer {
            codec,
            ..Default::default()
        };
        let replies = if process {
            subprocess(config, route, m, x, dy, &mut t)?
        } else {
            let grant = route.map(Grant::for_route);
            local(m, x, dy, grant.as_ref(), &mut t)?
        };
        let elapsed = start.elapsed().as_nanos() as u64;
        let found = json!({
            "transport": if process { "childProcess" } else { "inProcess" },
            "plainPayloadBytes": t.uncompressed,
            "savedBytes": t.uncompressed - t.traffic.payload_bytes,
            "latencyNs": elapsed, "traffic": t.traffic, "totalBytes": t.traffic.total(),
            "packets": t.packets,
            "buffers": {"largestPacketBytes": t.largest_buffer,
                "inputNumericBytes": x.buffer_bytes(),
                "fullTapeBytes": f.reference.tape_bytes(),
                "reusedTapeBytes": f.reuse.tape_bytes()},
        });
        self.forward.as_mut().ok_or("nothing has run")?.replies = Some(replies);
        Ok(members(found))
    }

    /// The scores and gradients checked against the reference.
    fn results(&mut self) -> Result<Value> {
        let f = self.forward.take().ok_or("nothing has run")?;
        let (m, x) = (self.model()?, self.frame()?);
        let replies = f.replies.ok_or("nothing was sent")?;
        let (reference, reuse) = (f.reference, f.reuse);
        let tolerance = Tolerance::for_dtype(m.precision);
        let forward_error = tolerance
            .check(replies.scores.values(), reference.scores().values())
            .map_err(explain)?;
        let mut result = json!({
            "dtype": m.precision, "modelId": m.identity().map_err(explain)?,
            "choiceScope": m.choice_scope,
            "draw": x.header().draw, "mask": x.header().mask, "keys": x.header().axes[0],
            "scores": replies.scores.values(), "route": reuse.route(),
            "fullEvaluations": reference.evaluated(), "evaluations": reuse.evaluated(),
            "tolerance": tolerance, "maxAbsoluteError": forward_error,
            "backward": null, "assertionsAdded": 0,
        });
        let grant = f.route.as_deref().map(Grant::for_route);
        if let (Some(g), Some(incoming), Some([dx, dw])) = (grant, f.incoming, replies.gradients) {
            let full = reference.backward(&incoming, &g).map_err(explain)?;
            let compressed = reuse.backward(&incoming, &g).map_err(explain)?;
            let fx = tolerance
                .check(dx.values(), full.features.values())
                .map_err(explain)?;
            let fw = tolerance
                .check(dw.values(), full.parameters.values())
                .map_err(explain)?;
            result["backward"] = json!({"featureRows": dx.rows().collect::<Vec<_>>(),
                "parameters": dw.values(), "parameterKeys": dw.header().axes[1],
                "pooled": compressed.pooled,
                "maxFeatureError": fx, "maxParameterError": fw});
            result["maxAbsoluteError"] = json!(forward_error.max(fx).max(fw));
        }
        Ok(members(result))
    }
}

fn codec(compact: &Value) -> Encoding {
    if matches!(compact, Value::Bool(true)) {
        Encoding::RowDictionary
    } else {
        Encoding::Plain
    }
}

impl Host for Neural {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value> {
        Ok(match primitive {
            "neuralModel" => {
                let m: Model = serde_json::from_str(&read(word(&value)?, 4 << 20)?).map_err(err)?;
                m.validate().map_err(explain)?;
                self.model = Some(Box::leak(Box::new(m)));
                Value::Null
            }
            "neuralFrame" => {
                let data = Dataset::parse(&read(word(&value)?, 16 << 20)?)
                    .map_err(|d| format!("[{}] {}", d.code, d.message))?;
                let frame = Frame::from_dataset(&data).map_err(explain)?;
                self.frame = Some(Box::leak(Box::new(frame)));
                Value::Null
            }
            "propose" => {
                let part = |name| field(&value, name).and_then(word);
                let proposal = self
                    .model()?
                    .propose(
                        self.frame()?,
                        part("subject")?,
                        part("predicate")?,
                        part("object")?,
                    )
                    .map_err(explain)?;
                let ebo = proposal.as_ebo().map_err(explain)?;
                let found = json!({"id": proposal.id(), "evidence": proposal, "ebo": ebo});
                self.proposal = Some(proposal);
                record([("ebo", text(ebo)), ("members", members(found))])
            }
            "accept" => {
                let proposal = self.proposal.take().ok_or("no proposal")?;
                let directory = word(field(&value, "directory")?)?;
                let approval = word(field(&value, "approve")?)?;
                let r = proposal
                    .accept(
                        &ebo_runtime::store::Store::at(directory),
                        &neural::Approval::for_proposal(approval),
                    )
                    .map_err(explain)?;
                members(json!({"id": r.id, "sequence": r.sequence, "proposal": proposal.id(),
                    "triples": r.data.dataset.triple_count()}))
            }
            "attention" => {
                let pool: neural::attention::Pool =
                    serde_json::from_str(&read(word(&value)?, 16 << 20)?).map_err(err)?;
                text(json!(pool.evaluate().map_err(explain)?).to_string())
            }
            "pack" => {
                let p = self.frame()?.encode_with(codec(&value)).map_err(explain)?;
                p.write(io::stdout().lock()).map_err(explain)?;
                Value::Null
            }
            "inspectPacket" => {
                let mut input = io::stdin().lock();
                let p = Packet::read(&mut input, None).map_err(explain)?;
                neural::end(input).map_err(explain)?;
                let f = p.decode(None).map_err(explain)?;
                members(json!({"header": f.header(), "rows": f.rows().collect::<Vec<_>>(),
                    "encoding": p.encoding(), "id": p.id(), "traffic": p.traffic(),
                    "totalBytes": p.traffic().total()}))
            }
            "serve" => {
                let route = match field(&value, "route")? {
                    Value::Null => None,
                    route => Some(Grant::for_route(word(route)?)),
                };
                neural::serve(
                    self.model()?,
                    route.as_ref(),
                    codec(field(&value, "compact")?),
                    io::stdin().lock(),
                    io::stdout().lock(),
                )
                .map_err(explain)?;
                Value::Null
            }
            "incoming" => {
                let data = read(word(&value)?, 2 << 20)?;
                self.values = Some(serde_json::from_str(&data).map_err(err)?);
                Value::Null
            }
            "forward" => {
                let route = match &value {
                    Value::Null => None,
                    route => Some(word(route)?),
                };
                self.forward(route)?;
                Value::Null
            }
            "exchangePackets" => self.exchange(&value)?,
            "results" => self.results()?,
            _ => return self.system.perform(primitive, value),
        })
    }
}
