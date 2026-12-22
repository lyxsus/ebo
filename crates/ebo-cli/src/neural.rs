use crate::{USAGE, write_stdout};
use ebo_data::Dataset;
use ebo_runtime::neural::{
    self, Encoding, Execution, Frame, Grant, Header, Model, Packet, Tolerance, Traffic,
};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, Read, Write},
    process::{Command, Stdio},
    time::Instant,
};

type Result<T> = std::result::Result<T, String>;
fn explain(e: impl ToString) -> String {
    e.to_string()
}
pub(super) fn read(path: &str, max: u64) -> Result<String> {
    let mut data = String::new();
    File::open(path)
        .map_err(explain)?
        .take(max + 1)
        .read_to_string(&mut data)
        .map_err(explain)?;
    if data.len() as u64 > max {
        return Err(format!("{path} exceeds input budget"));
    }
    Ok(data)
}
pub(super) fn model(path: &str) -> Result<Model> {
    let m: Model = serde_json::from_str(&read(path, 4 << 20)?).map_err(explain)?;
    m.validate().map_err(explain)?;
    Ok(m)
}
fn frame(path: &str) -> Result<Frame> {
    let data = Dataset::parse(&read(path, 16 << 20)?)
        .map_err(|d| format!("[{}] {}", d.code, d.message))?;
    Frame::from_dataset(&data).map_err(explain)
}
fn encoding<'a>(args: &'a [&'a str]) -> (Encoding, &'a [&'a str]) {
    match args {
        ["--compact", rest @ ..] => (Encoding::RowDictionary, rest),
        _ => (Encoding::Plain, args),
    }
}
fn print(value: Value) -> Result<bool> {
    write_stdout(&format!("{value}\n"))
}
fn packet_summary(p: &Packet) -> Result<Value> {
    let f = p.decode(None).map_err(explain)?;
    Ok(
        json!({"header":f.header(),"rows":f.rows().collect::<Vec<_>>(),
        "encoding":p.encoding(),"id":p.id(),"traffic":p.traffic(),"totalBytes":p.traffic().total()}),
    )
}

pub fn run(args: Vec<String>) -> Result<bool> {
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["propose", config, input, s, p, o, options @ ..] => {
            let proposal = model(config)?
                .propose(&frame(input)?, s, p, o)
                .map_err(explain)?;
            let text = proposal.as_ebo().map_err(explain)?;
            match options {
                [] => write_stdout(&text),
                ["--json"] => print(json!({"id":proposal.id(),"evidence":proposal,"ebo":text})),
                _ => Err(USAGE.into()),
            }
        }
        ["accept", directory, config, input, s, p, o, "--approve", id] => {
            let proposal = model(config)?
                .propose(&frame(input)?, s, p, o)
                .map_err(explain)?;
            let r = proposal
                .accept(
                    &ebo_runtime::store::Store::at(directory),
                    &neural::Approval::for_proposal(*id),
                )
                .map_err(explain)?;
            print(
                json!({"id":r.id,"sequence":r.sequence,"proposal":proposal.id(),"triples":r.data.dataset.triple_count()}),
            )
        }
        ["attention", path] => {
            let pool: neural::attention::Pool =
                serde_json::from_str(&read(path, 16 << 20)?).map_err(explain)?;
            print(json!(pool.evaluate().map_err(explain)?))
        }
        ["pack", path, rest @ ..] => {
            let (codec, extra) = encoding(rest);
            if !extra.is_empty() {
                return Err(USAGE.into());
            }
            let p = frame(path)?.encode_with(codec).map_err(explain)?;
            p.write(io::stdout().lock()).map_err(explain)?;
            Ok(true)
        }
        ["inspect"] => {
            let mut input = io::stdin().lock();
            let p = Packet::read(&mut input, None).map_err(explain)?;
            neural::end(input).map_err(explain)?;
            print(packet_summary(&p)?)
        }
        ["serve", config, rest @ ..] => {
            let m = model(config)?;
            let (codec, rest) = encoding(rest);
            let grant = match rest {
                [] => None,
                ["--allow-backward", route] => Some(Grant::for_route(*route)),
                _ => return Err(USAGE.into()),
            };
            neural::serve(
                &m,
                grant.as_ref(),
                codec,
                io::stdin().lock(),
                io::stdout().lock(),
            )
            .map_err(explain)?;
            Ok(true)
        }
        [op @ ("run" | "exchange"), config, path, rest @ ..] => {
            let m = model(config)?;
            let f = frame(path)?;
            let (codec, rest) = encoding(rest);
            let training = match rest {
                [] => None,
                ["--allow-backward", route, "--incoming", incoming] => {
                    let values: Vec<f64> =
                        serde_json::from_str(&read(incoming, 2 << 20)?).map_err(explain)?;
                    Some((*route, values))
                }
                _ => return Err(USAGE.into()),
            };
            let endpoint = (*op == "exchange").then_some(*config);
            print(compare(&m, &f, training, endpoint, codec)?)
        }
        _ => Err(USAGE.into()),
    }
}

#[derive(Default)]
struct Transfer {
    codec: Encoding,
    uncompressed: usize,
    traffic: Traffic,
    packets: Vec<Value>,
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

fn compare(
    m: &Model,
    x: &Frame,
    training: Option<(&str, Vec<f64>)>,
    endpoint: Option<&str>,
    codec: Encoding,
) -> Result<Value> {
    let route = training.as_ref().map(|(id, _)| *id);
    let grant = route.map(Grant::for_route);
    if let Some(g) = &grant {
        m.authorize(g).map_err(explain)?;
    }
    let reference = m.forward(x, Execution::Full).map_err(explain)?;
    let reuse = m.forward(x, Execution::Reuse).map_err(explain)?;
    let dy = training
        .map(|(_, values)| Frame::new(m.cotangent_header(reference.scores())?, values))
        .transpose()
        .map_err(explain)?;
    let start = Instant::now();
    let mut t = Transfer {
        codec,
        ..Default::default()
    };
    let replies = match endpoint {
        None => local(m, x, dy.as_ref(), grant.as_ref(), &mut t)?,
        Some(path) => subprocess(path, route, m, x, dy.as_ref(), &mut t)?,
    };
    let elapsed = start.elapsed().as_nanos() as u64;
    let tolerance = Tolerance::for_dtype(m.precision);
    let forward_error = tolerance
        .check(replies.scores.values(), reference.scores().values())
        .map_err(explain)?;
    let mut result = json!({
        "transport":if endpoint.is_some(){"childProcess"}else{"inProcess"},
        "plainPayloadBytes":t.uncompressed,"savedBytes":t.uncompressed-t.traffic.payload_bytes,
        "latencyNs":elapsed,"traffic":t.traffic,"totalBytes":t.traffic.total(),"packets":t.packets,
        "buffers":{"largestPacketBytes":t.largest_buffer,"inputNumericBytes":x.buffer_bytes(),
            "fullTapeBytes":reference.tape_bytes(),"reusedTapeBytes":reuse.tape_bytes()},
        "dtype":m.precision,"modelId":m.identity().map_err(explain)?,"choiceScope":m.choice_scope,
        "draw":x.header().draw,"mask":x.header().mask,"keys":x.header().axes[0],
        "scores":replies.scores.values(),"route":reuse.route(),
        "fullEvaluations":reference.evaluated(),"evaluations":reuse.evaluated(),
        "tolerance":tolerance,"maxAbsoluteError":forward_error,
        "backward":null,"assertionsAdded":0,
    });
    if let (Some(g), Some(incoming), Some([dx, dw])) = (grant, dy, replies.gradients) {
        let full = reference.backward(&incoming, &g).map_err(explain)?;
        let compressed = reuse.backward(&incoming, &g).map_err(explain)?;
        let fx = tolerance
            .check(dx.values(), full.features.values())
            .map_err(explain)?;
        let fw = tolerance
            .check(dw.values(), full.parameters.values())
            .map_err(explain)?;
        result["backward"] = json!({"featureRows":dx.rows().collect::<Vec<_>>(),
            "parameters":dw.values(),"parameterKeys":dw.header().axes[1],"pooled":compressed.pooled,
            "maxFeatureError":fx,"maxParameterError":fw});
        result["maxAbsoluteError"] = json!(forward_error.max(fx).max(fw));
    }
    Ok(result)
}
