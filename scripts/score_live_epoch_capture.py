"""Offline, capture-specific Events reader for Ebonet-Epoch, 26 December.

Run under the shared guard. No Ebonet module, worker, socket or replay code
is loaded. Event numbers in the witness selections are zero-based per lane.
"""
from collections import Counter
from dataclasses import dataclass
from hashlib import sha256
import json
import os
from pathlib import Path
import struct
import sys
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
# External offline capture data only. Do not import code from a capture.
NET = Path(os.environ.get("EBONET_CAPTURE_ROOT", ROOT / "target" / "ebonet-captures")).resolve()
EVIDENCE = NET / "epoch/evidence"
TRACE = "e203c0f1715ecc5ca66efb210eda389bcb0de4fd4cb72e4f4d52dee0e233a8e8"
FROZEN = "fa187c71ba00a84bf1e67b0db70d2a255cd45a6d6f0fb516191e05182474bcac"
HEADER = b"EBON\x01"
CONTROL = HEADER + b"\x0a"


def check(ok, why):
    if not ok:
        raise ValueError(why)


def digest(b):
    return sha256(b).digest()


def compact(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()


def unique(pairs):
    obj = dict(pairs)
    check(len(obj) == len(pairs), "duplicate JSON member")
    return obj


def parse(raw):
    return json.loads(raw, object_pairs_hook=unique)


def checked(raw, tag):
    check(raw.startswith(tag) and digest(raw[:-32]) == raw[-32:], "frame header or checksum")
    return raw[:-32]


def message(frame):
    data = checked(frame, CONTROL)[6:]
    obj = parse(data)
    check(len(frame) <= 1536 and compact(obj) == data, "noncanonical control")
    return obj


def attempt(wire):
    raw = checked(wire, HEADER + b"\x01")
    check(len(wire) == 129 and raw[86:89] == b"i64", "request")
    return struct.unpack("!QQQQ", raw[22:54])


def first_wire(wire):
    original = wire[:46] + (1).to_bytes(8, "big") + wire[54:-32]
    return original + digest(original)


@dataclass
class Exchange:
    cmd: dict
    reply: dict
    event: dict
    frames: list
    refs: tuple

    @property
    def state(self):
        return self.reply["state"]

    @property
    def op(self):
        return self.reply["op"]

    @property
    def wire(self):
        return bytes.fromhex(self.cmd["request"])

    @property
    def sent(self):
        return sum(f["direction"] == "send" and f["raw"] == self.cmd["request"]
                   for f in self.frames[2:])


def split(worker):
    """Group on the observed outgoing control boundary, never on producer verdicts."""
    groups = []
    for f in worker["frames"]:
        if f["direction"] == "send" and f["raw"].startswith(CONTROL.hex()):
            groups.append([])
        groups[-1].append(f)
    return groups


def exchanges(obj):
    stamps = sorted(f["ns"] for w in obj["workers"] for f in w["frames"])
    ranks = {ns: i for i, ns in enumerate(stamps)}
    check(len(stamps) == len(ranks), "ambiguous frame order")
    lanes = []
    for w in obj["workers"]:
        out = []
        groups = split(w)
        check(w["exit"] == 0 and len(w["events"]) == len(groups), "events or exit")
        check([f["ns"] for f in w["frames"]] == sorted(f["ns"] for f in w["frames"]), "order")
        for ev, fs in zip(w["events"], groups):
            for f, direction in zip(fs[:2], ("send", "receive")):
                check(f["direction"] == direction and ev[direction] == f["raw"], "control copy")
            sent, received = (bytes.fromhex(f["raw"]) for f in fs[:2])
            c, r = message(sent), message(received)
            check(r["ref"] == digest(sent).hex() and r["session"] == w["session"]
                  and all(f["link"] == r["link"] for f in fs), "unbound response")
            out.append(Exchange(c, r, ev, fs, tuple(ranks[f["ns"]] for f in fs)))
        lanes.append(out)
    return lanes, len(stamps)


def fragments(frames, anchor, kind, tag, value):
    """Walk observed fragments and continuation hashes in their capture order."""
    direction = "send" if kind == 7 else "receive"
    for start in range(0, len(value), 1024):
        f = next(frames)
        raw = bytes.fromhex(f["raw"])
        packet = checked(raw, HEADER + bytes([kind]))
        descriptor = struct.unpack("!32sBBII32s", packet[6:80])
        check(f["direction"] == direction and
              descriptor == (digest(anchor), 0, tag, len(value), start, digest(value))
              and packet[80:] == value[start:start + 1024], "fragment binding")
        if start + 1024 < len(value):
            release = next(frames)
            check(release["direction"] == ("receive" if kind == 7 else "send")
                  and release["raw"] == raw[-32:].hex(), "continuation")


def transfer(x):
    ev, g = x.event, x.cmd["grant"]
    seq = iter(f for f in x.frames[2:] if "rejected" not in f)
    req, back = x.wire, bytes.fromhex(ev["reply"])
    data, result = bytes.fromhex(ev["value"]), bytes.fromhex(ev["body"])
    f = next(seq)
    check(f["direction"] == "send" and f["raw"] == req.hex(), "request copy")
    if g["inputs"]:
        check(g["inputs"] == [[g["output"], len(data), digest(data).hex()]]
              and data and result == data and ev["failed"] is False, "echo")
        fragments(seq, req, 7, g["output"], data)
    else:
        check(not data and result == b"parallel graph requires unmodified literal data"
              and ev["failed"] is True, "diagnostic")
    f = next(seq)
    payload = checked(back, HEADER + b"\x02")
    check(f["direction"] == "receive" and f["raw"] == ev["reply"] and len(back) == 148
          and payload[6:97] == req[6:-32] and payload[97:108] == req[86:-32]
          and int.from_bytes(payload[108:], "big") > 0, "typed reply")
    fragments(seq, back, 9 if ev["failed"] else 8, 7 if ev["failed"] else g["output"], result)
    check(next(seq, None) is None, "extra datagram")
    return digest(back + bytes([ev["failed"]]) + digest(result)).hex()


def check_binding(x, binary):
    g, wire = x.cmd["grant"], x.wire
    attempt(wire)
    check(wire[54:86] == digest(b"ebo/portable/1\0" + compact(g))
          and wire[6:22].hex() == x.reply["session"] and g["binary"] == binary, "contract")
    size = int.from_bytes(wire[89:-32], "big")
    check(size == sum(v[1] for v in g["inputs"]) and size <= 1048576, "input charge")
    check((g["op"] == "echo" and len(g["inputs"]) == 1 and g["inputs"][0][0] == g["output"])
          or (g["op"] in ("inferredGraph", "inferredSnapshot") and not size), "operation")
    return size


def conflicting_prefix(b):
    # The registered equal-length challenge substitutes record 9 for record 3.
    # Only the resulting commitment crosses the socket.
    g = dict(b[13].cmd["grant"])
    value = bytes.fromhex(b[13].event["value"])
    other = value.replace(b'"id":3', b'"id":9', 1)
    check(other != value and len(other) == 4096, "alternate binding")
    g["inputs"] = [[6, len(other), digest(other).hex()]]
    contract = digest(b"ebo/portable/1\0" + compact(g))
    prefix = bytes.fromhex(b[7].state["prefix"])
    raw = b[13].wire[:54] + contract + b[13].wire[86:-32]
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
            check(source == "RESUME" and lane == 1, "gap witness")
            prior = xs[i - 1].state
            if i == 15:
                prior = dict(prior, prefix=conflicting_prefix(xs))
            elif i == 25:
                check(x.event["fixture"] == "forget", "receiver loss")
                prefix = b""
            elif i == 34:
                prior = dict(prior, used=0)
            elif i == 52:
                check(attempt(pending)[3] == 3, "retry ceiling")
            elif i == 61:
                check(xs[60].event["droppedBeforeLocalSettlement"] is True, "lost confirmation")
                prior = xs[59].state
            else:
                raise ValueError("unexpected gap")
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
            previous = {(0, 16): 14, (0, 35): 34, (0, 44): 43,
                        (1, 20): 13, (1, 42): 41, (1, 47): 46}[lane, i]
            check(old["raw"] == xs[previous].event["reply"] and
                  old["state"] == st, "late reply identity or state")
    check(xs[-1].state["pending"] == "" and xs[-1].op in ("REFUSED", "CANCELLED"), "end")


def read(raw):
    """Select witnessed challenges from the verified run, including the four local edits."""
    (a, b), count = exchanges(parse(raw))
    rows = []

    def row(name, xs, *values):
        refs = tuple(sorted({ref for x in xs for ref in x.refs}))
        rows.append((name, refs, tuple(values)))

    check((a[0].cmd["op"], a[2].op) == ("ADMIT", "READY"), "opening probe")
    row("unnegotiated", a[:3], a[0].state["count"])
    trials = [(a, 26, 2, 8192), (b, 9, 2, 8192), (a, 28, 3, 8192),
              (b, 11, 2, 12288), (a, 30, 3, 12287), (a, 34, 3, 12288), (b, 13, 3, 12288)]
    for lane, i, items, size in trials:
        grant, probe = lane[i - 1], lane[i]
        st = grant.state
        check(grant.op == "GRANT" and (st["items"], st["octets"]) == (items, size)
              and (st["count"], st["used"], st["head"], st["pending"]) == (2, 8192, 2, "")
              and attempt(probe.wire) == (1, 4, 2, 1) and probe.wire == lane[34 if lane is a else 13].wire,
              "missing free-slot probe")
    for lane, original, repeated in ((a, 4, 25), (b, 2, 8)):
        check(all(lane[original].cmd[k] == lane[repeated].cmd[k] for k in ("session", "epoch", "items", "octets")),
              "grant not replayed")
    row("duplicate", [a[4], *a[24:27], b[2], *b[7:10]],
        a[25].state["count"], a[25].state["used"], a[26].sent + b[9].sent)
    row("items_only", a[27:29], a[28].sent)
    row("bytes_only", b[10:12], b[11].sent)
    row("short", a[29:31], a[30].sent)
    check(a[34].sent == b[13].sent, "lane disagreement")
    row("exact", a[33:35] + b[12:14], a[34].sent, attempt(a[34].wire)[2])

    # A single witnessed retained position, including its fresh attempt and settlement.
    # A pure calculation can run twice. Count duplicate settlements, not evaluations.
    before, after = a[34].state, a[35].state
    check(a[35].cmd["state"] == before and before["head"] == 2 and
          first_wire(a[34].wire) == first_wire(a[39].wire), "retained request")
    settled = sum(x.op == "CONFIRMED" for x in a[34:41])
    check(settled and a[40].state["head"] == 3, "no retained settlement")
    row("retained", a[34:41], int(a[35].op == "RESUMED"), after["count"] - before["count"], settled - 1)
    check(b[15].cmd["state"] == dict(b[14].state, prefix=conflicting_prefix(b))
          and b[15].cmd["state"] != b[14].state, "divergence not exercised")
    check(b[25].cmd["state"] == b[24].state and b[25].state["prefix"] == "", "no loss")
    for label, i in (("divergent", 15), ("lost", 25)):
        row(label, b[i-2:i+4], int(b[i].op == "GAP" and b[i+3].op == "READY"),
            int(b[i].op == "RESUMED"))
    resets = [18, 28, 37, 55, 64]
    for i in resets:
        check(b[i].cmd["op"] == "RESET" and b[i].op == "READY" and
              b[i+1].cmd["epoch"] + 1 == b[i].reply["epoch"] and
              b[i+2].cmd["op"] == "ADMIT" and b[i+2].op == "REFUSED", "reset challenge")
    check(b[21].wire == b[13].wire and b[20].event["lateReply"]["raw"] == b[13].event["reply"],
          "retired request or reply")
    row("retired", [b[13], b[21]] + [x for i in resets for x in b[i:i+3]],
        sum(b[i+1].op == "GRANT" for i in resets), int(b[21].op == "ACCEPT"),
        int(b[20].event["lateReply"]["decision"] != "foreign"))
    row("new_epoch", [x for i in resets for x in b[i:i+3]],
        max(b[i].state["items"] for i in resets), max(b[i].state["octets"] for i in resets))

    fs = a[20].frames
    waiting = fs[3]["raw"][-64:]
    check(fs[4]["raw"] == a[12].frames[4]["raw"] != waiting and
          fs[5]["raw"] == a[12].event["reply"] and
          all(f["waiting"] == waiting and f["state"] == a[20].state for f in fs[4:6]),
          "missing stale pair")
    valid = next(i for i, f in enumerate(fs) if f["raw"] == waiting)
    advance = next(i for i, f in enumerate(fs) if i > 3 and f["direction"] == "send")
    row("stale_attempt", [a[12], a[20]], int(advance < valid),
        fs[5]["state"]["head"] - a[20].state["head"])
    retries = [(a, 16), (a, 35), (b, 42), (b, 47)]
    added_items = added_bytes = old_replies = 0
    for lane, i in retries:
        prev, resume, resend = lane[i-1], lane[i], lane[i+4]
        check(resume.op == "RESUMED" and resend.op == "ACCEPT" and
              lane[i+2].op == lane[i+3].op == "REFUSED", "retry witness")
        added_items += resend.state["count"] - prev.state["count"]
        added_bytes += resend.state["used"] - prev.state["used"]
        old_replies += int(resume.event["lateReply"]["decision"] != "stale")
    row("retry", [x for lane, i in retries for x in lane[i-1:i+5]],
        added_items, added_bytes, old_replies + int(fs[5]["rejected"] != "stale"))
    zero = [a[5], b[3]]
    check(all(attempt(x.wire) == (1, 0, 0, 1) and x.state["items"] == 2 for x in zero),
          "zero revision control")
    row("wire_zero", zero, sum(x.op == "ACCEPT" for x in zero))
    return count, rows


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
        copied = dict(a[34][2], ns=a[26][1]["ns"] + 1)
        wa["frames"].insert(wa["frames"].index(a[26][1]) + 1, copied)
    elif fault == "resume_changed_value":
        response(wb, b, 15, "RESUMED")
    elif fault == "old_attempt_frees_buffer":
        # Fragment two departs after the obsolete release, before the current release.
        one, two = a[20][6:8]
        one["ns"], two["ns"] = two["ns"], one["ns"]
        wa["frames"].sort(key=lambda f: f["ns"])
    elif fault == "emit_initial_zero":
        # Alter admission only. The native owner never appears in this trace.
        response(wa, a, 5, "ACCEPT")
    else:
        raise ValueError("unwitnessed edit")
    return (json.dumps(doc, indent=2, sort_keys=True) + "\n").encode()


def intake():
    raw = (EVIDENCE / "trace.json").read_bytes()
    check((EVIDENCE / "trace.sha256").read_text().split() == [TRACE, "trace.json"]
          and digest(raw).hex() == TRACE, "owner digest")
    summary = (EVIDENCE / "summary.json").read_bytes()
    meta = parse(summary)
    build = meta["build"]
    guard = parse((EVIDENCE / "guard.json").read_bytes())
    check(meta["trace"] == TRACE and digest(summary).hex() ==
          (EVIDENCE / "guard.log").read_text().splitlines()[-1], "summary pin")
    for g, log in ((guard, "guard.log"), (build["guard"], "build.log")):
        check(g["acquired"] is True and g["released"] is True and g["exit"] == 0
              and g["logSha"] == digest((EVIDENCE / log).read_bytes()).hex(), "guard")
    with ZipFile(NET / "outputs/Ebonet-Epoch.zip") as z:
        check(len(z.namelist()) == len(set(z.namelist())), "duplicate bundle member")
        for f in EVIDENCE.iterdir():
            check(f.read_bytes() == z.read("Ebonet-Epoch/epoch/evidence/" + f.name), "bundle " + f.name)
        for name, pin in meta["sources"].items():
            check(digest(z.read("Ebonet-Epoch/" + name)).hex() == pin, name)
    for name, pin in {**build["runtime"], **meta["events"]}.items():
        check(digest((ROOT / name).read_bytes()).hex() == pin, "local pin " + name)
    check(build["host"] == meta["sources"]["portable/host.rs"] and
          build["adapter"] == meta["sources"]["portable/adapter.rs"] and
          build["binary"] == parse(raw)["binary"], "pure worker build")
    return raw


def main():
    check(digest((HERE / "score_live_negotiation.py").read_bytes()).hex() == FROZEN, "oracle drift")
    sys.path.insert(0, str(HERE))
    from score_live_negotiation import score

    raw = intake()
    doc = parse(raw)
    lanes, size = exchanges(doc)
    check(len({w["session"] for w in doc["workers"]}) == 2 and
          len({w[k] for w in doc["workers"] for k in ("pid", "adapter")}) == 4, "workers")
    check([len(lane) for lane in lanes] == [49, 90] and size == 486, "capture completeness")
    counts = Counter()
    for lane, xs in enumerate(lanes):
        verify_path(lane, xs, doc["binary"], counts)
    a, b = lanes
    check(a[12].refs[-1] < b[5].refs[0] < a[21].refs[0], "independent progress")
    check([x.op for x in a[44:]] == ["CANCELLED"] + ["REFUSED"] * 4 and
          [x.cmd["op"] for x in a[45:]] == ["COMMIT", "CREDIT", "RESUME", "RESET"]
          and a[44].event["lateReply"]["decision"] == "closed", "late settlement")
    check([(i, j, k) for i, w in enumerate(doc["workers"]) for j, f in enumerate(w["frames"])
           for k in [f.get("rejected")] if k] == [(0, 76, "wrong release"), (0, 77, "stale")],
          "unaccounted rejection")
    # Validate the untouched observations before applying isolated semantic faults.
    baseline = score(raw, TRACE, read, {})
    check(not baseline["gates"]["transport"]["wrong"], "baseline mismatch")
    edits = {key: (lambda data, name=key: edit(data, name)) for key in (
        "third_without_credit", "resume_changed_value", "old_attempt_frees_buffer", "emit_initial_zero")}
    report = score(raw, TRACE, read, edits)
    report.update(frozen=FROZEN, datagrams=size, controls=sum(map(len, lanes)), measured=counts,
                  processes=[{k: w[k] for k in ("pid", "adapter", "exit")} for w in doc["workers"]])
    print(json.dumps(report, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
