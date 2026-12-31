"use strict";
// Offline integration check. Use the shipped Ebobo reducers and Eboscope
// patch functions. No browser, persistent store, server, or refresh timer.
const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const vm = require("node:vm");

const [ebo, ebobo, eboscope, bridge] = process.argv.slice(2);
if (!bridge) throw Error("Usage: node scripts/check_reactive.cjs EBO_CLI EBOBO_ROOT EBOSCOPE_ROOT SUBSCRIPTION_BINARY");
function run(file, args, input) {
    return execFileSync(file, args, { input, encoding: "utf8", timeout: 30000 });
}
function apply(program, name, arg) {
    const file = join(ebobo, "src", "ebobo", program + ".ebo");
    return JSON.parse(run(ebo, ["--memory-limit", "256M", "apply", file, name, JSON.stringify([arg])]));
}

const ns = "urn:ebo:async-projection:";
const stage = ns + "stage";
const iri = task => ns + "node:task:" + task;
const initial = ["t1", "t2"].map(task => apply("async-loop", "init",
    { task, scope: "fixture", policy: "fixed", freeze: "v1" }));
const { task, scope, policy, freeze, version, skillVersion } = initial[0];
const event = { task, scope, policy, freeze, version, skillVersion,
    id: "input1", kind: "observe", evidence: "fixture1", candidate: "", receipt: "", passed: false };
const gate = state => apply("async-loop", "gate", { state, event });
const accepted = gate(initial[0]);
assert.equal(accepted.accepted, true);
assert.equal(accepted.state.stage, "hypothesize");
const duplicate = gate(accepted.state);
assert.equal(duplicate.accepted, false);
assert.equal(duplicate.reason, "duplicate");
assert.deepEqual(duplicate.state, accepted.state);

// The projection is authoritative. Expose only task stages to this subscription.
function snapshot(states, revision) {
    const graph = apply("async-loop-rdf", "projectStateGraph", { states, registry: { revision: 0, entries: [] } });
    const rows = graph.triples.filter(t => t.predicate === stage);
    assert.equal(rows.length, states.length);
    const data = rows.map(t => {
        assert.equal(t.subjectKind, "iri");
        assert.equal(t.objectKind, "literal");
        assert.equal(t.datatype, "http://www.w3.org/2001/XMLSchema#string");
        assert.ok(states.some(s => iri(s.task) === t.subject && s.stage === t.object));
        return `<${t.subject}> <${stage}> ${JSON.stringify(t.object)} .\n`;
    }).join("");
    return JSON.stringify({ revision, data });
}
const input = [snapshot(initial, 0), snapshot([accepted.state, initial[1]], 1)].join("\n") + "\n";
const batches = run(bridge, [], input).trim().split("\n").map(line => JSON.parse(line));
assert.deepEqual(batches.map(b => b.revision), [0, 1]);
assert.deepEqual(batches[0].added.slice().sort(), initial.map(s => [iri(s.task), s.stage]));
assert.deepEqual(batches[0].removed, []);
assert.deepEqual(batches[1].removed, [[iri("t1"), "observe"]]);
assert.deepEqual(batches[1].added, [[iri("t1"), "hypothesize"]]);

// Minimal DOM surface for an in-place update. A rebuild or unexpected row
// insertion/removal fails because those operations are deliberately absent.
const patch = { window: { addEventListener() {} } };
const source = join(eboscope, "host/projection/rows.js");
vm.runInNewContext(readFileSync(source, "utf8"), patch, { filename: source });
function render(rows) {
    const node = (about, children) => ({ children, getAttribute: name => name === "about" ? about : null });
    return { children: Array.from(rows).sort().map(([id, value]) => {
        const span = { ...node(id + "#stage", []), textContent: value };
        const cell = { ...node(id + "#stage", []),
            querySelector: name => { assert.equal(name, "span"); return span; },
            querySelectorAll: name => { assert.equal(name, "meta"); return []; } };
        return node(id, [cell]);
    }) };
}
const current = new Map(batches[0].added);
const body = render(current);
const [first, second] = body.children;
const cell = first.children[0], unchanged = second.children[0];
for (const [id, value] of batches[1].removed) {
    assert.equal(current.get(id), value);
    current.delete(id);
}
for (const [id, value] of batches[1].added) {
    assert.ok(!current.has(id));
    current.set(id, value);
}
patch.keyedRows(body, render(current));
assert.equal(body.children[0], first);
assert.equal(body.children[1], second);
assert.equal(first.children[0], cell);
assert.equal(second.children[0], unchanged);
assert.equal(cell.querySelector("span").textContent, accepted.state.stage);
assert.equal(unchanged.querySelector("span").textContent, "observe");
console.log("Ebobo → subscription → Eboscope: one stage changed, duplicate refused, both row and cell identities retained.");
