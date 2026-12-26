"""Frozen Events expectations for independent, offline Gate C trace review.

The reviewed reader is supplied only after Ebonet hands off real captures.
No transport imports, frame generator, native launch or summary-file input.
See docs/reactive-negotiation.md for the units and required witnesses.
"""

from hashlib import sha256


# All observations are tuples of exact integer counts from ordered trace spans.
# Transport probes and the native four-delivery schedule are separate gates.
EXPECTED = {
    "transport": {
        "unnegotiated": (0,),                  # new positions
        "duplicate": (2, 8192, 0),             # issued, charged bytes, new DATA
        "items_only": (0,),                    # new DATA at (3,8192)
        "bytes_only": (0,),                    # new DATA at (2,12288)
        "short": (0,),                         # new DATA at (3,12287)
        "exact": (1, 2),                       # new DATA count and position
        "retained": (1, 0, 0),                 # resumes, new charges, repeated effects
        "divergent": (1, 0),                   # resets, resumed old positions
        "lost": (1, 0),                        # resets, resumed old positions
        "retired": (0, 0, 0),                  # old grants, DATA, replies accepted
        "new_epoch": (0, 0),                   # usable grants before fresh credit
        "stale_attempt": (0, 0),               # current buffers freed, heads settled
        "retry": (0, 0, 0),                    # added items, bytes, accepted old replies
        "wire_zero": (0,),                     # revision-zero DATA admitted
    },
    "native": {
        "initial": (0, 1, 0, 1),               # revision, pending, sent, blocked edit
        "initial_ack": (0, 0),                 # Accepted revision, transport advances
        "pending": (0, 0, 0),                  # advances at bytes, release, proposal
        "continuity": (0, 0, 0),               # replaced IDs, changed outputs, edits admitted
        "acknowledgements": (1, 3, 4),          # ordered Accepted revisions
        "silent": (2, 0),                      # source revision and new positions
        "foreign": (0,),                       # additional Accepted
        "duplicate_ack": (0,),                 # additional Accepted
        "stale_ack": (0,),                     # additional Accepted
        "cancel": (5, 7, 0, 32),               # retained pair, pending, receiver total
        "late": (0, 0, 0),                     # extra effects, Accepted, resumes
    },
}

# The named edit must contradict a measured row on a copy of the same capture.
FAULTS = {
    "third_without_credit": ("duplicate", (2, 8192, 1)),
    "resume_changed_value": ("divergent", (0, 1)),
    "old_attempt_frees_buffer": ("stale_attempt", (1, 0)),
    "emit_initial_zero": ("wire_zero", (1,)),
    "settle_on_receipt": ("pending", (1, 0, 0)),
    "accept_after_cancel": ("late", (0, 1, 0)),
}


def observations(raw, read, expected):
    """read(raw) returns record count and (case, ordered record indices, values)."""
    count, rows = read(raw)
    if type(count) is not int or count <= 0:
        raise ValueError("missing records")
    result = {}
    for case, refs, values in rows:
        if case not in expected or case in result:
            raise ValueError("unknown or repeated case")
        if (type(refs) is not tuple or not refs
                or any(type(i) is not int or not 0 <= i < count for i in refs)
                or refs != tuple(sorted(set(refs)))):
            raise ValueError("missing or ambiguous record provenance")
        if (type(values) is not tuple
                or (case != "acknowledgements" and len(values) != len(expected[case]))
                or any(type(n) is not int or n < 0 for n in values)):
            raise ValueError("invalid observation")
        result[case] = (refs, values)
    return result


def score(raw, receipt_sha256, read, edits):
    """Score owner-pinned bytes. A missing observation or control never passes.

    read is the independent local decoder. edits maps fault names to reviewed
    byte-to-byte edits. A parse exception is an error, never a detected fault.
    """
    if type(raw) is not bytes or not raw or sha256(raw).hexdigest() != receipt_sha256:
        raise ValueError("capture differs from the handoff")
    if set(edits) - FAULTS.keys():
        raise ValueError("unknown edit")
    expected = {k: v for group in EXPECTED.values() for k, v in group.items()}
    seen = observations(raw, read, expected)
    results = {}
    for gate, checks in EXPECTED.items():
        missing = sorted(checks.keys() - seen.keys())
        wrong = sorted(k for k, v in checks.items() if k in seen and seen[k][1] != v)
        pending, missed, caught = [], [], {}
        for name, (case, injected) in FAULTS.items():
            if case not in checks:
                continue
            if case in missing or case in wrong or name not in edits:
                pending.append(name)
                continue
            changed = edits[name](raw)
            if type(changed) is not bytes or not changed or changed == raw:
                raise ValueError("edit must change the capture")
            after = observations(changed, read, expected)
            if case not in after or after[case][1] != injected:
                missed.append(name)
            else:
                caught[name] = (sha256(changed).hexdigest(), after[case])
        status = "failed" if wrong or missed else "incomplete" if missing or pending else "passed"
        results[gate] = dict(status=status, missing=missing, wrong=wrong,
                             pending=pending, missed=missed, caught=caught)
    return dict(sha256=receipt_sha256, observations=seen, gates=results)
