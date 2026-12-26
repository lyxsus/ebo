"""Exercise real POSIX pipes under the shared native runner. No service required."""

import contextlib
import errno
import fcntl
import json
import os
from pathlib import Path
import select
import signal
import struct
import subprocess
import sys
import termios
import time


FIXTURES = Path(__file__).resolve().parents[1] / "integration/live"
LIMIT = 274433
FIRST = "<urn:a> <urn:tasks:tag> 1 ."
SECOND = "<urn:b> <urn:tasks:tag> 2 ."


def check(condition, message):
    if not condition:
        raise AssertionError(message)


def unread(stream):
    return struct.unpack("i", fcntl.ioctl(stream, termios.FIONREAD, bytes(4)))[0]


def frame(obj):
    return json.dumps(obj, separators=(",", ":")).encode() + b"\n"


def expect(reader, **expected):
    line = reader.readline(LIMIT + 256)
    check(line.endswith(b"\n"), f"incomplete or oversized reply ({len(line)} bytes)")
    check(json.loads(line) == expected, f"unexpected reply {line[:120]!r}")
    return len(line)


@contextlib.contextmanager
def pipe():
    r, w = os.pipe()
    with os.fdopen(r, "rb") as reader, os.fdopen(w, "wb", buffering=0) as writer:
        yield reader, writer


@contextlib.contextmanager
def owner(binary, name, entry):
    # Keep an unconsumed read descriptor for stdin and a write descriptor
    # for stdout so the test can inspect both pipes without draining either.
    with pipe() as (incoming, tx), pipe() as (rx, outgoing):
        args = [binary, "live", FIXTURES / name, entry]
        with subprocess.Popen(args, stdin=incoming, stdout=outgoing, stderr=subprocess.PIPE) as p:
            try:
                expect(rx, status="ready", revision=0)
                yield p, incoming, tx, rx, outgoing
                check(p.returncode is not None, "missing shutdown check")
            finally:
                if p.poll() is None:
                    p.kill()
                    p.wait()


def finish(child, broken=False):
    p, _, _, rx, outgoing = child
    outgoing.close()
    code = p.wait(timeout=5)
    diagnostic = p.stderr.read(1024)
    if broken:
        check(code == 2 and f"os error {errno.EPIPE}".encode() in diagnostic, (code, diagnostic))
    else:
        check(code == 0 and not diagnostic and (rx.closed or not rx.read(1)), (code, diagnostic))
    return code


def pause(child, queued, advance_peer):
    p, incoming, tx, rx, outgoing = child
    # A writable descriptor means this pipe can still admit more data.
    while select.select([], [outgoing], [], 0)[1]:
        check(p.poll() is None, "producer exited before filling pipe")
        time.sleep(0.002)
    held = unread(rx)
    check(0 < held < LIMIT, f"need a pipe smaller than the payload, got {held}")
    request = frame(queued)
    check(tx.write(request) == len(request), "short request")
    advance_peer()
    check(p.poll() is None and unread(rx) == held, "producer left blocked write")
    check(unread(incoming) == len(request), "read a command before flushing output")
    return held


def run(binary):
    with owner(binary, "count.ebo", "counter") as peer:
        _, _, send, receive, _ = peer
        revision = 0

        def advance():
            nonlocal revision
            for _ in range(4):
                action = "remove" if revision % 2 else "add"
                send.write(frame({"base": revision, action: FIRST}))
                revision += 1
                expect(receive, status="accepted", revision=revision, output=revision % 2)

        # Small replies can all be flushed before the client reads any of them.
        requests = [{"base": 0, "add": FIRST}, {"base": 1, "remove": FIRST}]
        replies = [dict(status="accepted", revision=i, output=i % 2) for i in (1, 2)]
        send.write(b"".join(map(frame, requests)))
        size = sum(len(frame(reply)) for reply in replies)
        while unread(receive) < size:
            time.sleep(0.002)
        check(unread(receive) == size, "unexpected queued bytes")
        for reply in replies:
            expect(receive, **reply)
        revision = 2

        start = revision
        with owner(binary, "pressure.ebo", "pressure") as slow:
            _, _, tx, rx, _ = slow
            tx.write(frame(dict(base=0, add=FIRST + " " + SECOND)))
            expect(rx, status="error", revision=0, error="live output exceeds maxBytes")
            tx.write(frame(dict(base=0, add=FIRST)))
            holds = [pause(slow, dict(base=1, add=SECOND), advance)]
            lengths = [expect(rx, status="accepted", revision=1, output=["a" * 64] * 4096)]
            holds.append(pause(slow, dict(cancel=True), advance))
            lengths.append(expect(rx, status="accepted", revision=2, output=["b" * 64] * 4096))
            expect(rx, status="cancelled", revision=2)
            cancelled = finish(slow)

        with owner(binary, "pressure.ebo", "pressure") as lost:
            _, _, tx, rx, _ = lost
            tx.write(frame(dict(base=2)))
            expect(rx, status="error", revision=0, error="stale feed revision", resnapshot=True)
            tx.write(frame(dict(base=0, add=FIRST)))
            holds.append(pause(lost, dict(cancel=True), advance))
            rx.close()  # Keep stdin open. The failing write must end the process.
            disconnected = finish(lost, broken=True)

        blocked_edits = revision - start
        # Closing just the read end cannot wake an idle process waiting for input.
        with owner(binary, "count.ebo", "counter") as idle:
            p, _, tx, rx, _ = idle
            rx.close()
            advance()
            check(p.poll() is None, "unexpected exit while waiting for stdin")
            tx.close()
            idle_eof = finish(idle)

        send.close()
        eof = finish(peer)
        return dict(
            unreadSmallReplies=len(replies), unreadBytes=size, heldBytes=holds,
            replyBytes=lengths, peerRevision=revision, peerEditsWhileBlocked=blocked_edits,
            exitCodes=dict(cancel=cancelled, disconnect=disconnected, idleEOF=idle_eof, eof=eof),
        )


def timeout(*_):
    raise TimeoutError("pipe fixture exceeded 30 seconds")


if __name__ == "__main__":
    signal.signal(signal.SIGALRM, timeout)
    signal.alarm(30)
    before = set(os.listdir("/dev/fd"))
    result = run(sys.argv[1])
    check(set(os.listdir("/dev/fd")) == before, "file descriptors leaked")
    signal.alarm(0)
    print(json.dumps(dict(result, descriptorsRestored=True), sort_keys=True))
