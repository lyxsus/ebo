//! Mutual simple entailment of selected RDF graphs. A blank in the query
//! must be mapped consistently, but two blanks may map to the same term.
use crate::{Ground, reason::Fault, view::View};
use std::collections::HashMap;

pub(crate) fn equivalent(a: &View, b: &View) -> Result<bool, Fault> {
    if a.facts()
        .chain(b.facts())
        .any(|f| f.triple[2].text().starts_with("<<"))
    {
        return Err(Fault::new(
            "I003",
            "simpleEntailment currently requires RDF 1.1 graphs",
        ));
    }
    Ok(entails(a, b)? && entails(b, a)?)
}

fn blank(term: &Ground) -> bool {
    term.text().starts_with("_:")
}

fn entails(data: &View, query: &View) -> Result<bool, Fault> {
    let mut budget = 1usize << 20;
    let mut choices = Vec::new();
    for f in query.facts() {
        let [s, p, o] = &f.triple;
        let mut edges = data.edges((!blank(s)).then_some(s), p.text(), (!blank(o)).then_some(o));
        if !blank(s) && !blank(o) {
            if edges.next().is_none() {
                return Ok(false);
            }
            continue;
        }
        let mut options = Vec::new();
        for (i, _) in edges {
            budget = budget.checked_sub(1).ok_or_else(limit)?;
            options.push(i);
        }
        if options.is_empty() {
            return Ok(false);
        }
        choices.push((s, o, options));
    }
    choices.sort_by_key(|(_, _, rows)| rows.len());
    let mut assignment = HashMap::new();
    let mut trail: Vec<&Ground> = Vec::new();
    let mut frames = vec![(0usize, 0usize); choices.len()];
    let mut at = 0;
    while at < choices.len() {
        let (s, o, options) = &choices[at];
        let (next, mark) = &mut frames[at];
        while trail.len() > *mark {
            assignment.remove(trail.pop().unwrap());
        }
        let Some(&id) = options.get(*next) else {
            if at == 0 {
                return Ok(false);
            }
            at -= 1;
            continue;
        };
        *next += 1;
        budget = budget.checked_sub(1).ok_or_else(limit)?;
        let [a, _, b] = &data.fact(id).triple;
        if [(*s, a), (*o, b)].into_iter().all(|(key, val)| {
            if !blank(key) {
                return key == val;
            }
            let existing = assignment.entry(key).or_insert_with(|| {
                trail.push(key);
                val
            });
            *existing == val
        }) {
            at += 1;
            if at < frames.len() {
                frames[at] = (0, trail.len())
            }
        }
    }
    Ok(true)
}
fn limit() -> Fault {
    Fault::new("I002", "simple entailment search budget exceeded")
}
