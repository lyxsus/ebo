//! Untrusted compiler driver. RDFx selects types, instructions, immediates,
//! operands and output. Rust assembles the graph and submits the exact wire
//! bytes to the same verifier used by the standalone process.
use crate::{
    logic::Derivation,
    program::{Value, offline_call},
    self_host::library,
    syntax_graph::{NS, Syntax},
};
use rdfx_code::{Artifact, CODE, FORMAT, Instruction, Line, Op, Row, Sort};
use std::collections::BTreeMap;

pub const COMPILER: &str = include_str!("../../../examples/logic/compiler.rdfx");
type Result<T> = std::result::Result<T, String>;

pub fn compile(source: &str) -> Result<String> {
    let program = library("compiler.rdfx", COMPILER)?;
    let Value::String(wire) =
        offline_call(&program, "build", vec![Value::String(source.to_owned())])
            .map_err(|e| e.to_string())?
    else {
        return Err("compiler did not return an artifact".into());
    };
    rdfx_code::verify(source, wire.as_bytes())?;
    Ok(wire)
}

pub(crate) fn encode(tree: &Syntax, d: &Derivation) -> Result<String> {
    let artifact = assemble(tree, d)?;
    let mut wire = serde_json::to_string(&artifact).map_err(|e| e.to_string())?;
    wire.push('\n');
    Ok(wire)
}

fn assemble(tree: &Syntax, derivation: &Derivation) -> Result<Artifact> {
    let rows: Vec<Row> = derivation
        .rows()
        .map(|r| r.map(|n| n.as_str().to_owned()))
        .collect();
    let mut fields = BTreeMap::new();
    for [s, p, o] in &rows {
        if fields
            .insert((s.as_str(), p.as_str()), o.as_str())
            .is_some()
        {
            return Err(format!("ambiguous emitted field {s} {p}"));
        }
    }
    let nodes: BTreeMap<_, _> = tree
        .nodes()
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i as u32))
        .collect();
    let register = |id: &str| nodes.get(id).copied().ok_or("unknown emitted register");
    let mut instructions = Vec::new();
    for n in tree.nodes() {
        let field = |ns: &str, name: &str| {
            fields
                .get(&(n.id.as_str(), &format!("{ns}{name}")))
                .copied()
                .ok_or_else(|| format!("source byte {}: missing {name} evidence", n.span[0]))
        };
        if let Ok(error) = field(NS, "error") {
            return Err(format!(
                "source byte {}: {}",
                n.span[0],
                error.strip_prefix(NS).unwrap_or(error)
            ));
        }
        let sort = match field(NS, "type")?.strip_prefix(NS) {
            Some("Int") => Sort::Int,
            Some("Bool") => Sort::Bool,
            _ => return Err("unsupported emitted type".into()),
        };
        let arg = |name| Ok::<_, String>(register(field(CODE, name)?)?);
        let pair = || Ok::<_, String>([arg("arg0")?, arg("arg1")?]);
        let literal = |kind| {
            field(CODE, "immediate")?
                .strip_prefix(NS)
                .and_then(|s| s.strip_prefix(kind))
                .ok_or_else(|| "malformed immediate".to_string())
        };
        let op = match field(CODE, "op")?.strip_prefix(CODE) {
            Some("LoadInt") => {
                Op::LoadInt(literal("int:")?.parse().map_err(|_| "invalid integer")?)
            }
            Some("LoadBool") => {
                Op::LoadBool(literal("bool:")?.parse().map_err(|_| "invalid Boolean")?)
            }
            Some("Move") => Op::Move(arg("arg0")?),
            Some("Sum") => Op::Sum(pair()?),
            Some("Product") => Op::Product(pair()?),
            Some("Equal") => Op::Equal(pair()?),
            _ => return Err("unsupported emitted opcode".into()),
        };
        instructions.push(Instruction { sort, op });
    }
    let doc = format!("{NS}{}", tree.digest());
    let result = register(
        fields
            .get(&(doc.as_str(), &format!("{CODE}result")))
            .ok_or("missing emitted result")?,
    )?;
    let mut artifact = Artifact {
        format: FORMAT.into(),
        source: tree.digest().into(),
        policy: rdfx_code::policy_id(),
        result,
        instructions,
        proof: vec![],
    };
    let claims = artifact.claims(tree)?;
    artifact.proof = proof(&tree.rows(), &claims, &rows, derivation)?;
    Ok(artifact)
}

fn indices(rows: &[Row]) -> BTreeMap<&Row, u32> {
    rows.iter()
        .enumerate()
        .map(|(i, r)| (r, i as u32))
        .collect()
}

/// The graph store can choose its own iteration order. Translate its IDs
/// into the ABI's premise order before sending any proof across the boundary.
fn proof(facts: &[Row], claims: &[Row], rows: &[Row], d: &Derivation) -> Result<Vec<Line>> {
    let given = indices(facts);
    let goals = indices(claims);
    let mut ids = vec![];
    let mut proof = vec![];
    for (row, reason) in rows.iter().zip(d.firings()) {
        let id = match reason {
            None => *given.get(row).ok_or("compiler introduced an assumption")?,
            Some((rule, inputs)) => {
                let claim = *goals.get(row).ok_or("unexpected code conclusion")?;
                let inputs = inputs
                    .iter()
                    .map(|&i| ids.get(i).copied().ok_or("invalid proof order"))
                    .collect::<std::result::Result<_, _>>()?;
                let id = (facts.len() + proof.len()) as u32;
                proof.push(Line {
                    claim,
                    rule: rule as u32,
                    inputs,
                });
                id
            }
        };
        ids.push(id);
    }
    Ok(proof)
}
