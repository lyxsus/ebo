use super::{key, trace};
use rdfx_runtime::tensor::{Algebra, Axis, Relation};
use serde_json::{Value as Json, json};
use std::fmt::Write;
pub(super) fn axis(a: &Axis) -> Json {
    json!({"kind":"axis","keys":key(a.keys()),"space":a.space(),"snapshot":a.snapshot()})
}
fn weight(t: &Relation, n: u64) -> Json {
    if t.algebra() == Algebra::Boolean {
        json!(n != 0)
    } else {
        json!(n)
    }
}

pub(super) fn relation(t: &Relation) -> Json {
    let (m, n) = t.dimensions();
    let mut axes = vec![axis(t.rows())];
    if let Some(cols) = t.columns() {
        axes.push(axis(cols));
    }
    let mut out = json!({"kind":"relation","algebra":format!("{:?}",t.algebra()),"missing":weight(t,0),
        "axes":axes,"nonzero":t.entries().len(),"device":"cpu","arithmetic":"exact",
        "plans":t.plan().iter().map(|p|json!({"kernel":format!("{:?}",p.kernel),"legal":p.refused.is_none(),
            "law":p.law,"refusal":p.refused,"selected":p.selected,"estimatedWork":p.work,
            "layoutBytes":p.layout_bytes,"transferBytes":p.transfer_bytes,"measuredNs":p.measured_ns})).collect::<Vec<_>>()});
    if m.saturating_mul(n.max(1)) <= 65536 {
        out["entries"] = Json::Array(
            (0..m)
                .map(|i| {
                    if t.columns().is_none() {
                        weight(t, t.get(i, 0).unwrap())
                    } else {
                        Json::Array((0..n).map(|j| weight(t, t.get(i, j).unwrap())).collect())
                    }
                })
                .collect(),
        );
    } else {
        out["coordinates"] = Json::Array(
            t.entries()
                .iter()
                .map(|(&(i, j), &v)| {
                    if t.columns().is_none() {
                        json!([i, weight(t, v)])
                    } else {
                        json!([i, j, weight(t, v)])
                    }
                })
                .collect(),
        );
    }
    if t.algebra() == Algebra::Provenance {
        out["paths"]=Json::Array(t.paths().iter().map(|(&(i,j),paths)|json!({"row":i,"column":j,"witnesses":paths.iter().map(|p|json!({"via":p.via.text(),"left":trace(&p.left),"right":trace(&p.right)})).collect::<Vec<_>>()})).collect());
    }
    out
}
pub(super) fn describe(text: &mut String, name: &str, t: &Relation) {
    let (m, n) = t.dimensions();
    write!(
        text,
        "{name} · {:?} {m}×{n} · {} nonzero",
        t.algebra(),
        t.entries().len()
    )
    .unwrap();
    if let Some(chosen) = t.plan().iter().find(|p| p.selected) {
        write!(text, " · {:?} · {} work units", chosen.kernel, chosen.work).unwrap();
    }
    if m.saturating_mul(n.max(1)) <= 64 {
        write!(text, " · {}", relation(t)["entries"]).unwrap();
    }
    text.push('\n');
    for p in t.plan().iter().filter(|p| !p.measured_ns.is_empty()) {
        writeln!(
            text,
            "  {:?} · {} layout bytes · {:?} ns",
            p.kernel, p.layout_bytes, p.measured_ns
        )
        .unwrap();
    }
}
