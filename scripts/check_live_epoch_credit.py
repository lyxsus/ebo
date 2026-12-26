"""Gate C reference check on the saved local DeliveryId session. No native launch."""

from contextlib import contextmanager, redirect_stdout
from copy import deepcopy
from dataclasses import replace
from hashlib import sha256
import json
from pathlib import Path
import struct
import sys

EBO = Path(__file__).resolve().parents[1]
NET = EBO.parent / "ebobo/research/ebonet"
SESSION_SHA = "002d70ab12ad69f4d9e95ca0ec7a9a4cfcd9c153c63ae060aae765d2a3d424eb"
SIZE = 4096  # Synthetic admission unit. The real i64 request still has 129 bytes.
sys.path.insert(0, str(NET))

from delivery.bridge import Addition, PIN
from delivery.check import replay
from exchange.limits import lease, limits
from transport.channel import FRAME_BUDGET, Owner, Refused, U64, require
from transport.wire import WireError, decode_reply, decode_request, encode_request


@contextmanager
def refused(reason):
    try:
        yield
    except Refused as exc:
        require(str(exc) == reason, f"expected {reason}, got {exc}")
    else:
        raise AssertionError(f"unexpected success for {reason}")


def body(request):
    return encode_request(request).ljust(SIZE, b"\0")


class Window:
    """One transport position. CREDIT limits unique admissions in this epoch."""

    def __init__(self, session, epoch):
        self.owner = Owner({PIN: Addition()}, slots=1, budget=FRAME_BUDGET,
                           session=session, epoch=epoch)
        self.scope = session + struct.pack("!Q", epoch)
        self.items = self.octets = 0
        self.state = "connected"
        self.slot = "free"
        self.prefix = sha256(self.scope + PIN).digest()

    def connected(self):
        require(self.state == "connected" and not self.owner.closed, "inactive")

    def grant(self, scope, items, octets):
        self.connected()
        require(scope == self.scope, "foreign grant")
        require(all(type(n) is int and 0 <= n <= U64 for n in (items, octets)), "counter")
        require(items >= self.items and octets >= self.octets, "regression")
        self.items, self.octets = items, octets

    def issue(self, revision, value):
        self.connected()
        # next counts distinct positions ever issued, even after confirmation.
        require(self.owner.next < self.items, "items")
        require((self.owner.next + 1) * SIZE <= self.octets, "bytes")
        request = self.owner.issue(revision, PIN, value)
        self.slot = "reserved"
        return request

    def current(self, request):
        self.connected()
        require(self.owner.pending.get(self.owner.head) == request, "wrong attempt")

    def receive_bytes(self, request, data):
        self.current(request)
        require(self.slot == "reserved" and data == body(request), "bad record")
        self.slot = "received"

    def release_buffer(self, request):
        self.current(request)
        require(self.slot == "received", "no bytes")
        self.slot = "free"

    def propose(self, raw):
        self.connected()
        # Obsolete replies are classified by the existing attempt fence, even
        # while the current attempt is waiting for its data buffer.
        if self.owner.pending.get(self.owner.head) == decode_reply(raw).request:
            require(self.slot == "free", "buffer busy")
        return self.owner.receive(raw)

    def settle(self, native):
        # Only the trusted replay can supply an Accepted record from the Rust host.
        self.connected()
        proposal = self.owner.proposal()
        require(proposal is not None, "no proposal")
        req = proposal.request
        require(native == dict(action="host", command=f"confirm {req.revision} {req.n}",
                               status="accepted", revision=req.revision, pending=None), "native")
        self.owner.confirm(proposal)
        self.prefix = sha256(self.prefix + body(replace(req, attempt=1))).digest()

    def retry(self):
        self.connected()
        require(self.slot != "received", "buffer busy")
        current = self.owner.pending.get(self.owner.head)
        require(current is not None, "no pending delivery")
        fresh = self.owner.retry(current)
        self.slot = "reserved"
        return fresh

    def disconnect(self):
        self.connected()
        self.state = "disconnected"

    def reconnect(self, peer_prefix):
        require(self.state == "disconnected", "inactive")
        if type(peer_prefix) is not bytes or peer_prefix != self.prefix:
            self.stop("reset required")
            return self.state
        self.state = "connected"
        # Fence even a verified but still unaccepted proposal before resuming.
        if self.owner.pending:
            try:
                self.retry()
            except Refused:
                self.stop("reset required")
        return self.state

    def stop(self, state="cancelled"):
        self.owner.cancel()
        self.slot = "free"
        self.state = state

    def reset(self, epoch):
        require(self.state == "reset required" and type(epoch) is int and
                self.owner.epoch < epoch <= U64, "invalid reset")
        self.state = "retired"
        return Window(self.owner.session, epoch)


def controls(first, old_reply):
    """Keep one dimension slack while trying to exhaust the other."""
    w = Window(first.session, first.epoch)
    for args in ((-1, SIZE), (True, SIZE), (1, U64 + 1)):
        with refused("counter"):
            w.grant(w.scope, *args)
    w.grant(w.scope, 0, SIZE)
    with refused("items"):
        w.issue(1, 7)
    w.grant(w.scope, 2, SIZE * 2)
    for rev in (0, -1, True):
        with refused("stale revision"):
            w.issue(rev, 7)
    try:
        encode_request(replace(first, revision=0))
    except WireError as exc:
        require(str(exc) == "invalid revision", "unrelated wire refusal")
    else:
        raise AssertionError("revision zero entered the positive-revision wire")
    require(w.issue(1, 7) == first, "first position")
    with refused("backpressure"):
        w.issue(3, 7)
    with refused("no bytes"):
        w.release_buffer(first)
    with refused("bad record"):
        w.receive_bytes(first, body(first)[:-1])
    w.receive_bytes(first, body(first))
    with refused("buffer busy"):
        w.retry()
    w.release_buffer(first)
    with refused("backpressure"):
        w.issue(3, 7)
    with refused("no proposal"):
        w.settle(None)
    require(w.owner.head == 0, "buffer release advanced progress")
    second = w.retry()
    w.receive_bytes(second, body(second))
    with refused("wrong attempt"):
        w.release_buffer(first)
    w.release_buffer(second)
    w.retry()
    w.disconnect()
    require(w.reconnect(w.prefix) == "reset required", "attempt exhaustion")

    with refused("invalid reset"):
        w.reset(first.epoch)
    newer = w.reset(first.epoch + 1)
    with refused("invalid reset"):
        w.reset(first.epoch + 1)
    with refused("foreign grant"):
        newer.grant(w.scope, 2, 8192)
    with refused("items"):
        newer.issue(1, 7)
    newer.grant(newer.scope, 1, SIZE)
    current = newer.issue(1, 7)
    with refused("wrong attempt"):
        newer.receive_bytes(first, body(first))
    newer.receive_bytes(current, body(current))
    with refused("wrong attempt"):
        newer.release_buffer(first)
    newer.release_buffer(current)
    require(newer.propose(old_reply) == "foreign" and not newer.owner.ready, "old epoch")
    newer.disconnect()
    require(newer.reconnect(w.prefix) == "reset required", "epoch confusion")


def check_third(w):
    require(w.owner.head == w.owner.next == 2 and not w.owner.pending and
            w.slot == "free" and w.owner.revision == 3, "not testing free capacity")
    # Positive control using the unmodified sliding window alone.
    baseline = deepcopy(w.owner).issue(4, PIN, 11)
    require(baseline.position == 2, "fixed slot unavailable")
    decisions = []
    for probe, items, octets, reason in (
        (w, 2, 8192, "items"),
        (deepcopy(w), 2, 12288, "items"),
        (w, 3, 8192, "bytes"),
        (w, 3, 12287, "bytes"),
    ):
        probe.grant(probe.scope, items, octets)
        try:
            probe.issue(4, 11)
        except Refused as error:
            require(str(error) == reason, "unrelated refusal")
            decisions.append([items, octets, str(error)])
        else:
            raise AssertionError(f"third record admitted by CREDIT({items},{octets})")
    for limits_pair in ((2, 12288), (4, 8192)):
        with refused("regression"):
            w.grant(w.scope, *limits_pair)
    require((w.items, w.octets, w.owner.next) == (3, 12287, 2), "partial update")
    w.grant(w.scope, 3, 12288)
    return dict(fixedSlotPosition=baseline.position, refused=decisions)


def check_session(trace):
    verified = replay(trace)  # Independent native ID, receipt, effect and frame checks.
    events = trace["events"]
    first = decode_request(bytes.fromhex(next(e["request"] for e in events if e["action"] == "issue")))
    controls(first, bytes.fromhex(next(e["reply"] for e in events if e["action"] == "applied")))
    w = Window(first.session, first.epoch)
    w.grant(w.scope, 2, 8192)
    seed = sha256(first.session + first.epoch.to_bytes(8, "big") + first.contract).digest()
    peer = seed
    accepted, resumed = [], []
    attempts = resets = 0
    pending = original = last_accepted = third = None
    for i, event in enumerate(events):
        action = event["action"]
        if action == "issue":
            original = bytes.fromhex(event["request"])
            request = decode_request(original)
            if request.revision == 4:
                third = check_third(w)
            if request.revision == 5:
                w.grant(w.scope, 4, 16384)
            pending = w.issue(request.revision, request.n)
            require(pending == request, "wrong admission")
            if request.revision == 4:
                third.update(admitted=[w.items, w.octets], position=pending.position)
            attempts += 1
        elif action == "disconnect":
            counters = w.items, w.octets, w.owner.next
            w.disconnect()
            with refused("inactive"):
                w.grant(w.scope, 99, 999999)
            # Missing, bit-flipped, one unaccepted delivery ahead, or behind.
            wrong = [None, peer[:-1] + bytes([peer[-1] ^ 1]),
                     sha256(peer + original.ljust(SIZE, b"\0")).digest()]
            if accepted:
                prior = bytes.fromhex(accepted[-2]["prefix"]) if len(accepted) > 1 else seed
                wrong.append(prior)
                # Same count, position and revision. Only the last value differs.
                alternate = replace(last_accepted, n=11 if last_accepted.n == 7 else 7)
                wrong.append(sha256(prior + body(alternate)).digest())
            for claim in wrong:
                bad = deepcopy(w)
                require(bad.reconnect(claim) == "reset required", "unverified resume")
                with refused("inactive"):
                    bad.reconnect(peer)
                with refused("inactive"):
                    bad.grant(bad.scope, 4, 16384)
                require(bad.owner.head == len(accepted) and bad.prefix == peer, "invented progress")
                resets += 1
            require(w.reconnect(peer) == "connected", "missing verified prefix")
            require(counters == (w.items, w.octets, w.owner.next), "credit changed on resume")
            resumed.append(w.owner.head)
        elif action == "retry":
            prev = pending
            pending = w.owner.pending[w.owner.head] if events[i - 1]["action"] == "disconnect" else w.retry()
            require(encode_request(pending).hex() == event["request"], "wrong retry")
            with refused("wrong attempt"):
                w.receive_bytes(prev, body(prev))
            with refused("no proposal"):
                w.settle(None)
            attempts += 1
        elif action in ("applied", "replayed"):
            record = bytes.fromhex(event["request"]).ljust(SIZE, b"\0")
            if w.slot == "free":  # Same-attempt duplicate after the first buffer release.
                with refused("bad record"):
                    w.receive_bytes(pending, record)
            else:
                w.receive_bytes(pending, record)
                with refused("buffer busy"):
                    w.propose(bytes.fromhex(event["reply"]))
                w.release_buffer(pending)
                with refused("no proposal"):
                    w.settle(None)
        elif action in ("ready", "duplicate"):
            require(w.propose(bytes.fromhex(event["reply"])) == action, "proposal drift")
            with refused("native"):
                w.settle(None)
        elif action == "reject" and event["label"] in ("stale receipt", "late reordered reply"):
            require(w.propose(bytes.fromhex(event["wire"])) == "stale", "stale reply")
        elif action == "released":
            w.settle(events[i - 1])
            last_accepted = decode_request(original)
            # Independent prefix from the exact original bytes and verified release order.
            peer = sha256(peer + original.ljust(SIZE, b"\0")).digest()
            accepted.append(dict(revision=pending.revision, prefix=peer.hex()))
            pending = None
        elif action == "host" and event["command"] == "cancel":
            require(event["status"] == "closed", "native cancellation")
            w.stop()
            with refused("inactive"):
                w.propose(bytes.fromhex(events[i + 1]["wire"]))
            with refused("inactive"):
                w.reconnect(peer)
            with refused("inactive"):
                w.grant(w.scope, 5, 20480)
        require(w.owner.head == len(accepted) and w.prefix == peer, "premature progress")
        require(w.owner.next <= w.items and SIZE * w.owner.next <= w.octets, "excess credit")
    require(resumed == [0, 2] and resets == 8 and attempts == 8, "missing fault")
    require([row["revision"] for row in accepted] == verified["acknowledged"] == [1, 3, 4]
            and w.state == "cancelled" and not w.owner.pending and w.owner.next == 4, "final state")
    return dict(nativeReplay=verified, accepted=accepted, resumedAfterPositions=resumed,
                invalidPrefixesReset=resets, attempts=attempts, admittedBytes=SIZE * w.owner.next,
                thirdRecord=third)


def main():
    raw = (NET / "delivery/evidence/session.json").read_bytes()
    require(sha256(raw).hexdigest() == SESSION_SHA, "unexpected delivery receipt")
    trace = json.loads(raw)
    for name, pin in trace["build"]["events"].items():
        require(sha256((EBO / name).read_bytes()).hexdigest() == pin, "Events API drift")
    with redirect_stdout(sys.stderr), lease() as (check, before):
        check()
        result = check_session(trace)
        after = limits(False)
        check()
    print(json.dumps(dict(source=SESSION_SHA, preflight=before, postflight=after,
                          **result), indent=2))


if __name__ == "__main__":
    main()
