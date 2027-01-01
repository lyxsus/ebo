#!/usr/bin/env python3
"""Real browser failure and isolation checks using only a loopback HTTP fixture."""
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread

HTML = b"""<!doctype html>
<h1>Local</h1><input id="name">
<button disabled>Blocked</button>
<a href="/denied">Leave</a>
<img src="/image"><script src="/other"></script>
<script>
fetch("/write", {method:"POST",body:"test"}).catch(()=>{});
setTimeout(()=>{document.querySelector("h1").id="ready"}, 20);
</script>"""


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.requests.append((self.command, self.path, self.headers))
        self.send_response(302 if self.path == "/redirect" else 200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Location", "/denied")
        self.end_headers()
        self.wfile.write(HTML)

    do_POST = do_GET

    def log_message(self, *args):
        pass


def check(engine, server, root):
    url = f"http://127.0.0.1:{server.server_port}"
    policy = root / "grant.json"
    client = root / "client.ebo"
    client.write_text("""
pub request(plan) = (kind: "Browser", key: "test", session: plan, state: 0).
pub resume(stage, reply) = reply::value.
""")

    def run(actions, *, path="/card", digest=sha256(HTML).hexdigest(), timeout=5000):
        page = dict(url=url + path, actions=actions)
        plan = dict(engine=engine, viewport=dict(width=400, height=320),
                    timeoutMs=timeout, pages=[page, page])
        document = dict(url=page["url"], get=True, sha256=digest)
        policy.write_text(json.dumps(dict(engine=engine, documents=[document])))
        start = len(server.requests)
        output = subprocess.check_output([
            "ebo", "app", "io", client, json.dumps(plan),
            "--grant", "Browser", "test", policy
        ], timeout=20)
        result = json.loads(output)["result"]
        requests = server.requests[start:]
        if timeout > 1:
            assert len(requests) == 1, requests
            method, target, headers = requests[0]
            assert (method, target) == ("GET", path)
            assert "Authorization" not in headers and "Cookie" not in headers
        assert result["ok"] == (result["error"] == "")
        return result

    result = run([
        dict(op="wait", selector="#ready", timeoutMs=1000),
        dict(op="html", selector="h1"),
        dict(op="attribute", selector="h1", name="missing"),
        dict(op="query", selector=".missing"),
    ])
    assert result["ok"] and len(result["pages"]) == 2, result
    for page in result["pages"]:
        assert page["values"] == [True, '<h1 id="ready">Local</h1>', None, []], page
    for action, expected in [
        (dict(op="query", selector="a..b"), "InvalidSelector"),
        (dict(op="text", selector="h1, input"), "Ambiguous"),
        (dict(op="text", selector="#absent"), "NoMatch"),
        (dict(op="wait", selector="#absent", timeoutMs=50), "Timeout"),
        (dict(op="click", selector="button"), "Unsupported"),
        (dict(op="fill", selector="h1", value="test"), "Unsupported"),
        (dict(op="click", selector="a"), "NavigationDenied"),
    ]:
        result = run([action])
        assert result["error"] == expected, (action, result)
        assert result["at"] == [0, 0] or expected == "NavigationDenied"
    assert run([], digest="0" * 64)["error"] == "DigestMismatch"
    assert run([], path="/redirect")["error"] == "FetchFailed"
    assert run([], timeout=1)["error"] == "Timeout"
    print(f"{engine} passed pinned GET, isolation, DOM, failures and timeouts")


if __name__ == "__main__":
    with HTTPServer(("127.0.0.1", 0), Fixture) as fixture, TemporaryDirectory() as tmp:
        fixture.requests = []
        Thread(target=fixture.serve_forever, daemon=True).start()
        try:
            for name in ("blood", "chromium"):
                check(name, fixture, Path(tmp))
        finally:
            fixture.shutdown()
