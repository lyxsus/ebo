"""Independent Events review of a single integrated Rust owner and two relay captures."""
from collections import Counter
from pathlib import Path
import json
import sys
import struct
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from score_live_epoch_capture import (FROZEN, HEADER, NET, ROOT, attempt, check, checked,
                                      compact, digest, exchanges, parse, split, message, CONTROL, first_wire,
                                      check_binding, transfer)
from score_live_negotiation import score

BASE = NET / "combined/corrected-evidence"
PIN = "a934fda3cf5d7ce96a8e4ec980f48e3867dc2a764da8600e793ad80a5e747d72"
# Controller record start, paired lane exchange, source revision, output.
DELIVERIES = [(9, (4, 3), 1, 7), (21, (7, 6), 1, 7), (41, (9, 8), 3, 7),
              (57, (18, 15), 4, 11), (78, (28, 25), 5, 7)]


def intake():
    raw = (BASE / "trace.json").read_bytes()
    check(digest(raw).hex() == PIN and (BASE / "trace.sha256").read_text().split()
          == [PIN, "trace.json"], "corrected capture digest")
    doc = parse(raw)
    pins, host = doc["pins"], doc["host"]
    build = pins["build"]
    freeze = (BASE.parent / "corrected-freeze.json").read_bytes()
    check(digest(freeze).hex() == doc["freeze"] and parse(freeze) == pins, "freeze")
    log = (BASE / "jointcorrected.log").read_text()
    check(log.split()[:2] == [doc["run"], PIN], "run binding")
    bundle = NET / "outputs/Ebonet-Combined.zip"
    check(digest(bundle.read_bytes()).hex() ==
          "dadcec28545c587073692c7b61b1a3b4e0a54907e3c839a8d4fcfe1d855de20b", "bundle")
    with ZipFile(bundle) as archive:
        check(len(archive.namelist()) == len(set(archive.namelist())), "duplicate member")
        for f in [*BASE.iterdir(), *[BASE.parent / "failed" / n for n in pins["priorFailure"]],
                  BASE.parent / "corrected-freeze.json", *[NET / n for n in pins["sources"]]]:
            check(archive.read("Ebonet-Combined/" + str(f.relative_to(NET))) == f.read_bytes(), str(f))
    for guard, file, status in (
            (build["command"], BASE / "matchedcompile.log", 0),
            (pins["workerBuild"]["guard"], BASE / "compile.log", 0),
            (parse((BASE / "jointcorrected.json").read_bytes()), BASE / "jointcorrected.log", 0),
            (parse((BASE.parent / "failed/jointlive.json").read_bytes()), BASE.parent / "failed/jointlive.log", 1)):
        check(guard["exit"] == status and guard["acquired"] and guard["released"] and
              guard["logSha"] == digest(file.read_bytes()).hex(), "guard")
    for root, entries in ((NET, pins["sources"]), (ROOT, build["frozen"]), (ROOT, pins["agreement"]),
                          (BASE.parent / "failed", pins["priorFailure"])):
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


def conflicting_prefix(b):
    # The registered equal-length challenge substitutes record 9 for record 3.
    # Only the resulting commitment crosses the socket.
    g = dict(b[15].cmd["grant"])
    value = bytes.fromhex(b[15].event["value"])
    other = value.replace(b'"value":11', b'"value":7', 1)
    other = other.replace(b'"pad":"', b'"pad":"x', 1)
    check(other != value and len(other) == 4096, "alternate binding")
    g["inputs"] = [[6, len(other), digest(other).hex()]]
    contract = digest(b"ebo/portable/1\0" + compact(g))
    prefix = bytes.fromhex(b[9].state["prefix"])
    raw = b[15].wire[:54] + contract + b[15].wire[86:-32]
    return digest(prefix + raw + digest(raw)).hex()


def verify_path(lane, xs, binary, counts):
    """Check evidence identities and conservation over the full unedited capture."""
    profile = digest(("ebo/portable/epoch-v1;cpu;one-slot;1048576;1024;64;67108864;"
                      + binary).encode()).hex()
    session = xs[0].reply["session"]
    seen, pending, token = {}, b"", None
    epoch = link = calls = 0
    used = head = items = octets = 0
    for i, x in enumerate(xs):
        c, r, st = x.cmd, x.reply, x.state
        source = c["op"]
        counts[x.op] += 1
        if r["epoch"] != epoch:
            check(r["epoch"] == epoch + 1 and (not epoch or
                  (source, x.op) == ("RESET", "READY")), "epoch")
            epoch = r["epoch"]
            used = head = items = octets = last_rev = 0
            prefix = digest(bytes.fromhex(session) + struct.pack("!Q", epoch) + bytes.fromhex(profile))
            seen, pending, token = {}, b"", None
        check(r["link"] in (link, link + 1) and
              (not link or r["link"] == link or source == "RESUME"), "link")
        link = r["link"]
        check(r["calls"] == calls, "call count")
        if x.op != "REFUSED":
            check((c["session"], c["epoch"], c["link"]) == (session, epoch, link), "scope")
        if x.op in ("READY", "RESUMED"):
            check(c["profile"] == r["profile"] == profile, "profile")
        if source == "ADMIT":
            size = check_binding(x, binary)
            key = attempt(x.wire)
        if x.op != "ACCEPT":
            check(len(x.frames) == 2, "unexpected data")
        if x.op == "GRANT":
            check(source == "CREDIT" and type(c["items"]) is type(c["octets"]) is int and
                  items <= c["items"] <= 64 and octets <= c["octets"] <= 64 << 20, "grant")
            items, octets = c["items"], c["octets"]
        elif x.op == "ACCEPT":
            ep, rev, pos, number = key
            check(source == "ADMIT" and ep == epoch and rev > 0 and pos == head, "admission scope")
            if not pending:
                check(pos == len(seen) and rev > last_rev and number == 1, "new position")
                last_rev, pending = rev, x.wire
                used += size
                counts["unique"] += 1
                counts["logicalBytes"] += size
            check(x.wire == pending and pos < items and used <= octets, "charge or attempt")
            token = transfer(x)
            counts["payloadBytes"] += size
            if seen.get(pos) == (pending, token):
                counts["cached"] += 1
            else:
                check(pos not in seen or seen[pos][0] != pending, "conflicting result")
                counts["calls"] += 1
                calls += 1
            seen[pos] = pending, token
        elif x.op == "CONFIRMED":
            check(source == "COMMIT" and pending and token == c["receipt"], "confirmation")
            prefix = digest(prefix + first_wire(pending))
            head += 1
            pending, token = b"", None
            counts["localSettlements"] += int(not x.event.get("droppedBeforeLocalSettlement"))
        elif x.op == "RESUMED":
            check(source == "RESUME" and c["state"] == xs[i - 1].state, "unverified resume")
            if pending:
                new = bytes.fromhex(st["pending"])
                check(first_wire(new) == first_wire(pending) and
                      attempt(new)[3] == attempt(pending)[3] + 1 <= 3, "retry identity")
                pending, token = new, None
                counts["fencedRetries"] += 1
        elif x.op == "GAP":
            check(source == "RESUME" and i == (20, 17)[lane] and not pending and head == 3, "gap")
            prior = xs[i - 1].state
            if lane == 1:
                prior = dict(prior, prefix=conflicting_prefix(xs))
            else:
                check(x.event["fixture"] == "forget", "receiver loss")
                prefix = b""
            check(compact(c["state"]) == compact(prior), "gap evidence")
            pending, token = b"", None
        elif x.op == "CANCELLED":
            check(source == "CANCEL", "cancellation")
            pending, token = b"", None
        elif x.op == "READY":
            check(source in ("OPEN", "RESET"), "handshake")
        else:
            check(x.op == "REFUSED" and r["reason"], "unaccounted control")
        reconstructed = dict(items=items, octets=octets, used=used, count=len(seen), head=head,
                             prefix=prefix.hex(), pending=pending.hex())
        check(compact(reconstructed) == compact(st), f"lane {lane}, event {i}: state drift")
        if "lateReply" in x.event:
            old = x.event["lateReply"]
            previous = (18, 15)[lane]
            check(old["raw"] == xs[previous].event["reply"] and
                  old["state"] == st, "late reply identity or state")
    check(xs[-1].state["pending"] == "" and xs[-1].op in ("REFUSED", "CANCELLED"), "end")


def decode(raw):
    doc = parse(raw)
    lanes, frames = exchanges(doc)
    rows = doc["records"]
    check(len(rows) == 98 and len(lanes) == 2, "capture shape")
    if frames != 284:
        check(frames == 285 and digest(raw).hex() != PIN and
              len(lanes[0][12].frames) == 3 and lanes[0][12].sent == 1, "extra DATA probe")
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
        first, gap = (4, 20) if i == 0 else (3, 17)
        check(len(xs) == gap + 12 and [x.op for x in xs[-3:]] == ["CANCELLED","REFUSED","REFUSED"]
              and [x.cmd["op"] for x in xs[-2:]] == ["COMMIT","RESUME"]
              and all(x.reply["reason"] == "inactive" for x in xs[-2:]), "late work")
        check(rows[18]["ns"] < xs[first+1].frames[0]["ns"] < xs[first+1].frames[-1]["ns"] < rows[19+i]["ns"]
              and rows[19+i]["wire"] == xs[first].event["reply"] and rows[19+i]["kind"] == "stale",
              "superseded reply")
        check(rows[89]["ns"] < xs[-3].frames[0]["ns"] < xs[-3].frames[-1]["ns"] < rows[90]["ns"]
              and rows[93+i]["ns"] < xs[-2].frames[0]["ns"] < xs[-1].frames[-1]["ns"]
              < rows[95]["sentNs"], "cancel and late challenge order")
        old = rows[72+i]
        check(rows[71]["ns"] < xs[gap].frames[0]["ns"] < old["ns"] < rows[74]["ns"]
              and old["session"] == doc["workers"][i]["session"] and old["via"] == "direct"
              and old["before"] == old["after"] == xs[gap+5].state
              and old["wire"] == xs[gap-2].event["reply"], "retired challenge")
    check(rows[71]["result"] == rows[75]["result"] and rows[71]["result"]["pending"] is None
          and rows[71]["total"] == 25 and rows[74]["kind"] == "mapping"
          and (rows[74]["epoch"], rows[74]["receiverEpoch"], rows[74]["base"]) == (2, 1, 3),
          "reset boundary")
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
        heads = [next(x.state["head"] for x in reversed(xs) if x.frames[1]["ns"] < r["ns"])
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
            x = xs[event[i]]
            body = bytes.fromhex(x.event["body"])
            obj = parse(body)
            check(len(body) == 4096 and compact(obj) == body and
                  set(obj) == {"id", "revision", "value", "pad"} and set(obj["pad"]) == {"x"}
                  and (obj["id"], obj["revision"], obj["value"]) == (pos+1, rev, value), "typed record")
            base = 3 if rev == 5 else 0
            check(arrival["base"] == base, "epoch base")
            check(boundary < x.frames[0]["ns"] < x.frames[-1]["ns"] < arrival["ns"]
                  and attempt(x.wire) == (2 if base else 1, rev, pos-base, number) and x.wire.hex() ==
                  arrival["requests"][i] == applied["requests"][i]
                  and int.from_bytes(x.wire[89:97], "big") == 4096
                  and x.event["reply"] == ready["replies"][i], "unbound relay")
            boundary = x.frames[-1]["ns"]

    for i, event, revision, value in ((32, (8,7), 1, 7), (52, (10,9), 3, 7), (68, (19,16), 4, 11)):
        r = rows[i]
        check(r["cmd"] == f"confirm {revision} {value}" and r["result"]["before"] == [revision, value]
              and r["result"]["pending"] is None and r["result"]["receiptRevision"] == revision
              and rows[i+1]["kind"] == "nativeRelease" and rows[i+2]["kind"] == "settled"
              and rows[i+1]["revision"] == rows[i+2]["revision"] == revision, "settlement record")
        for xs, index in zip(lanes, event):
            check(xs[index].op == "CONFIRMED" and rows[i+1]["ns"] < xs[index].frames[0]["ns"]
                  < xs[index].frames[-1]["ns"] < rows[i+2]["ns"], "premature relay confirmation")

    challenges = [rows[78]["wire"], rows[85]["localReply"], *rows[85]["replies"]]
    check([r["wire"] for r in rows[91:95]] == challenges and
          [r["reason"] for r in rows[91:95]] == ["no grant", "unconfirmed receipt", "closed", "closed"]
          and rows[95]["result"]["status"] == "Closed" and rows[97]["kind"] == "terminal",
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
    row("pending", 8, 87, *advances)
    row("continuity", 8, 87, replaced, changed, edits)
    accepted = [r["result"]["receiptRevision"] for r in rec[5:88]
                if r["kind"] == "host" and r["result"]["status"] == "Accepted"]
    row("acknowledgements", 5, 87, *accepted)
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
    check(answer(88)["before"] == [5, 7] and answer(88)["status"] == "Cancelled" and
          answer(89)["status"] == "Closed" and answer(88)["last"] == answer(96)["last"]
          and answer(96)["pending"] is None, "retained output")
    row("cancel", 78, 97, *answer(96)["last"], int(answer(88)["pending"] is not None), rec[97]["total"])
    row("late", 88, 97, sum(r["kind"] == "effect" for r in rec[89:]),
        sum(r["kind"] == "host" and r["result"]["status"] == "Accepted" for r in rec[89:]),
        sum(x.op == "RESUMED" for xs in lanes for x in xs[-2:]))

    a, b = lanes

    def wire_row(name, spans, *values, records=()):
        ids = {rank[f["ns"]] for x in spans for f in x.frames}
        ids.update(rank[rec[i]["ns"]] for i in records)
        result.append((name, tuple(sorted(ids)), values))

    check(a[0].cmd["op"] == "ADMIT" and a[1].op == "READY", "pre-open admission")
    wire_row("unnegotiated", a[:2], a[0].state["count"])
    for xs, i, limit, last in ((a,12,(2,8192),18), (b,11,(2,8192),15),
                               (a,14,(3,8192),18), (b,13,(2,12288),15),
                               (a,16,(3,12287),18), (a,18,(3,12288),18), (b,15,(3,12288),15)):
        grant, probe = xs[i-1], xs[i]
        st = grant.state
        check(grant.op == "GRANT" and (st["items"],st["octets"]) == limit and
              (st["head"],st["count"],st["used"],st["pending"]) == (2,2,8192,"")
              and probe.wire == xs[last].wire and attempt(probe.wire) == (1,4,2,1)
              and rec[56]["ns"] < grant.frames[0]["ns"] < probe.frames[1]["ns"] < rec[57]["ns"],
              "third item witness")
    check(a[6].cmd == a[11].cmd and b[5].cmd == b[10].cmd, "duplicate grant")
    wire_row("duplicate", [a[6],b[5],*a[10:13],*b[9:12]],
             a[11].state["count"], a[11].state["used"], a[12].sent+b[11].sent)
    wire_row("items_only", a[13:15], a[14].sent)
    wire_row("bytes_only", b[12:14], b[13].sent)
    wire_row("short", a[15:17], a[16].sent)
    check(a[18].sent == b[15].sent, "exact grant disagreement")
    wire_row("exact", a[17:19]+b[14:16], a[18].sent, attempt(a[18].wire)[2])
    check(b[17].cmd["state"] == dict(b[16].state, prefix=conflicting_prefix(b))
          and b[17].cmd["state"] != b[16].state, "divergent history")
    check(a[20].cmd["state"] == a[19].state and a[20].state["prefix"] == "", "loss")
    for name, xs, i in (("lost",a,20),("divergent",b,17)):
        check(xs[i+3].cmd["op"] == "RESET" and xs[i+3].reply["epoch"] == 2
              and xs[i+4].cmd["epoch"] == 1 and xs[i+6].wire == xs[i-2].wire
              and xs[i+5].op == "REFUSED" and xs[i+5].reply["reason"] == "items", "reset controls")
        wire_row(name, xs[i-2:i+4], int(xs[i].op == "GAP" and xs[i+3].op == "READY"),
                 int(xs[i].op == "RESUMED"))
    wire_row("retired", a[23:27]+b[20:24], sum(x.op=="GRANT" for x in (a[24],b[21])),
             sum(x.op=="ACCEPT" for x in (a[26],b[23])),
             sum(rec[i]["decision"] != "foreign" for i in (72,73)), records=(72,73))
    wire_row("new_epoch", a[23:26]+b[20:23], max(x.state["items"] for x in (a[23],b[20])),
             max(x.state["octets"] for x in (a[23],b[20])))
    fs = a[7].frames
    waiting = fs[3]["raw"][-64:]
    check(fs[4]["raw"] == a[4].frames[4]["raw"] != waiting and
          fs[5]["raw"] == a[4].event["reply"] and
          all(f["waiting"] == waiting and f["state"] == a[7].state for f in fs[4:6]),
          "stale fragment and reply")
    valid = next(i for i,f in enumerate(fs) if f["raw"] == waiting)
    advance = next(i for i,f in enumerate(fs) if i>3 and f["direction"] == "send")
    wire_row("stale_attempt", [a[4],a[7]], int(advance < valid),fs[5]["state"]["head"]-a[7].state["head"])
    check(b[4].op == a[5].op and all(rec[i]["via"] == "direct" for i in (19,20)), "resume")
    row("retained", 9, 34, int(a[5].op == "RESUMED"), a[7].state["count"]-a[4].state["count"],
        sum(r["kind"]=="effect" and r["op"]=="applied" for r in rec[9:35])-1)
    wire_row("retry", a[4:8]+b[3:7],
             *[sum(y.state[k]-x.state[k] for x,y in ((a[4],a[7]),(b[3],b[6]))) for k in ("count","used")],
             sum(rec[i]["decision"]!="stale" for i in (19,20))+int(fs[5]["rejected"]!="stale"),
             records=(19,20))
    zero = [a[3],b[2]]
    check(all(attempt(x.wire)==(1,0,0,1) and x.state["items"]==2 for x in zero), "zero challenge")
    wire_row("wire_zero", zero, sum(x.op=="ACCEPT" for x in zero))
    return len(order), result


def edit(raw, fault):
    """One witnessed change per copy. No sending, worker launches or inserted native evidence."""
    doc = parse(raw)
    wa, wb = doc["workers"]
    a, b = split(wa), split(wb)

    def response(worker, group, index, operation):
        f = group[index][1]
        msg = message(bytes.fromhex(f["raw"]))
        cmd = message(bytes.fromhex(group[index][0]["raw"]))
        msg["op"] = operation
        msg.pop("reason", None)
        if operation == "RESUMED":
            msg.update(profile=cmd["profile"], state=cmd["state"])
        else:
            msg["state"].update(count=1, used=4, pending=cmd["request"])
        content = CONTROL + compact(msg)
        worker["events"][index]["receive"] = f["raw"] = (content + digest(content)).hex()

    if fault == "third_without_credit":
        # Emit the exact later DATA request immediately after the duplicate-credit refusal.
        copied = dict(a[18][2], ns=a[12][1]["ns"] + 1)
        wa["frames"].insert(wa["frames"].index(a[12][1]) + 1, copied)
    elif fault == "resume_changed_value":
        response(wb, b, 17, "RESUMED")
    elif fault == "old_attempt_frees_buffer":
        # Fragment two departs after the obsolete release, before the current release.
        one, two = a[7][6:8]
        one["ns"], two["ns"] = two["ns"], one["ns"]
        wa["frames"].sort(key=lambda f: f["ns"])
    elif fault == "emit_initial_zero":
        # Alter only the wire challenge, leaving the local initial acknowledgement intact.
        response(wa, a, 3, "ACCEPT")
    else:
        raise ValueError("unwitnessed edit")
    return (json.dumps(doc, indent=2, sort_keys=True) + "\n").encode()


def premature(raw):
    doc = parse(raw)
    doc["records"][11]["acceptedHead"] += 1
    return compact(doc)


def revoked(raw):
    doc = parse(raw)
    held = doc["records"][95]
    check(held["cmd"] == "held", "missing cancelled token challenge")
    held["result"].update(status="Accepted", receiptRevision=5)
    held["raw"] = (compact(held["result"]) + b"\n").hex()
    return compact(doc)


def main():
    raw = intake()
    measured = validate(raw)
    base = score(raw, PIN, read, {})
    check(all(not g["wrong"] and not g["missing"] for g in base["gates"].values()), "baseline")
    edits = {key: (lambda data, name=key: edit(data, name)) for key in (
        "third_without_credit", "resume_changed_value", "old_attempt_frees_buffer", "emit_initial_zero")}
    edits.update(settle_on_receipt=premature, accept_after_cancel=revoked)
    report = score(raw, PIN, read, edits)
    doc = parse(raw)
    report.update(frozen=FROZEN, run=doc["run"], host=doc["host"], measured=measured,
                  datagrams=sum(len(w["frames"]) for w in doc["workers"]), records=len(doc["records"]))
    print(json.dumps(report, sort_keys=True, indent=2))


if __name__ == "__main__":
    main()
