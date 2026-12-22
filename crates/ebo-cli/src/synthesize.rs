//! Bounded behavioral synthesis for complete finite Moore machines.
use crate::app::{Result, call, link};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
type Table = Vec<Vec<usize>>;
#[derive(Clone)]
enum Gate {
    Bit(usize),
    Const(bool),
    Op(char, u16, u16),
}
fn gates() -> BTreeMap<u16, (usize, Gate)> {
    let mut best = BTreeMap::new();
    for i in 0..4 {
        let f = (0..16).fold(0u16, |f, x| f | (((x >> i) & 1) as u16) << x);
        best.insert(f, (0, Gate::Bit(i)));
    }
    best.insert(0, (0, Gate::Const(false)));
    best.insert(u16::MAX, (0, Gate::Const(true)));
    let mut layers = vec![best.keys().copied().collect::<Vec<_>>()];
    for cost in 1..=4 {
        let mut layer = vec![];
        for i in 0..cost {
            for &a in &layers[i] {
                for &b in &layers[cost - i - 1] {
                    for (f, op) in [(a & b, '&'), (a | b, '|'), (a ^ b, '^')] {
                        if let std::collections::btree_map::Entry::Vacant(slot) = best.entry(f) {
                            slot.insert((cost, Gate::Op(op, a, b)));
                            layer.push(f)
                        }
                    }
                }
            }
        }
        layers.push(layer)
    }
    best
}
struct Circuit {
    state: Vec<usize>,
    op: Vec<usize>,
    outputs: [u16; 3],
    cost: usize,
    gates: BTreeMap<u16, (usize, Gate)>,
}
impl Circuit {
    fn eval(&self, f: u16, x: usize) -> bool {
        match self.gates[&f].1 {
            Gate::Const(c) => c,
            Gate::Bit(i) => x >> i & 1 == 1,
            Gate::Op(op, l, r) => {
                let a = self.eval(l, x);
                let b = self.eval(r, x);
                match op {
                    '&' => a & b,
                    '|' => a | b,
                    _ => a ^ b,
                }
            }
        }
    }
    fn render(&self, f: u16) -> String {
        match self.gates[&f].1 {
            Gate::Const(c) => c.to_string(),
            Gate::Bit(i) => ["s0", "s1", "a0", "a1"][i].into(),
            Gate::Op(op, l, r) => format!("({} {op} {})", self.render(l), self.render(r)),
        }
    }
    fn execute(&self, s: usize, a: usize) -> (usize, bool) {
        let x = self.state[s] | self.op[a] << 2;
        let [lo, hi, y] = self.outputs.map(|f| self.eval(f, x));
        let next = usize::from(lo) + 2 * usize::from(hi);
        (self.state.iter().position(|&v| v == next).unwrap(), y)
    }
}
fn circuit(t: &Table, y: &[bool]) -> Option<Circuit> {
    if t.len() != 4 || y.len() != 4 {
        return None;
    }
    let gates = gates();
    let perms: Vec<_> = (0usize..256)
        .map(|x| (0..4).map(|i| (x >> (2 * i)) & 3usize).collect::<Vec<_>>())
        .filter(|p| p.iter().collect::<BTreeSet<_>>().len() == 4)
        .collect();
    let mut best = None;
    for state in &perms {
        for op in &perms {
            let mut f = [0u16; 3];
            for s in 0..4 {
                for a in 0..4 {
                    let row = state[s] | op[a] << 2;
                    let bits = state[t[a][s]] | usize::from(y[s]) << 2;
                    for (i, slot) in f.iter_mut().enumerate() {
                        *slot |= (((bits >> i) & 1) as u16) << row
                    }
                }
            }
            if let Some(cost) = f
                .iter()
                .map(|v| gates.get(v).map(|p| p.0))
                .sum::<Option<usize>>()
                && best.as_ref().is_none_or(|(old, _, _, _)| cost < *old)
            {
                best = Some((cost, state.clone(), op.clone(), f))
            }
        }
    }
    best.map(|(cost, state, op, outputs)| Circuit {
        cost,
        state,
        op,
        outputs,
        gates,
    })
}
fn ids(p: &ebo_modules::Program, name: &str) -> Result<Vec<String>> {
    let values: Vec<String> =
        serde_json::from_value(call(p, name, vec![])?).map_err(|e| e.to_string())?;
    if values.is_empty()
        || values.len() > 16
        || values.iter().collect::<BTreeSet<_>>().len() != values.len()
        || values
            .iter()
            .any(|s| oxrdf::NamedNode::new(s.as_str()).is_err())
    {
        return Err("expected 1..16 distinct IRIs per axis".into());
    }
    Ok(values)
}
fn classes(t: &Table, y: &[bool]) -> Vec<usize> {
    let mut part = vec![0; y.len()];
    loop {
        let mut codes = BTreeMap::new();
        let next = (0..y.len())
            .map(|s| {
                let key = (y[s], t.iter().map(|a| part[a[s]]).collect::<Vec<_>>());
                let index = codes.len();
                *codes.entry(key).or_insert(index)
            })
            .collect::<Vec<_>>();
        if next == part {
            return part;
        }
        part = next
    }
}
fn compose(a: &[usize], b: &[usize]) -> Vec<usize> {
    a.iter().map(|&i| b[i]).collect()
}
fn messages(t: &Table, n: usize) -> Value {
    let mut all = vec![(0..n).collect::<Vec<_>>()];
    let mut index = BTreeMap::from([(all[0].clone(), 0)]);
    let mut next = vec![];
    let mut i = 0;
    while i < all.len() {
        let mut row = vec![];
        for op in t {
            let f = compose(&all[i], op);
            if !index.contains_key(&f) {
                if all.len() == 4096 {
                    return json!({"status":"budget","lowerBound":4097});
                }
                index.insert(f.clone(), all.len());
                all.push(f.clone());
            }
            row.push(index[&f])
        }
        next.push(row);
        i += 1;
    }
    json!({"status":"verified","symbols":all.len(),"bits":usize::BITS-(all.len()-1).leading_zeros(),"decode":all,"append":next})
}
pub fn run(args: Vec<String>) -> Result<bool> {
    let [file, device, rest @ ..] = args.as_slice() else {
        return Err("synthesize FILE DEVICE [JSON_ACTION_IRIS]".into());
    };
    let p = link(file)?;
    let actions = ids(&p, "actions")?;
    let (states, y, table, evidence, rest) = if let [flag, b, tail @ ..] = rest
        && flag == "--learn"
    {
        let (s, y, t, e) =
            crate::learning::learn(&p, actions.len(), b.parse().map_err(|_| "invalid bound")?)?;
        (s, y, t, e, tail)
    } else {
        let states = ids(&p, "states")?;
        let n = states.len();
        let mut y = vec![];
        let mut table = vec![vec![]; actions.len()];
        for s in 0..n {
            y.push(
                call(&p, "observe", vec![json!(s)])?
                    .as_bool()
                    .ok_or("expected Boolean observation")?,
            );
            for (a, t) in table.iter_mut().enumerate() {
                let j = call(&p, "transition", vec![json!(s), json!(a)])?
                    .as_u64()
                    .filter(|&v| v < n as u64)
                    .ok_or("transition outside carrier")?;
                t.push(j as usize);
            }
        }
        (states, y, table, Value::Null, rest)
    };
    let n = states.len();
    let part = classes(&table, &y);
    let k = part.iter().max().unwrap() + 1;
    let mut outputs = vec![false; k];
    let mut t = vec![vec![0; k]; actions.len()];
    for (s, &c) in part.iter().enumerate() {
        outputs[c] = y[s];
        for (a, row) in t.iter_mut().enumerate() {
            row[c] = part[table[a][s]]
        }
    }
    let left = table
        .iter()
        .flatten()
        .flat_map(|&j| (0..n).map(move |i| u32::from(i == j)))
        .collect::<Vec<_>>();
    let right = part
        .iter()
        .flat_map(|&c| (0..k).map(move |i| u32::from(i == c)))
        .collect::<Vec<_>>();
    let projected = crate::accelerate::checked_counts(device, &left, &right, n)?;
    let circuit = circuit(&t, &outputs);
    for (s, &c) in part.iter().enumerate() {
        for (a, row) in t.iter().enumerate() {
            let result = circuit
                .as_ref()
                .map_or((row[c], outputs[c]), |machine| machine.execute(c, a));
            if result != (part[table[a][s]], y[s]) || projected[(a * n + s) * k + result.0] != 1 {
                return Err(format!("counterexample state {s} action {a}"));
            }
        }
    }
    let code = match &circuit {
        Some(m) => {
            json!({"gates":m.cost,"states":m.state,"instructions":m.op,"expressions":m.outputs.map(|f|m.render(f)),"encodings":576})
        }
        None => {
            json!({"fallback":"table","reason":if k==4&&t.len()==4{"gate budget"}else{"requires four classes and four actions"}})
        }
    };
    let mut commute = vec![];
    for a in 0..actions.len() {
        for b in 0..a {
            if compose(&t[a], &t[b]) == compose(&t[b], &t[a]) {
                commute.push([b, a])
            }
        }
    }
    if rest == ["--rdf"] {
        use std::fmt::Write;
        let mut rdf = String::from(":: = <urn:ebo:controller/>.\n");
        let source = oxrdf::Literal::new_simple_literal(p.module(0).digest.clone());
        writeln!(
            rdf,
            "_:machine: Machine {{ digest {source}; initial <{}>; classes {k}; checked {} }}.",
            states[0],
            actions.len() * n
        )
        .unwrap();
        for (s, iri) in states.iter().enumerate() {
            writeln!(
                rdf,
                "<{iri}>: State {{ partition {}; visible {} }}.",
                part[s], y[s]
            )
            .unwrap();
            for (a, op) in actions.iter().enumerate() {
                writeln!(
                    rdf,
                    "_:t{s}x{a}: Transition {{ ::from <{iri}>; ::action <{op}>; ::to <{}> }}.",
                    states[table[a][s]]
                )
                .unwrap();
            }
        }
        if let Some(m) = circuit {
            for (a, key) in actions.iter().enumerate() {
                writeln!(rdf, "<{key}> opcode {}.", m.op[a]).unwrap();
            }
            for (s, key) in states.iter().enumerate() {
                writeln!(rdf, "<{key}> encoding {}.", m.state[part[s]]).unwrap();
            }
            for (i, f) in m.outputs.iter().enumerate() {
                writeln!(
                    rdf,
                    "_:out{i}: Output {{ bit {i}; expression {} }}.",
                    oxrdf::Literal::new_simple_literal(m.render(*f))
                )
                .unwrap();
            }
        }
        crate::db::parse(&rdf).map_err(|e| e.to_string())?;
        print!("{rdf}");
        return Ok(true);
    }
    let word: Vec<String> = match rest {
        [] => vec![],
        [x] => serde_json::from_str(x).map_err(|e| e.to_string())?,
        _ => return Err("expected one action list".into()),
    };
    let mut state = part[0];
    let mut trace = vec![outputs[state]];
    let mut ops = vec![];
    for key in word {
        let a = actions
            .iter()
            .position(|k| *k == key)
            .ok_or("unknown action")?;
        ops.push(a);
        state = circuit
            .as_ref()
            .map_or(t[a][state], |m| m.execute(state, a).0);
        trace.push(outputs[state])
    }
    println!(
        "{}",
        json!({"schedules":{"final":schedule(&t,&outputs,&ops,false)?,"indexed":schedule(&t,&outputs,&ops,true)?},"bank":bank(&t,k),"inverse":inverse_labels(&t,k),"learning":evidence,"states":states,"actions":actions,"classes":part,"outputs":outputs,"machine":t,"device":device,"verifiedTransitions":actions.len()*n,"circuit":code,"finalStateCommutes":commute,"messages":messages(&t,k),"trace":trace})
    );
    Ok(true)
}

fn bank(t: &Table, n: usize) -> Value {
    if t.len() > 8 {
        return json!({"status":"budget"});
    }
    let mut masks = (0..1usize << t.len()).collect::<Vec<_>>();
    masks.sort_by_key(|x| x.count_ones());
    for mask in masks {
        let id = (0..n).collect::<Vec<_>>();
        let mut seen = BTreeMap::from([(id.clone(), Vec::<usize>::new())]);
        let mut q = std::collections::VecDeque::from([id]);
        while let Some(x) = q.pop_front() {
            for (a, op) in t.iter().enumerate() {
                if mask >> a & 1 == 0 {
                    continue;
                }
                let y = compose(&x, op);
                if !seen.contains_key(&y) {
                    if seen.len() == 4096 {
                        return json!({"status":"budget"});
                    }
                    let mut w = seen[&x].clone();
                    w.push(a);
                    seen.insert(y.clone(), w);
                    q.push_back(y);
                }
            }
            if t.iter().all(|v| seen.contains_key(v)) {
                let words = t.iter().map(|v| &seen[v]).collect::<Vec<_>>();
                return json!({"status":"verified","mask":mask,"words":words});
            }
        }
    }
    json!({"status":"budget"})
}

fn schedule(t: &Table, y: &[bool], word: &[usize], trace: bool) -> Result<Vec<Vec<usize>>> {
    let mut stages: Vec<Vec<usize>> = vec![];
    let mut last = vec![0; t.len()];
    for (i, &a) in word.iter().enumerate() {
        let stage = last
            .iter()
            .enumerate()
            .filter(|&(b, _)| {
                (0..y.len()).any(|s| {
                    let x = t[a][s];
                    let z = t[b][s];
                    t[b][x] != t[a][z] || trace && (y[x] != y[t[a][z]] || y[z] != y[t[b][x]])
                })
            })
            .map(|(_, l)| *l)
            .max()
            .unwrap_or(0);
        if stages.len() == stage {
            stages.push(vec![])
        }
        stages[stage].push(i);
        last[a] = last[a].max(stage + 1);
    }
    for s in 0..y.len() {
        let replay = |order: Vec<usize>| {
            let mut state = s;
            let mut values = vec![false; word.len()];
            for i in order {
                state = t[word[i]][state];
                if trace {
                    values[i] = y[state]
                }
            }
            (state, values)
        };
        if replay((0..word.len()).collect()) != replay(stages.iter().flatten().copied().collect()) {
            return Err("schedule replay mismatch".into());
        }
    }
    Ok(stages)
}

fn inverse_labels(t: &Table, n: usize) -> Value {
    let mut peak = 0;
    let mut tags = vec![];
    for op in t {
        let mut counts = vec![0usize; n];
        let mut row = vec![];
        for &v in op {
            row.push(counts[v]);
            counts[v] += 1;
            peak = peak.max(counts[v]);
        }
        tags.push(row)
    }
    json!({"predecessorTags":tags,"bits":usize::BITS-(peak-1).leading_zeros()})
}
