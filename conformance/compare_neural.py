"""An independent Python peer and analytic oracle for the M8 CPU profile."""

import argparse
import hashlib
import json
import math
import struct
import subprocess
import sys
from copy import deepcopy
from itertools import chain, product
from pathlib import Path
from random import Random
from tempfile import TemporaryDirectory
from typing import Any

FIXTURES = Path(__file__).resolve().parents[1] / "examples/neural"
TYPE = {"Int32": "i", "Float32": "f", "Float64": "d"}
MAGIC = b"RDFXNN1\n"
COMPACT = b"RDFXNR1\n"
Json = dict[str, Any]


def call(binary: Path, *args: str | Path, raw: bytes = b"", reject: str | None = None) -> bytes:
    p = subprocess.run(
        [binary, "neural", *args], input=raw, capture_output=True, timeout=30, check=False
    )
    if reject is not None:
        assert p.returncode != 0 and reject.encode() in p.stderr, (args, reject, p.stderr)
    elif p.returncode or p.stderr:
        raise AssertionError((args, p.returncode, p.stderr))
    return p.stdout


def encode(header: Json, rows: list[list[float]], compact: bool = False) -> bytes:
    data = list(chain.from_iterable(rows))
    payload = struct.pack(f"<{len(data)}{TYPE[header['dtype']]}", *data)
    magic = MAGIC
    if compact:
        width = header["dimensions"][1] * struct.calcsize("<" + TYPE[header["dtype"]])
        parts = [payload[i : i + width] for i in range(0, len(payload), width)]
        index = {row: i for i, row in enumerate(dict.fromkeys(parts))}
        encoded = struct.pack(
            f"<I{len(parts)}H", len(index), *(index[row] for row in parts)
        ) + b"".join(index)
        if len(encoded) < len(payload):
            payload = encoded
            magic = COMPACT
    # Preserve order to match the v1 sender's canonical reply binding.
    metadata = json.dumps(header, separators=(",", ":"), ensure_ascii=False).encode()
    prefix = struct.pack("<8sII", magic, len(metadata), len(payload))
    body = prefix + metadata + payload
    return body + hashlib.sha256(body).digest()


def decode(raw: bytes):
    result = []
    while raw:
        kind, ms, ps = struct.unpack_from("<8sII", raw)
        assert kind in (MAGIC, COMPACT) and 0 < ms <= 1 << 20 and ps <= 8 << 20
        end = 16 + ms + ps
        digest = hashlib.sha256(raw[:end]).digest()
        assert digest == raw[end : end + 32]
        h = json.loads(raw[16 : 16 + ms])
        m, n = h["dimensions"]
        assert h["version"] == 1 and [m, n] == list(map(len, h["axes"]))
        assert len(h["mask"]) == m and all(len(keys) == len(set(keys)) for keys in h["axes"])
        payload = raw[16 + ms : end]
        if kind == COMPACT:
            width = n * struct.calcsize("<" + TYPE[h["dtype"]])
            count, *route = struct.unpack_from(f"<I{m}H", payload)
            dictionary = payload[4 + 2 * m :]
            assert len(dictionary) == width * count
            payload = b"".join(dictionary[i * width : (i + 1) * width] for i in route)
        table = struct.unpack(f"<{m * n}{TYPE[h['dtype']]}", payload)
        rows = [list(table[i : i + n]) for i in range(0, len(table), n)]
        assert encode(h, rows, kind == COMPACT) == raw[: end + 32]
        result.append((h, rows, encode(h, rows)[-32:].hex()))
        raw = raw[end + 32 :]
    return result


def rounded(x: float, dtype: str) -> float:
    fmt = "<" + TYPE[dtype]
    return struct.unpack(fmt, struct.pack(fmt, x))[0]


def check(xs, ys, dtype: str):
    tol = 1e-5 if dtype == "Float32" else 1e-12
    worst = 0.0
    for x, y in zip(xs, ys, strict=True):
        err = abs(x - y)
        assert math.isfinite(err) and err <= tol + tol * abs(y), (x, y, err, dtype)
        worst = max(worst, err)
    return worst


def direct(m: Json, rows: list[list[float]], incoming: list[float]):
    """Float64 row-wise reference with no shared intermediates or route."""
    dtype = m["precision"]

    def cast(x):
        return rounded(x, dtype)

    w = list(map(cast, m["weights"]))
    y, dx = [], []
    terms = [[] for _ in range(len(w) + 1)]
    for i, row in enumerate(rows):
        gate = cast(m["multipliers"][i if m["choiceScope"] == "perRow" else 0])
        if not m["expected"]["mask"][i]:
            gate = 0.0
        x = list(map(cast, row))
        z = math.fsum(a * b for a, b in zip(x, w, strict=True)) + cast(m["bias"])
        f = math.tanh(z) if m["activation"] == "tanh" else z
        slope = 1 - f * f if m["activation"] == "tanh" else 1.0
        y.append(gate * f)
        dz = cast(incoming[i]) * slope * gate
        dx.append([dz * a for a in w])
        for values, a in zip(terms, [*x, 1.0], strict=True):
            values.append(a * dz)
    return y, dx, list(map(math.fsum, terms))


def roundtrip(binary: Path, folder: Path, m: Json, rows: list[list[float]], incoming: list[float]):
    config = folder / "model.json"
    config.write_text(json.dumps(m))
    h = m["expected"]
    raw = encode(h, rows, True)
    [(header, x, _)] = decode(raw)
    assert header == h
    [(scores, y, score_id)] = decode(call(binary, "serve", config, raw=raw))
    assert scores["role"] == "scores" and scores["axes"] == [h["axes"][0], [m["scoreKey"]]]
    assert scores["mask"] == h["mask"] and "returnPath" not in scores
    assert scores["space"] == m["scoreSpace"] and scores["dtype"] == m["precision"]
    request = dict(scores)
    request.update(role="cotangents", parent=score_id, id=f"urn:rdfx:neural:Cotangents:{score_id}")
    gradient = encode(request, [[z] for z in incoming])
    response = call(
        binary,
        "serve",
        config,
        "--compact",
        "--allow-backward",
        h["returnPath"]["id"],
        raw=raw + gradient,
    )
    [second, (fh, dx, _), (ph, dw, _)] = decode(response)
    assert second == (scores, y, score_id)
    assert fh["role"] == "featureGradients" and fh["axes"] == h["axes"]
    assert ph["role"] == "parameterGradients" and ph["axes"][1] == h["axes"][1] + [
        "urn:rdfx:neural:bias"
    ]
    for reply in (fh, ph):
        assert reply["parent"] == gradient[-32:].hex()
        for k in ("snapshot", "query", "model", "revision", "draw"):
            assert reply[k] == h[k]
    ry, rx, rw = direct(m, x, incoming)
    return max(
        check((v[0] for v in y), ry, m["precision"]),
        check(chain.from_iterable(dx), chain.from_iterable(rx), m["precision"]),
        check(dw[0], rw, m["precision"]),
    )


def rejected(binary: Path, folder: Path, m: Json, rows: list[list[float]]):
    config = folder / "contract.json"
    config.write_text(json.dumps(m))
    for name in [
        "model",
        "revision",
        "snapshot",
        "query",
        "draw",
        "space",
        "order",
        "key",
        "mask",
        "version",
        "role",
        "dimensions",
        "extra",
        "route",
    ]:
        h = deepcopy(m["expected"])
        match name:
            case "order":
                h["axes"][0].reverse()
            case "key":
                h["axes"][1][0] = "urn:missing"
            case "mask":
                h["mask"][0] = False
            case "version":
                h["version"] = 22
            case "role":
                h["role"] = "scores"
            case "dimensions":
                h["dimensions"][1] = 1 << 30
            case "extra":
                h["unrecognized"] = True
            case "route":
                h["returnPath"]["id"] = "urn:not-granted"
            case _:
                h[name] += "x"
        # This is a correctly checksummed *different* request.
        assert not call(binary, "serve", config, raw=encode(h, rows), reject="[N00")
    payload = encode(m["expected"], rows)
    assert not call(
        binary, "serve", config, raw=payload[:-1] + bytes([payload[-1] ^ 1]), reject="checksum"
    )
    assert not call(
        binary, "serve", config, "--allow-backward", "urn:bad", raw=payload, reject="N004"
    )
    [(scores, _, score_id)] = decode(call(binary, "serve", config, raw=payload))
    scores.update(role="cotangents", parent="0" * 64, id=f"urn:rdfx:neural:Cotangents:{score_id}")
    partial = call(
        binary,
        "serve",
        config,
        "--allow-backward",
        m["expected"]["returnPath"]["id"],
        raw=payload + encode(scores, [[1.0]] * len(rows)),
        reject="N002",
    )
    assert [h["role"] for h, _, _ in decode(partial)] == ["scores"]
    print(
        "17 malformed, stale, incompatible or unauthorized requests refused. No gradient escaped."
    )


def scorer_cases(binary: Path, folder: Path):
    sample = json.loads((FIXTURES / "scorer.json").read_text())
    packed = call(binary, "pack", FIXTURES / "frame.rdfx")
    [(h, rows, _)] = decode(packed)
    assert h == sample["expected"] and rows == [[1, 2], [1, 1], [1, 1], [1, 1]]
    rejected(binary, folder, sample, rows)
    rng = Random(807)
    worst = {"Float32": 0.0, "Float64": 0.0}
    count = 0
    for p, scope, act, mask, width in product(
        worst, ["shared", "perRow"], ["identity", "tanh"], ["full", "part", "none"], [1, 3, 9]
    ):
        count += 1
        m = deepcopy(sample)
        h = m["expected"]
        n = 9
        h["dimensions"] = [n, width]
        h["axes"] = [[f"urn:r:{i}" for i in range(n)], [f"urn:c:{i}" for i in range(width)]]
        h["mask"] = [mask == "full" or (mask == "part" and i % 3 != 0) for i in range(n)]
        h["dtype"] = p
        h["draw"] = f"urn:draw:{count}"
        m.update(
            precision=p,
            choiceScope=scope,
            activation=act,
            weights=[rng.uniform(-0.5, 0.5) for _ in range(width)],
            bias=-0.17,
            multipliers=[rng.choice([0.0, 1.25, 1.5]) for _ in range(n)]
            if scope == "perRow"
            else [1.25],
        )
        rows = [[rng.uniform(-1.0, 1.0) for _ in range(width)] for _ in range(3)] * 3
        incoming = [rng.uniform(-1.0, 1.0) for _ in range(n)]
        err = roundtrip(binary, folder, m, rows, incoming)
        worst[p] = max(worst[p], err)
    print(
        f"{count} independent two-way scorer cases matched full forward and backward equations. Max absolute errors {worst}."
    )


def edited_features(binary: Path, folder: Path):
    """Replay the graph-derived tables through an independent wire sender."""
    raw = subprocess.check_output(
        [binary, "run", "--checked", "--json", FIXTURES / "edits.rdfx"], timeout=30
    )
    data = json.loads(raw)["values"]
    model = json.loads((FIXTURES / "scorer.json").read_text())
    [(initial, fixture, _)] = decode(call(binary, "pack", FIXTURES / "frame.rdfx"))
    assert initial == model["expected"]
    assert fixture == data["tables"][0]["entries"]
    assert data["watches"][0]["keys"] == data["watches"][1]["keys"]
    history = []
    for i, (watch, table) in enumerate(zip(data["watches"], data["tables"], strict=True)):
        assert table["algebra"] == "Natural"
        assert [a["keys"] for a in table["axes"]] == initial["axes"]
        assert len({a["snapshot"] for a in table["axes"]}) == 1
        # The sender and receiver agree on a public IRI for each fixture view.
        model["expected"]["snapshot"] = f"https://example.org/review/s{7 + i}"
        rows = table["entries"]
        assert sum(map(sum, rows)) == watch["witnesses"]
        incoming = [1.0, 2.0, 3.0, 4.0]
        assert roundtrip(binary, folder, model, rows, incoming) == 0
        scores, _, dw = direct(model, rows, incoming)
        history.append((len(watch["keys"]), watch["witnesses"], scores[0], dw))
    assert history == [
        (7, 9, 5, [10, 11, 10]),
        (7, 8, 3, [10, 10, 10]),
        (6, 7, 2, [9, 10, 10]),
    ]
    print("3 graph revisions matched over the wire, including an evidence-only edit.")


def attention_cases(binary: Path, folder: Path):
    rng = Random(811)
    base = json.loads((FIXTURES / "pool.json").read_text())
    worst = {"Float32": 0.0, "Float64": 0.0}
    count = 0
    path = folder / "pool.json"
    for dtype, width, offset, shard_count in product(
        worst, [1, 4], [0, 1000, 16777216], [1, 2, 5, 11]
    ):
        count += 1
        context = deepcopy(base["context"])
        context.update(precision=dtype, valueKeys=[f"urn:x:{i}" for i in range(width)])
        dy = [rounded(rng.uniform(-1, 1), dtype) for _ in range(width)]
        shards = [{"id": f"urn:part:{j}", "tokens": []} for j in range(shard_count)]
        for j in range(10):
            token = {
                "id": f"urn:token:{j}",
                "active": bool(j % 4),
                "logit": rounded(offset + rng.uniform(-8, 8), dtype),
                "value": [rounded(rng.uniform(-2, 2), dtype) for _ in range(width)],
            }
            shards[j % shard_count]["tokens"].append(token)
        rng.shuffle(shards)
        path.write_text(json.dumps({"context": context, "shards": shards, "incoming": dy}))
        out = json.loads(call(binary, "attention", path))
        # Flat softmax. No partial means, log mass merging or shard tree.
        tokens = [t for s in shards for t in s["tokens"]]
        peak = max(t["logit"] for t in tokens if t["active"])
        masses = [math.exp(t["logit"] - peak) if t["active"] else 0.0 for t in tokens]
        total = math.fsum(masses)
        weights = [w / total for w in masses]
        y = [
            math.fsum(w * t["value"][i] for w, t in zip(weights, tokens, strict=True))
            for i in range(width)
        ]
        s = out["stats"]
        assert s["peak"] == peak
        worst[dtype] = max(
            worst[dtype], check([s["shiftedLogMass"], *s["mean"]], [math.log(total), *y], dtype)
        )
        for g, w, t in zip(out["gradients"], weights, tokens, strict=True):
            assert g["token"] == t["id"]
            dl = w * math.fsum(
                grad * (x - mean) for grad, x, mean in zip(dy, t["value"], y, strict=True)
            )
            worst[dtype] = max(
                worst[dtype], check([g["logit"], *g["value"]], [dl, *[w * d for d in dy]], dtype)
            )
    for retry in ("shard", "token"):
        data = deepcopy(base)
        left, right = data["shards"][:2]
        if retry == "token":
            right["tokens"][0]["id"] = left["tokens"][0]["id"]
        else:
            right["id"] = left["id"]
        path.write_text(json.dumps(data))
        assert not call(binary, "attention", path, reject="overlapping")
    print(
        f"{count} attention pools and gradients matched flat softmax. Max absolute errors {worst}."
    )


def larger(folder: Path):
    # Mixed reviewer cardinality with eight recurring rows. This is a
    # transport fixture, not a timing comparison between optimized kernels.
    n, width = 1024, 16
    x = [[((i % 8) * j + j + 3) % 9 for j in range(width)] for i in range(n)]
    m = json.loads((FIXTURES / "scorer.json").read_text())
    ids = [[f"urn:row:{i}" for i in range(n)], [f"urn:column:{i}" for i in range(width)]]
    m["expected"].update(dimensions=[n, width], axes=ids, mask=[True] * n)
    m["weights"] = [i % 3 - 1 for i in range(width)]
    (folder / "scorer.json").write_text(json.dumps(m))
    (folder / "incoming.json").write_text(json.dumps([1.0] * n))
    matrix = "[" + ",".join("[" + ",".join(f"<{s}>" for s in axis) + "]" for axis in ids) + "]"
    (folder / "frame.rdfx").write_text(
        ":: = <https://example.org/review/>. nn:: = <https://example.org/neural/>.\n"
        "frame7: nn::Frame { nn::version 1; nn::model scorerV2; nn::revision weights3; "
        "nn::snapshot s7; nn::query q; nn::space topicCountsV2; nn::draw draw1; "
        f"nn::axes {matrix}; nn::dimensions [{n},{width}]; nn::mask {json.dumps([True] * n)}; "
        f"nn::dtype nn::Int32; nn::values {json.dumps(x)}; nn::returnPath backward7 }}.\n"
        "backward7: nn::GradientRoute { nn::forwardFrame frame7; nn::space topicCountsV2 }."
    )
    return folder


def exchanges(binary: Path, folder: Path):
    for directory in (FIXTURES, larger(folder)):
        info = json.loads((directory / "scorer.json").read_text())
        incoming = json.loads((directory / "incoming.json").read_text())
        [(h, rows, _)] = decode(call(binary, "pack", directory / "frame.rdfx"))
        assert h == info["expected"]
        y, dx, dw = direct(info, rows, incoming)
        observations = []
        coded = call(binary, "pack", directory / "frame.rdfx", "--compact")
        assert coded == encode(h, rows, True)
        assert decode(coded)[0][1] == rows
        for compact, mode in product([False, True], ("run", "exchange")):
            r = json.loads(
                call(
                    binary,
                    mode,
                    directory / "scorer.json",
                    directory / "frame.rdfx",
                    *(["--compact"] if compact else []),
                    "--allow-backward",
                    h["returnPath"]["id"],
                    "--incoming",
                    directory / "incoming.json",
                )
            )
            assert (
                r["scores"] == y
                and r["backward"]["featureRows"] == dx
                and r["backward"]["parameters"] == dw
            )
            assert r["maxAbsoluteError"] == 0.0 and r["assertionsAdded"] == 0
            assert r["evaluations"] == len({tuple(x) for x in rows})
            assert sum(r["traffic"].values()) == r["totalBytes"]
            assert r["latencyNs"] > 0
            assert (
                sum(p["traffic"]["payloadBytes"] for p in r["packets"])
                == r["traffic"]["payloadBytes"]
            )
            print(
                f"{h['dimensions']} {r['transport']} compact={compact} {r['traffic']}, {r['latencyNs']} ns, {r['buffers']}, error {r['maxAbsoluteError']}."
            )
            observations.append(r)
        for k in ("scores", "backward", "modelId", "route"):
            assert all(obs[k] == observations[0][k] for obs in observations), k
        for plain, compressed in zip(observations[:2], observations[2:], strict=True):
            assert compressed["totalBytes"] < plain["totalBytes"]
            assert compressed["totalBytes"] + compressed["savedBytes"] == plain["totalBytes"]
            assert compressed["plainPayloadBytes"] == plain["traffic"]["payloadBytes"]
        for a, b in (observations[:2], observations[2:]):
            assert a["traffic"] == b["traffic"] and a["buffers"] == b["buffers"]
    if sys.platform in ("darwin", "linux"):
        import resource

        peak = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
        peak *= 1 if sys.platform == "darwin" else 1024
        print(
            f"CLI child peak RSS high-water mark across this comparison: {peak} bytes. Includes host/runtime overhead."
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    with TemporaryDirectory() as folder:
        for check_cases in (scorer_cases, edited_features, attention_cases, exchanges):
            check_cases(binary, Path(folder))


if __name__ == "__main__":
    main()
