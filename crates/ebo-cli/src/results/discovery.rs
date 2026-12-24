//! Show the decision and a small witness. The complete certificates and
//! policy tables are available through run --json.
use super::{Json, Render};
use std::fmt::Write;

fn label(x: &Json) -> &str {
    x.as_str().unwrap_or("?")
}

fn items(x: &Json) -> &[Json] {
    x.as_array().map_or(&[], Vec::as_slice)
}

fn count(n: &Json, singular: &str) -> String {
    let plural = if n == 1 { "" } else { "s" };
    format!("{n} {singular}{plural}")
}

fn query(text: &mut String, name: &str, report: &Json) {
    let learning = &report["learning"];
    let unresolved = items(&learning["unresolved"]).len();
    writeln!(
        text,
        "{name} · {} · {} · {}",
        count(&Json::from(items(&report["bits"]).len()), "assertion"),
        count(&Json::from(items(&learning["questions"]).len()), "question"),
        label(&learning["status"])
    )
    .unwrap();
    writeln!(
        text,
        "  candidate matches {}/{} · {unresolved} unresolved",
        learning["candidateCorrect"], report["worlds"]
    )
    .unwrap();
    if unresolved != 0 {
        writeln!(text, "  fallback · {}", label(&learning["fallback"])).unwrap();
    }
    let reuse = &report["reuse"];
    if reuse["preservesWitnesses"] == false {
        writeln!(
            text,
            "  self-join keeps membership · witnesses {} → {} at mask {}",
            reuse["one"], reuse["two"], reuse["mask"]
        )
        .unwrap();
    }
    let halves = &report["independentHalves"];
    if let Some(relu) = halves["clippedRelu"].as_str() {
        writeln!(
            text,
            "  independent fair bits · probability {} · clipped ReLU {relu}",
            label(&halves["exact"])
        )
        .unwrap();
    }
    for policy in items(&report["policies"]) {
        write!(
            text,
            "  round limit {} · {} · ",
            policy["rounds"],
            label(&policy["status"])
        )
        .unwrap();
        match policy["status"].as_str() {
            Some("verified") => writeln!(
                text,
                "expected reads {} · worst case {}",
                label(&policy["expectedReads"]),
                policy["worst"]
            ),
            Some("impossible") => writeln!(
                text,
                "indistinguishable masks {} give {}",
                policy["indistinguishable"], policy["answers"]
            ),
            _ => writeln!(
                text,
                "{} · {}",
                label(&policy["reason"]),
                label(&policy["fallback"])
            ),
        }
        .unwrap();
    }
}

impl Render<'_> {
    pub(super) fn discovery(&self, text: &mut String, name: &str, r: &Json) {
        let domain = label(&r["domain"]);
        if r["status"] == "residual" && r["unit"].is_string() {
            writeln!(
                text,
                "{name} · {domain} · residual · {} limited to {}",
                label(&r["unit"]),
                r["limit"]
            )
            .unwrap();
            writeln!(text, "  fallback · {}", label(&r["fallback"])).unwrap();
            return;
        }
        let status = label(&r["status"]);
        match domain {
            "poolExecution" => writeln!(
                text,
                "{name} · {status} · {} pools · mean {}",
                r["pools"],
                label(&r["answer"])
            )
            .unwrap(),
            "representation" => {
                writeln!(
                    text,
                    "{name} · {} · {} observations → {} states · {} · {} bits max",
                    label(&r["edits"]),
                    r["initialStates"],
                    r["states"],
                    label(&r["strategy"]),
                    r["width"]
                )
                .unwrap();
                writeln!(
                    text,
                    "  {} bytes for the program and {} packed records at worst",
                    r["costBytes"], r["copies"]
                )
                .unwrap();
            }
            "index" => writeln!(
                text,
                "{name} · {} · {}{}",
                label(&r["strategy"]),
                self.page.flat(self.data(&r["answer"])),
                if r["corrected"] == true {
                    " · corrected prediction"
                } else {
                    ""
                }
            )
            .unwrap(),
            "packed" => writeln!(
                text,
                "{name} · {status} · {} records · {} of payload",
                r["records"],
                count(&r["bytes"], "byte")
            )
            .unwrap(),
            "deployment"=>writeln!(text,"{name} · {status} · {} placements tested · assigned {} · total modeled cost {} · optimal {}",r["tested"],r["assignments"],r["totalCost"],r["optimal"]).unwrap(),
            "preview"=>writeln!(text,"{name} · {} · {} · {} deliveries · cost {}",label(&r["result"]["status"]),self.page.flat(self.data(&r["result"]["answer"])),items(&r["progress"]["events"]).len(),r["cost"]).unwrap(),
            "execution" => {
                writeln!(
                    text,
                    "{name} · {} · {status} · {} worlds · {} answers",
                    label(&r["observe"]),
                    r["worlds"],
                    items(&r["classes"]).len()
                )
                .unwrap();
                let p = &r["policy"];
                if status == "verified" {
                    writeln!(
                        text,
                        "  {} rounds · expected reads {} · worst {}",
                        p["rounds"],
                        label(&p["expectedReads"]),
                        p["worst"]
                    )
                    .unwrap();
                } else if status == "impossible" {
                    writeln!(
                        text,
                        "  indistinguishable masks {} · permitted reads {}",
                        p["indistinguishable"], p["allowed"]
                    )
                    .unwrap();
                } else {
                    writeln!(text, "  {} · reference required", label(&p["reason"])).unwrap();
                }
            }
            "executionResult" => {
                writeln!(
                    text,
                    "{name} · {status} · {} reads · {} rounds · {}",
                    r["reads"],
                    items(&r["receipts"]).len(),
                    self.page.flat(self.data(&r["answer"]))
                )
                .unwrap();
                if let Some(reason) = r["reason"].as_str() {
                    writeln!(text, "  {reason}").unwrap();
                }
            }
            "count" => {
                writeln!(
                    text,
                    "{name} · {} / {} · {status} · {} · {} · {}",
                    label(&r["profile"]),
                    label(&r["policy"]),
                    count(&r["states"], "state"),
                    count(&r["bits"], "bit"),
                    count(&r["dimensions"], "linear coordinate")
                )
                .unwrap();
            }
            "distinguish" if r["equivalent"] == true => {
                writeln!(text, "{name} · equivalent under the declared edits").unwrap();
            }
            "distinguish" => {
                let edits = items(&r["edits"]);
                write!(text, "{name} · ").unwrap();
                if edits.is_empty() {
                    text.push_str("already distinct");
                }
                for (index, edit) in edits.iter().enumerate() {
                    if index > 0 {
                        text.push_str(" → ");
                    }
                    if let Some(triple) = edit[1].as_array() {
                        let terms = triple.iter().map(label).collect::<Vec<_>>().join(" ");
                        write!(text, "{} {terms}", label(&edit[0])).unwrap();
                    } else {
                        write!(text, "{} {}", label(&edit[0]), self.short(label(&edit[1])))
                            .unwrap();
                    }
                }
                writeln!(text, " → {}", self.page.flat(self.data(&r["answers"]))).unwrap();
            }
            "query" => query(text, name, r),
            "shared choice" => {
                writeln!(
                    text,
                    "{name} · shared choice · {status} · {} · {} → {} linear coordinates",
                    count(&r["calls"], "call"),
                    r["singleDimensions"],
                    r["dimensions"]
                )
                .unwrap();
                if let Some(delta) = r["collision"]["delta"].as_str() {
                    writeln!(
                        text,
                        "  equal one-call marginals · output probability delta {delta}"
                    )
                    .unwrap();
                }
            }
            "weighted pool" => {
                let p = &r["plan"];
                writeln!(
                    text,
                    "{name} · {status} · exact forward mean · {} extra scalar",
                    p["extraScalars"]
                )
                .unwrap();
                writeln!(
                    text,
                    "  x = {} · y = {} · add both coordinates · decode {}",
                    label(&p["encoder"][0]),
                    label(&p["encoder"][1]),
                    label(&p["decoder"])
                )
                .unwrap();
                writeln!(
                    text,
                    "  p and q append a unit-weight token of value 0 or 1 respectively"
                )
                .unwrap();
                writeln!(
                    text,
                    "  equal local means can merge to {}",
                    self.page.flat(self.data(&r["meanOnlyCollision"]["merged"]))
                )
                .unwrap();
            }
            "top two" => {
                let s = &r["shortcut"];
                writeln!(
                    text,
                    "{name} · score-only shortcut {} · merged means {}",
                    label(&s["status"]),
                    self.page.flat(self.data(&s["merged"]))
                )
                .unwrap();
                let bytes = &r["audit"]["payloadBytes"];
                writeln!(
                    text,
                    "  {status} · {} partitions · modeled bytes {} in one round, {} in two",
                    r["audit"]["partitions"], bytes["oneRound"], bytes["twoRounds"]
                )
                .unwrap();
            }
            "cut" => {
                writeln!(
                    text,
                    "{name} · drop both {status} · can drop left {} · can drop right {}",
                    r["canDropLeft"], r["canDropRight"]
                )
                .unwrap();
            }
            "retry" => {
                let outcomes = items(&r["histories"])
                    .iter()
                    .map(|h| &h["afterRetryAndDrain"])
                    .collect::<Vec<_>>();
                writeln!(
                    text,
                    "{name} · single increment {status} · final counts {}",
                    self.page.flat(self.data(&serde_json::json!(outcomes)))
                )
                .unwrap();
            }
            _ => self.page.line(text, &format!("{name} = "), self.data(r)),
        }
    }
}
