#!/usr/bin/env python3
"""Verify the actual HTTP package through a locked consumer and loopback HTTP.

The server is disposable, local-only, and serves synthetic data. No external
network, secret, account or paid service is needed. Use an existing Ebo binary.
"""
import argparse
import base64
import contextlib
import hashlib
import http.server
import json
import os
import shutil
import subprocess
import tempfile
import threading
import time
from pathlib import Path
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parent
PAYLOAD = bytes(range(256)) * 8192
UPLOADED = bytes(range(256)) * 1024
LIMIT = 64 * 1024**2
FLOOR = 44 * 1024**3


def sha(data):
    return hashlib.sha256(data).hexdigest()


class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", 0), Handler)
        self.receipts = []
        self.connections = 0
        self.guard = threading.Lock()

    def get_request(self):
        connection, address = super().get_request()
        with self.guard:
            self.connections += 1
        return connection, address


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def serve(self):
        size = int(self.headers.get("Content-Length", 0))
        body = self.rfile.read(size)
        path = urlsplit(self.path).path
        with self.server.guard:
            self.server.receipts.append({
                "method": self.command, "target": self.path,
                "contentType": self.headers.get("Content-Type"),
                "accept": self.headers.get("Accept"),
                "mark": self.headers.get("X-Mark"),
                "bodyBytes": len(body), "bodySHA": sha(body),
            })
        if path == "/json":
            result = json.dumps({"received": json.loads(body), "target": self.path}).encode()
            code, media = 201, "application/json"
        elif path == "/binary":
            result = PAYLOAD
            code, media = 200, "application/octet-stream"
        elif path == "/error":
            result = b'{"reason":"test refusal"}'
            code, media = 418, "application/json"
        elif path == "/oversized":
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(LIMIT + 1))
            self.end_headers()
            try:
                block = b"x" * 65536
                for _ in range(LIMIT // len(block)):
                    self.wfile.write(block)
                self.wfile.write(b"x")
            except (BrokenPipeError, ConnectionResetError):
                pass
            return
        else:
            result = b"ok"
            code, media = 200, "text/plain"
        self.send_response(code)
        self.send_header("Content-Type", media)
        self.send_header("Content-Length", str(len(result)))
        self.send_header("X-Multi", "first")
        self.send_header("X-Multi", "second")
        self.send_header("X-Multi", "first")
        self.end_headers()
        try:
            self.wfile.write(result)
        except (BrokenPipeError, ConnectionResetError):
            pass

    do_GET = serve
    do_POST = serve


@contextlib.contextmanager
def loopback():
    server = Server()
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield server
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--skip-oversized", action="store_true")
    parser.add_argument("--legacy-header-duplication", action="store_true",
                        help="Retain the known old transport defect as a negative control")
    args = parser.parse_args()
    binary = args.binary.resolve()
    output = args.out.resolve()
    assert shutil.disk_usage(output.parent).free >= FLOOR
    output.mkdir(mode=0o700, parents=True, exist_ok=False)
    env = dict(os.environ)
    env["NO_PROXY"] = env["no_proxy"] = "127.0.0.1,localhost"
    # Absolute sources are intentionally not valid package dependencies.
    # A relative local dependency is explicitly granted by the consumer.
    consumer = output / "consumer"
    consumer.mkdir(mode=0o700)

    def command(*argv, check=True, timeout=60):
        process = subprocess.run([str(binary), *argv], cwd=consumer, env=env,
                                 capture_output=True, text=True, timeout=timeout)
        if check and process.returncode:
            raise RuntimeError(process.stdout + process.stderr)
        return process

    command("add", "http", "--source", os.path.relpath(ROOT, consumer), "--version", "^0.1")
    with loopback() as server:
        url = f"http://127.0.0.1:{server.server_port}"
        source = f'''
...std::prelude.
{{ format }} = std::text.
{{ fromBase64, byteLength }} = std::binary.
{{ sha256 }} = std::encoding.
http = packages::http.
base = "{url}".

prepared = http::withQuery(http::post(format(base, "/json")), [["a", "x y"], ["a", "世界"]]).
marked = http::withHeaders(prepared, [(name: "X-Mark", value: "yes"), (name: "Accept", value: "application/json")]).
posted = http::send(http::withJson(marked, (item: "tea", quantity: 2))).

bytes = fromBase64("{base64.b64encode(UPLOADED).decode()}").
binaryResponse = http::send(http::withBody(http::post(format(base, "/binary")), bytes)).
failure = http::send(http::get(format(base, "/error"))).

result = (
    json: http::json(posted),
    jsonStatus: posted::status,
    multi: http::headerValues(posted, "x-multi"),
    binaryStatus: binaryResponse::status,
    binaryBytes: byteLength(binaryResponse::body),
    binarySHA: sha256(binaryResponse::body),
    errorStatus: failure::status,
    errorBody: http::json(failure),
    errorOk: http::ok(failure)
).

invalidHeader = http::send(http::withHeader(http::get(base), "x-bad", "bad\\r\\nInjected: nope")).
invalidUrl = http::send(http::get(format(base, "/bad%GG"))).
duplicate = http::send(http::withHeaders(http::get(base), [(name: "X", value: "1"), (name: "x", value: "2")])).
invalidQuery = http::send(http::withQuery(http::get(base), [["one"]])).
oversized = http::send(http::get(format(base, "/oversized")))::status.

step(total, i) = {{
    r = http::send(http::get(format(base, "/count?i=", i))).
    total + if(http::ok(r), 1, 0)
}}.
repeated = iterate(0, 24, step).
'''
        entry = consumer / "main.ebo"
        entry.write_text(source.strip() + "\n")
        command("package", "fetch", "--offline", "main.ebo")
        command("check", "--locked", "--offline", "main.ebo")
        lock_hash = sha((consumer / "package.lock.ebo").read_bytes())

        def run(target, allow=True, check=True):
            flags = ["run", "--json", "--locked", "--offline", "--select", target]
            if allow:
                flags.append("--allow-net")
            return command(*flags, "main.ebo", check=check)

        refused = run("result", allow=False, check=False)
        assert refused.returncode and "--allow-net" in refused.stdout + refused.stderr
        assert not server.receipts
        for name in ("invalidHeader", "invalidUrl", "duplicate", "invalidQuery"):
            result = run(name, check=False)
            assert result.returncode, name
            assert not server.receipts, name

        report = json.loads(run("result").stdout)["values"]["result"]
        assert report == {
            "json": {"received": {"item": "tea", "quantity": 2},
                     "target": "/json?a=x%20y&a=%E4%B8%96%E7%95%8C"},
            "jsonStatus": 201,
            "multi": ["first", "second", "first"] * (3 if args.legacy_header_duplication else 1),
            "binaryStatus": 200, "binaryBytes": len(PAYLOAD), "binarySHA": sha(PAYLOAD),
            "errorStatus": 418, "errorBody": {"reason": "test refusal"}, "errorOk": False,
        }, report
        assert len(server.receipts) == 3
        actual = server.receipts[:]
        by_path = {urlsplit(row["target"]).path: row for row in actual}
        posted, uploaded, error = (by_path[name] for name in ("/json", "/binary", "/error"))
        assert posted["method"] == "POST" and posted["mark"] == "yes"
        assert posted["contentType"] == "application/json"
        assert posted["accept"] == "application/json"
        assert uploaded["method"] == "POST" and uploaded["bodySHA"] == sha(UPLOADED)
        assert uploaded["bodyBytes"] == len(UPLOADED) and error["method"] == "GET"

        initial_requests, initial_connections = len(server.receipts), server.connections
        started = time.perf_counter_ns()
        repeated = json.loads(run("repeated").stdout)["values"]["repeated"]
        elapsed = time.perf_counter_ns() - started
        assert repeated == 24 and len(server.receipts) - initial_requests == 24
        connections = server.connections - initial_connections
        # The fixture explicitly keeps same-origin HTTP/1.1 connections
        # alive. The old transport opened one socket per request; the
        # pooled transport must reuse the same socket for all 24.
        assert connections == (24 if args.legacy_header_duplication else 1), connections

        oversized_refused = None
        if not args.skip_oversized:
            oversized = run("oversized", check=False)
            assert oversized.returncode
            assert "larger than 64 MiB" in oversized.stdout + oversized.stderr
            oversized_refused = True
        result = {
            "binarySHA": sha(binary.read_bytes()), "lockSHA": lock_hash,
            "purePackageLockQualified": True,
            "responseHeaderMultiplicityQualified": not args.legacy_header_duplication,
            "noGrantRefused": True, "malformedRequestRefusals": 4,
            "bodyParity": report, "actualRequests": actual,
            "repeated": {"actualRequests": 24, "acceptedConnections": connections,
                         "elapsedNsIncludingCli": elapsed},
            "oversizedRefused": oversized_refused,
            "freeGiBAtEnd": shutil.disk_usage(output).free / 1024**3,
        }
        assert sha((consumer / "package.lock.ebo").read_bytes()) == lock_hash
        (output / "aggregate.json").write_text(json.dumps(result, indent=2) + "\n")
        print(json.dumps(result, indent=2), flush=True)


if __name__ == "__main__":
    main()
