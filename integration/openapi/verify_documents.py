#!/usr/bin/env python3
"""Exercise two upstream YAML snapshots and the Crux migration document offline."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from qualify import ROOT, VERSIONS, verify

PROGRAM = r'''...std::prelude.
api = packages::openapi.
pub inspect(raw) = {
    doc = api::parseDocument(raw).
    cases = api::operations(doc)::entries.
    roundtrip(e) = {
        first = api::operationAt(doc,e::method,e::path).
        if(first::tag=="Refused",(...e,reasons:first::reasons),{
            second = api::operationAt(api::exportOperation(first),e::method,e::path).
            (...e, equal:second::tag=="Operation" & first::id==second::id & first::method==second::method
                & first::server==second::server & first::parameters==second::parameters
                & first::security==second::security & first::schemes==second::schemes
                & first::extensions==second::extensions & first::responses==second::responses
                & first::requestBody==second::requestBody)
        })
    }.
    (decoded:std::json::toJson(doc),routes:map(roundtrip,cases))
}.
'''
EXPECTED_REFUSALS = {
    "/api/v1/chat/files/complete-upload": "sizeBytes",
    "/api/v1/chat/files/presign-upload": "sizeBytes",
    "/api/v1/chat/files/{fileId}/download": "expiresInSeconds",
}


def main():
    import yaml  # Independent decoding check only. Not an Ebo dependency.

    if not __debug__:
        raise SystemExit("Run the release checks with Python assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--registry", type=Path, required=True)
    parser.add_argument("--ebo", type=Path, default=ROOT / "target/release/ebo")
    parser.add_argument("--oai", type=Path, required=True)
    parser.add_argument("--swagger", type=Path, required=True)
    parser.add_argument("--nexus", type=Path, default=ROOT.parent / "crux/host/nexus-api/docs/nexus.json")
    args = parser.parse_args()
    verify(args.registry)
    samples = [
        (args.oai, "598136cb904e17e8eeead51ae33dd8d401fdff455d2d74f3869c4aa5f2742266", 3, {}),
        (args.swagger, "65cfe2e8826c81db0eea34c51d18da3a305ae4840f1a778cd63b89d396efb687", 19, {}),
        (args.nexus, "42cf42a6d895a8e17cd17804f8670721c84fa9ae029a93033ae8a553e8730ce3", 41, EXPECTED_REFUSALS),
    ]
    with TemporaryDirectory(prefix="ebo-contracts-") as directory:
        work = Path(directory)
        (work / "package.ebo").write_text(
            ':: = <ebo:project/>.\nproject: Package { name "contracts"; version "0.1.0"; '
            'edition "2027"; entry "main.ebo" }.\n'
        )
        (work / "main.ebo").write_text(PROGRAM)

        def call(*argv):
            result = subprocess.run([str(args.ebo.resolve()), *argv], cwd=work,
                                    text=True, capture_output=True, timeout=480,
                                    env=dict(os.environ, EBO_REGISTRY=str(args.registry.absolute())))
            assert result.returncode == 0, result.stderr[:1000]
            return result.stdout

        call("add", "openapi", "--source", "pkg:ebo-openapi", "--version", "^0.3")
        call("package", "fetch", "--offline", "main.ebo")
        assert "pkg:ebo-openapi@" + VERSIONS["openapi"] in (work / "package.lock.ebo").read_text()
        for path, checksum, count, expected in samples:
            raw = path.read_bytes()
            assert hashlib.sha256(raw).hexdigest() == checksum, f"Unexpected version of {path}"
            (work / "input.json").write_text(json.dumps(raw.decode("utf-8")))
            output = json.loads(call("apply", "main.ebo", "inspect", "@input.json"))
            reference = json.loads(raw) if path == args.nexus else yaml.safe_load(raw)
            assert json.loads(output["decoded"]) == reference, f"Decoder drift in {path}"
            routes = output["routes"]
            assert len(routes) == len({(r["method"], r["path"]) for r in routes}) == count
            refused = {r["path"]: r["reasons"] for r in routes if "reasons" in r}
            assert refused == {p: [f"schema.{k}: malformed schema keyword"] for p, k in expected.items()}, refused
            assert sum(r.get("equal", False) for r in routes) == count - len(expected), routes
            print(json.dumps({"document": path.name, "routes": count,
                              "roundtrips": count - len(expected), "refused": refused}), flush=True)


if __name__ == "__main__":
    main()
