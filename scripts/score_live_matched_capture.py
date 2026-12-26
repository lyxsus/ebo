"""Independent Events review of a single matched Rust owner and two relay captures."""
from collections import Counter
from pathlib import Path
import json
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from score_live_epoch_capture import (FROZEN, HEADER, NET, ROOT, attempt, check, checked,
                                      compact, digest, exchanges, parse, verify_path)
from score_live_negotiation import score

BASE = NET / "matched/evidence"
PIN = "9f9016284bbe5c3b3c4010dca09da14b1f1578a593f53596e04f97bf20e83552"
# Controller record start, paired lane exchange, source revision, output.
DELIVERIES = [(9, 2, 1, 7), (21, 4, 1, 7), (41, 6, 3, 7), (57, 8, 4, 11), (73, 10, 5, 7)]


def intake():
    raw = (BASE / "trace.json").read_bytes()
    check(digest(raw).hex() == PIN and (BASE / "trace.sha256").read_text().split()
          == [PIN, "trace.json"], "matched capture digest")
    doc = parse(raw)
    pins, host = doc["pins"], doc["host"]
    build = pins["build"]
    log = (BASE / "matchedlive.log").read_text().splitlines()
    check(log[0].split() == [doc["run"], PIN] and
          digest((BASE / "summary.json").read_bytes()).hex() == log[-1], "run binding")
    for guard, name in ((build["command"], "matchedcompile"),
                        (parse((BASE / "matchedlive.json").read_bytes()), "matchedlive")):
        check(guard["exit"] == 0 and guard["acquired"] and guard["released"] and
              guard["logSha"] == digest((BASE / (name + ".log")).read_bytes()).hex(), "guard")
    for root, entries in ((NET, pins["sources"]), (ROOT, build["frozen"])):
        for key, pin in entries.items():
            check(digest((root / key).read_bytes()).hex() == pin, "changed " + key)
    snap = (BASE / "matched-inputs.json").read_bytes()
    check(digest(snap).hex() == build["snapshot"] and
          parse(snap)["crates/ebo-runtime/src/program/live.rs"] ==
          build["frozen"]["crates/ebo-runtime/src/program/live.rs"], "owner snapshot")
    check(build["frozen"]["scripts/score_live_negotiation.py"] == FROZEN and
          pins["workerBuild"]["binary"] == doc["binary"] == build["worker"]
          and host["binary"] == build["owner"] and host["exit"] == 0 and host["stop"] == "stop",
          "runner identity")
    check(len({host["pid"]} | {w[k] for w in doc["workers"] for k in ("pid", "adapter")}) == 5
          and len({w["session"] for w in doc["workers"]}) == 2, "process separation")
    return raw


def decode(raw):
    doc = parse(raw)
    lanes, frames = exchanges(doc)
    rows = doc["records"]
    check(len(rows) == 93 and frames == 96 and len(lanes) == 2, "capture shape")
    last = 0
    for r in rows:
        check(r["ns"] > last, "record order")
        if r["kind"] == "host":
            answer = parse(bytes.fromhex(r["raw"]))
            check(compact(answer) == compact(r["result"]) and last < r["sentNs"] < r["ns"],
                  "raw owner response or timestamp")
            r["result"] = answer
        last = r["ns"]
    return doc, lanes, rows


def validate(raw):
    doc, lanes, rows = decode(raw)
    counts = Counter()
    for i, xs in enumerate(lanes):
        verify_path(i, xs, doc["binary"], counts)
        check(len(xs) == 14 and [x.op for x in xs[11:]] == ["CANCELLED", "REFUSED", "REFUSED"]
              and [x.cmd["op"] for x in xs[12:]] == ["COMMIT", "RESUME"]
              and all(x.reply["reason"] == "inactive" for x in xs[12:]), "late work")
        check(rows[18]["ns"] < xs[3].frames[0]["ns"] < xs[3].frames[-1]["ns"] < rows[19+i]["ns"]
              and rows[19+i]["wire"] == xs[2].event["reply"] and rows[19+i]["kind"] == "stale",
              "superseded reply")
        check(rows[84]["ns"] < xs[11].frames[0]["ns"] < xs[11].frames[-1]["ns"] < rows[85]["ns"]
              and rows[88+i]["ns"] < xs[12].frames[0]["ns"] < xs[13].frames[-1]["ns"]
              < rows[90]["sentNs"], "cancel and late challenge order")

    # Check all host observations against their raw records, and every local
    # settlement against the two independently reconstructed transport heads.
    native = total = 0
    occupied = False
    for i, r in enumerate(rows):
        kind = r["kind"]
        if kind == "host":
            obs = r["result"]
            check(obs["opening"] == ("initial" if i < 5 else "ordinary"), "wrong opening")
            if obs["before"] is not None:
                check(obs["sameBefore"] is True, "prior opaque ID mismatch")
            if obs["pending"] is not None:
                check(obs["sameAfter"] is True and obs["last"] == obs["pending"], "pending ID mismatch")
        if kind == "bytes":
            check(not occupied, "double buffer use")
            occupied = True
        elif kind == "release":
            check(occupied, "spurious release")
            occupied = False
        elif kind == "effect" and r["op"] == "applied":
            total += r["value"]
        elif kind == "nativeRelease":
            native += 1
        heads = [sum(x.op == "CONFIRMED" and x.frames[1]["ns"] < r["ns"] for x in xs)
                 for xs in lanes]
        check((r["heads"], r["acceptedHead"], r["total"]) == (heads, native, total)
              and r["occupied"] is occupied, f"record {i} ledger")

    contract = digest(b"ebonet/local-accumulator/i64/v1\0" + (NET / "delivery/source.ebo").read_bytes())
    for j, (start, event, rev, value) in enumerate(DELIVERIES):
        arrival, applied, free, ready = (rows[start + k] for k in (0, 3, 4, 7))
        check([r["kind"] for r in (arrival, applied, free, ready)] ==
              ["bytes", "effect", "release", "proposal"], "delivery boundaries")
        local = bytes.fromhex(arrival["wire"])
        epoch, revision, pos, number = attempt(local)
        check((epoch, revision, pos, number) == (1, rev, max(0, j-1), 2 if j == 1 else 1)
              and local[6:22].hex() == doc["workers"][1]["session"] and local[54:86] == contract
              and int.from_bytes(local[89:97], "big", signed=True) == value, "accumulator identity")
        check((applied["revision"], applied["value"], applied["position"], applied["attempt"]) ==
              (rev, value, pos, number) and applied["op"] == ("replayed" if j == 1 else "applied")
              and applied["localRequest"] == arrival["wire"] and
              (free["position"], free["attempt"]) == (pos, number), "effect or release")
        local_reply = checked(bytes.fromhex(ready["localReply"]), HEADER + b"\x02")
        check(len(local_reply) == 116 and local_reply[6:97] == local[6:97]
              and local_reply[97:108] == local[86:97] and int.from_bytes(local_reply[108:], "big") > 0,
              "receiver reply")
        boundary = rows[start-1]["ns"]
        for i, xs in enumerate(lanes):
            x = xs[event]
            check(boundary < x.frames[0]["ns"] < x.frames[-1]["ns"] < arrival["ns"]
                  and attempt(x.wire) == attempt(local) and x.wire.hex() ==
                  arrival["requests"][i] == applied["requests"][i]
                  and bytes.fromhex(x.event["body"]) == str(value).encode()
                  and x.event["reply"] == ready["replies"][i], "unbound relay")
            boundary = x.frames[-1]["ns"]

    for i, event, revision, value in ((32, 5, 1, 7), (52, 7, 3, 7), (68, 9, 4, 11)):
        r = rows[i]
        check(r["cmd"] == f"confirm {revision} {value}" and r["result"]["before"] == [revision, value]
              and r["result"]["pending"] is None and r["result"]["receiptRevision"] == revision
              and rows[i+1]["kind"] == "nativeRelease" and rows[i+2]["kind"] == "settled"
              and rows[i+1]["revision"] == rows[i+2]["revision"] == revision, "settlement record")
        for xs in lanes:
            check(xs[event].op == "CONFIRMED" and rows[i+1]["ns"] < xs[event].frames[0]["ns"]
                  < xs[event].frames[-1]["ns"] < rows[i+2]["ns"], "premature relay confirmation")

    challenges = [rows[73]["wire"], rows[80]["localReply"], *rows[80]["replies"]]
    check([r["wire"] for r in rows[86:90]] == challenges and
          [r["reason"] for r in rows[86:90]] == ["no grant", "unconfirmed receipt", "closed", "closed"]
          and rows[90]["result"]["status"] == "Closed" and rows[92]["kind"] == "terminal",
          "late challenge identity")
    return counts


def read(raw):
    doc, lanes, rec = decode(raw)
    frames = [f for w in doc["workers"] for f in w["frames"]]
    order = sorted(r["ns"] for r in rec + frames)
    rank = {ns: i for i, ns in enumerate(order)}
    check(len(rank) == len(order), "ambiguous timeline")
    result = []

    def row(name, start, end, *values):
        refs = tuple(range(rank[rec[start]["ns"]], rank[rec[end]["ns"]] + 1))
        result.append((name, refs, values))

    def answer(i):
        return rec[i]["result"]

    def transfers(start, end):
        return sum(rec[start]["ns"] < f["ns"] < rec[end]["ns"]
                   and f["direction"] == "send" and f["raw"].startswith("45424f4e0101")
                   for f in frames)

    check(answer(0)["pending"] == [0, None] and answer(2)["pending"] == [0, None]
          and rec[2]["cmd"] == "probe" and rec[3]["cmd"] == "confirm 0 null"
          and answer(3)["status"] == "Accepted" and answer(3)["pending"] is None, "initial null")
    row("initial", 0, 4, answer(0)["revision"], int(answer(0)["pending"] is not None),
        transfers(0, 4), int(answer(2)["status"] == "Blocked"))
    row("initial_ack", 2, 4, answer(3)["receiptRevision"], sum(rec[4]["heads"]))
    advances = [0, 0, 0]
    replaced = changed = edits = 0
    for start, _, rev, value in DELIVERIES:
        for k, (stage, offset) in enumerate((("bytes", 0), ("release", 4), ("proposal", 7))):
            i = start + offset
            samples = rec[i:i+3]
            check(samples[0]["kind"] == stage and
                  [r["cmd"] for r in samples[1:]] == ["observe", "probe"], "missing challenge")
            advances[k] += max(r["acceptedHead"] for r in samples) - rec[start-1]["acceptedHead"]
            for r in samples[1:]:
                y = r["result"]
                check(r["stage"] == stage and y["revision"] == rev, "probe identity")
                replaced += int(y["sameBefore"] is not True or y["sameAfter"] is not True)
                changed += int(y["before"] != [rev, value] or y["pending"] != [rev, value])
            edits += int(answer(i+2)["status"] != "Blocked")
    row("pending", 8, 82, *advances)
    row("continuity", 8, 82, replaced, changed, edits)
    accepted = [r["result"]["receiptRevision"] for r in rec[5:83]
                if r["kind"] == "host" and r["result"]["status"] == "Accepted"]
    row("acknowledgements", 5, 82, *accepted)
    check(rec[36]["cmd"] == "idle" and answer(36)["pending"] is None
          and answer(36)["last"] == [1, 7] and rec[37]["kind"] == "silent", "silent edit")
    row("silent", 35, 38, answer(36)["revision"], transfers(35, 38))
    foreign = answer(7)
    check(foreign["foreignEqual"] is False and foreign["pending"] ==
          [foreign["foreignRevision"], foreign["foreignValue"]] == [1, 7], "foreign generation")
    for name, i, required in (("foreign", 7, "StaleAttempt"), ("duplicate_ack", 35, "Duplicate"),
                              ("stale_ack", 39, "StaleAttempt")):
        check(answer(i)["status"] in (required, "Accepted") and
              answer(i)["before"] == answer(i)["pending"], "wrong negative control")
        row(name, i-1, i, int(answer(i)["status"] == "Accepted"))
    check(answer(83)["before"] == [5, 7] and answer(83)["status"] == "Cancelled" and
          answer(84)["status"] == "Closed" and answer(83)["last"] == answer(91)["last"]
          and answer(91)["pending"] is None, "retained output")
    row("cancel", 73, 92, *answer(91)["last"], int(answer(83)["pending"] is not None), rec[92]["total"])
    row("late", 83, 92, sum(r["kind"] == "effect" for r in rec[84:]),
        sum(r["kind"] == "host" and r["result"]["status"] == "Accepted" for r in rec[84:]),
        sum(x.op == "RESUMED" for xs in lanes for x in xs[12:]))

    # The matched run witnesses only these two transport cases. No imported rows.
    x = lanes[0]
    row("retained", 9, 34, int(x[3].op == "RESUMED"), x[4].state["count"] - x[2].state["count"],
        sum(r["kind"] == "effect" and r["op"] == "applied" for r in rec[9:35]) - 1)
    row("retry", 9, 34, sum(xs[4].state["count"] - xs[2].state["count"] for xs in lanes),
        sum(xs[4].state["used"] - xs[2].state["used"] for xs in lanes),
        sum(rec[i]["kind"] != "stale" for i in (19, 20)))
    return len(order), result


def premature(raw):
    doc = parse(raw)
    doc["records"][11]["acceptedHead"] += 1
    return compact(doc)


def revoked(raw):
    doc = parse(raw)
    held = doc["records"][90]
    check(held["cmd"] == "held", "missing cancelled token challenge")
    held["result"].update(status="Accepted", receiptRevision=5)
    held["raw"] = (compact(held["result"]) + b"\n").hex()
    return compact(doc)


def main():
    raw = intake()
    measured = validate(raw)
    base = score(raw, PIN, read, {})
    check(not base["gates"]["native"]["wrong"], "unexpected baseline")
    report = score(raw, PIN, read, {"settle_on_receipt": premature, "accept_after_cancel": revoked})
    doc = parse(raw)
    report.update(frozen=FROZEN, run=doc["run"], host=doc["host"], measured=measured,
                  datagrams=sum(len(w["frames"]) for w in doc["workers"]), records=len(doc["records"]))
    print(json.dumps(report, sort_keys=True, indent=2))


if __name__ == "__main__":
    main()
