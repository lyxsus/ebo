#!/usr/bin/env python3
"""Build a standalone Ebo registry and exercise it offline and on loopback."""
import argparse
import base64
from copy import deepcopy
from contextlib import contextmanager
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import socket
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread
from urllib.parse import parse_qs, urlsplit

ROOT = Path(__file__).resolve().parents[2]

VERSIONS = {"http": "0.1.0", "json-schema": "0.1.3", "json-fields": "0.1.0", "openapi": "0.3.1", "resources": "0.1.0"}
PACKAGE = "ebo-openapi-" + VERSIONS["openapi"]
SECRETS = {
    "EBO_AUTH_ACCESS": "fixture-access-token",
    "EBO_AUTH_KEY": "fixture+&=?/#",
    "EBO_AUTH_TENANT": "fixture-tenant",
    "EBO_AUTH_BASIC": "alice:fixture-password",
    "EBO_AUTH_COOKIE": "fixture-cookie",
}


def sources(*args, ebo=None):
    env = os.environ.copy()
    if ebo:
        env["EBO_BIN"] = str(ebo.resolve())
    return subprocess.check_output(
        ["sh", ROOT / "integration/registry/sources.sh", *args], env=env, text=True
    ).strip()


def verify(registry):
    sources("verify", registry)


def stage(registry, ebo=None):
    installed = os.environ.get("EBO_REGISTRY") or ROOT.parent / "ebo-registry/registry"
    packages = [f"ebo-{key}/{version}" for key, version in VERSIONS.items()]
    sources("subset", installed, registry, *packages, ebo=ebo)


@contextmanager
def service():
    records = []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def serve(self):
            url = urlsplit(self.path)
            query = parse_qs(url.query, keep_blank_values=True)
            payload = self.rfile.read(int(self.headers.get("Content-Length", 0)))
            records.append((self.command, url.path, query, self.headers, payload))
            code = 200
            data = {"ok": True}
            if url.path == "/list":
                token = query.get("after", [None])[0]
                data = {
                    None: {"rows": [1, 2], "next": "a?x=2&b=2 é#"},
                    "a?x=2&b=2 é#": {"rows": [3], "next": "last"},
                    "last": {"rows": [4], "next": None},
                }.get(token, {})
            elif url.path == "/numbers":
                start = int(query["start"][0])
                data = {"rows": [start, start + 1], "more": start < 2}
            elif url.path == "/sparse":
                page = int(query["page"][0])
                data = {"rows": [] if page == 1 else [2], "meta": {"page": page, "size": 1, "total": 2}}
            elif url.path == "/redirect":
                code = 307
            elif url.path == "/lost":
                self.connection.shutdown(socket.SHUT_RDWR)
                self.connection.close()
                return
            elif url.path == "/upload":
                data = {"ok": True, "size": len(payload)}
            elif self.command == "DELETE":
                code = 204
            elif self.command != "GET":
                code = 201
                data = json.loads(payload)
            self.send_response(code)
            if code == 307:
                self.send_header("Location", "/must-not-follow")
            self.send_header("Set-Cookie", "session=fixture-cookie")
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.end_headers()
            if code != 204:
                self.wfile.write(json.dumps(data).encode())

        do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = serve

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        worker = Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}", records
        finally:
            server.shutdown()
            worker.join()


def contract(server):
    def content(schema):
        return {"content": {"application/json": {"schema": schema}}}

    def query(name, kind):
        return {"name": name, "in": "query", "schema": {"type": kind}}

    def get(name, schema, params=()):
        return {"get": {"operationId": name, "parameters": list(params),
                        "responses": {"200": content(schema)}}}

    items = {"type": "object", "required": ["rows"], "properties": {
        "rows": {"type": "array", "items": {"type": "integer"}},
        "next": {"type": ["string", "null"]}, "more": {"type": "boolean"}}}
    product = {"type": "object", "required": ["weight"], "additionalProperties": False,
               "properties": {"weight": {"type": "number", "multipleOf": 0.1}}}
    ok = {"type": "object", "required": ["ok"]}
    paths = {
        "/list": get("list", items, [query("after", "string"), query("limit", "integer")]),
        "/numbers": get("numbers", items, [query("start", "integer")]),
        "/sparse": get("sparse", items, [query("page", "integer")]),
        "/basic": get("basic", ok),
        "/redirect": get("redirect", ok),
        "/items": {},
        "/upload": {"post": {
            "operationId": "upload", "responses": {"200": content(ok)},
            "requestBody": {"required": True, "content": {
                "application/octet-stream": {"schema": {"type": "string", "format": "binary"}}
            }},
        }},
    }
    paths["/basic"]["get"]["security"] = [{"Basic": []}]
    for verb in ("POST", "PUT", "PATCH", "DELETE"):
        op = {"operationId": verb.lower()}
        if verb == "DELETE":
            op["responses"] = {"204": {"description": "Deleted"}}
        else:
            op["requestBody"] = dict(content(product), required=True)
            op["responses"] = {"201": content(product)}
        paths["/items"][verb.lower()] = op
    paths["/lost"] = {"post": dict(paths["/items"]["post"], operationId="lost")}
    return {
        "openapi": "3.1.1", "servers": [{"url": server}], "paths": paths,
        "components": {"securitySchemes": {
            "Access": {"type": "http", "scheme": "bearer"},
            "Basic": {"type": "http", "scheme": "basic"},
            "Key": {"type": "apiKey", "in": "query", "name": "key"},
            "Tenant": {"type": "apiKey", "in": "header", "name": "X-Tenant"},
            "Cookie": {"type": "apiKey", "in": "cookie", "name": "session"},
        }},
        "security": [{"Access": [], "Key": [], "Tenant": [], "Cookie": []}],
    }


def program(server):
    literal = json.dumps(json.dumps(contract(server)))
    template = r'''...std::prelude.
...std::json.
api = packages::openapi.
contract = api::parseDocument(CONTRACT).
selection(id) = api::operation(contract,id).
empty = parseJson("{}").
refs = (Access:"EBO_AUTH_ACCESS",Tenant:"EBO_AUTH_TENANT",Cookie:"EBO_AUTH_COOKIE",Key:"EBO_AUTH_KEY").
options = (body:(weight:1.5),ifMatch:"\"rev-1\"",idempotencyKey:"shop-42").
proposal(op) = if(op::method=="GET",api::plan(op,empty),
    api::planWrite(op,empty,if(op::method=="DELETE",(ifMatch:"*"),options))).
propose(id) = {
    op = selection(id).
    api::grant(op,proposal(op),if(id=="basic",(Basic:"EBO_AUTH_BASIC"),refs))::grant
}.
submit(id) = {
    op = selection(id).
    api::send(op,proposal(op))
}.
cursor = (kind:"cursor",parameter:"after",rows:["rows"],next:["next"],maxPages:5,maxRows:20).
numbers = (kind:"offset",parameter:"start",rows:["rows"],more:["more"],maxPages:4,maxRows:8).
read = selection("list").
numbered = selection("numbers").
grants = [api::pageGrant(read,(limit:2),cursor,refs)::grant,
    api::pageGrant(numbered,(start:0),numbers,refs)::grant,
    propose("basic"),propose("post"),propose("put"),propose("patch"),propose("delete"),propose("redirect"),propose("lost")].
numberPolicy = (kind:"page",parameter:"page",rows:["rows"],maxPages:3,maxRows:4,
    pageInfo:(current:["meta","page"],size:["meta","size"],total:["meta","total"])).
sparseGrant = api::pageGrant(selection("sparse"),(page:1),numberPolicy,refs)::grant.
sparse = api::fetchPages(selection("sparse"),(page:1),numberPolicy).
uploadOp = selection("upload").
uploadPlan = api::planWrite(uploadOp,empty,(bodyBase64:"AP+AAGE=",ifNoneMatch:"*")).
uploadGrant = api::grant(uploadOp,uploadPlan,refs)::grant.
upload = api::send(uploadOp,uploadPlan).
pub decode(text) = api::parseDocument(text).
pub inspect(cases) = [api::operation(c,"listOffers")::tag for c in cases].
pages = api::fetchPages(read,(limit:2),cursor).
offsets = api::fetchPages(numbered,(start:0),numbers).
basic = submit("basic").
post = toJson(submit("post")).
put = toJson(submit("put")).
patch = toJson(submit("patch")).
deletion = submit("delete").
redirect = submit("redirect").
lost = submit("lost").
duplicate = [submit("post"),submit("post")].
pub test_registry() = selection("list")::tag=="Operation" & api::plan(selection("post"),empty)::tag=="Refused".
'''
    return template.replace("CONTRACT", literal)


def malformed():
    doc = json.loads((ROOT / "integration/openapi/shop.json").read_text())
    bad = []

    def change(path, values):
        for value in values:
            other = deepcopy(doc)
            parent = other
            for k in path[:-1]:
                parent = parent[k]
            parent[path[-1]] = value
            bad.append(other)

    route = ["paths", "/shops/{shop}/offers", "get"]
    values = [None, 1, [], {}]
    for k in ("paths", "servers", "components", "openapi"):
        change([k], values)
    change(["security"], [None, 1, {}, [None]])
    for k in ("operationId", "parameters", "responses", "servers", "requestBody"):
        change(route + [k], values)
    for k in ("name", "in", "required", "schema"):
        change(route + ["parameters", 0, k], values if k != "schema" else [None, 1, []])
    for k in ("properties", "required", "type", "$ref", "minimum", "allOf", "maxLength", "enum"):
        change(["components", "schemas", "Offer", k], [None, "bad", 1 if k == "properties" else {}])
    return bad


def qualify(ebo, work, registry, server, records):
    consumer = work / "consumer"
    consumer.mkdir()
    (consumer / "package.ebo").write_text(
        ':: = <ebo:project/>.\nproject: Package { name "sample"; version "0.1.0"; '
        'edition "2027"; entry "main.ebo" }.\n'
    )
    env = {k: v for k, v in os.environ.items() if not k.startswith("EBO_AUTH_")}
    env.update(EBO_REGISTRY=str(registry), NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")

    def call(*args, fail=None, secrets=False, cwd=consumer):
        result = subprocess.run(
            [str(ebo), *args], cwd=cwd, capture_output=True, text=True,
            env={**env, **(SECRETS if secrets else {})}, timeout=240,
        )
        combined = result.stdout + result.stderr
        for secret in (*SECRETS.values(), base64.b64encode(SECRETS["EBO_AUTH_BASIC"].encode()).decode()):
            assert secret not in combined, "credential in CLI result"
        if fail:
            assert result.returncode and fail in combined, (args, combined[:800])
        else:
            assert result.returncode == 0, (args, combined[:1200])
        return result.stdout

    assert "--http-grants" in call("run", "--help"), "build the workspace Ebo CLI first"
    call("add", "openapi", "--source", "pkg:ebo-openapi", "--version", "^0.3")
    (consumer / "main.ebo").write_text(program(server))
    call("package", "fetch", "--offline", "main.ebo")
    call("check", "--locked", "--offline", "main.ebo")
    assert "1/1 passed" in call("test", "main.ebo")
    assert not records
    cases = malformed()
    (consumer / "malformed.json").write_text(json.dumps(cases))
    tags = json.loads(call("apply", "main.ebo", "inspect", "@malformed.json"))
    assert tags == ["Refused"] * len(cases)
    for raw, reason in [
        ("a: 1\na: 2", "repeats the key"),
        ("a: &secret 1\nb: *secret", "unsupported YAML scalar"),
        ("a: !unsafe 1", "unsupported YAML scalar"),
        ("x: 1\n---\ny: 2", "multiple YAML documents"),
        ("x:\n  a: 1\n b: 2", "inconsistent YAML indentation"),
        ("x: [1,2", "expected one complete YAML document"),
    ]:
        call("apply", "main.ebo", "decode", json.dumps([raw]), fail=reason)
    print(f"Fresh offline consumer and {len(cases)} contract refusals passed", flush=True)

    def run(name, grants=None, fail=None, secrets=True, extra=()):
        flags = []
        if grants is not None:
            (consumer / "grants.json").write_text(json.dumps(grants))
            flags = ["--http-grants", "grants.json"]
        output = call("run", "--json", "--locked", "--offline", "--select", name,
                      *flags, *extra, "main.ebo", fail=fail, secrets=secrets)
        if not fail:
            value = json.loads(output)["values"][name]
            return json.loads(value) if isinstance(value, str) else value

    grants = run("grants", secrets=False)
    assert len(grants) == 9 and not records
    assert [g["method"] for g in grants] == ["GET"] * 3 + ["POST", "PUT", "PATCH", "DELETE", "GET", "POST"]
    assert all(urlsplit(g["url"]).netloc == urlsplit(server).netloc for g in grants)
    assert grants[3]["bodySha256"] == hashlib.sha256(b'{"weight":1.5}').hexdigest()
    for index, name in enumerate(("pages", "offsets", "basic", "post", "put", "patch", "deletion", "redirect")):
        grant = grants[index]
        result = run(name, [grant])
        if name in ("pages", "offsets"):
            assert result["rows"] == ([1, 2, 3, 4] if name == "pages" else [0, 1, 2, 3]), result
            assert result["coverage"]["tag"] == "Complete"
            assert all(p["ontology"] == result["ontology"]["iri"] for p in result["pages"])
        elif name == "deletion":
            assert result["tag"] == "NoContent"
        elif name == "redirect":
            assert result["tag"] == "HttpError" and result["status"] == 307
        else:
            assert result["tag"] == "Valid" and result["ontology"]["tag"] == "Ontology"
            if name != "basic":
                assert result["value"] == {"weight": 1.5}, result["value"]
        print(f"{name} passed", flush=True)

    sparse = run("sparse", [run("sparseGrant", secrets=False)])
    assert sparse["rows"] == [2] and sparse["coverage"]["reason"] == "ProjectionGap"
    assert sparse["coverage"]["pages"] == 2 and sparse["coverage"]["tag"] == "Partial"
    upload = run("uploadGrant", secrets=False)
    raw = bytes.fromhex("00ff800061")
    assert upload["bodySha256"] == hashlib.sha256(raw).hexdigest()
    assert "AP+AAGE=" not in json.dumps(upload)
    uploaded = run("upload", [upload])
    assert uploaded["tag"] == "Valid" and uploaded["value"] == {"ok": True, "size": len(raw)}
    assert records[-1][0:2] == ("POST", "/upload") and records[-1][4] == raw
    assert len(records) == 14 and not any(r[1] == "/must-not-follow" for r in records)
    for method, path, query, headers, body in records:
        assert "ebo-request-id" not in headers
        if path == "/basic":
            assert headers["Authorization"] == "Basic " + base64.b64encode(SECRETS["EBO_AUTH_BASIC"].encode()).decode()
        else:
            assert query["key"] == [SECRETS["EBO_AUTH_KEY"]]
            assert headers["Authorization"] == "Bearer " + SECRETS["EBO_AUTH_ACCESS"]
            assert headers["X-Tenant"] == SECRETS["EBO_AUTH_TENANT"]
            assert headers["Cookie"] == "session=" + SECRETS["EBO_AUTH_COOKIE"]
        if path == "/upload":
            assert headers["If-None-Match"] == "*" and headers["Content-Type"] == "application/octet-stream"
        elif method in ("POST", "PATCH", "PUT"):
            assert headers["If-Match"] == '"rev-1"' and headers["Idempotency-Key"] == "shop-42"
            assert headers["Content-Type"] == "application/json" and json.loads(body) == {"weight": 1.5}
    before = len(records)
    denied = "does not match the next host grant"
    post = grants[3]
    for changed in ({"url": server + "/other"}, {"method": "PUT"}, {"bodySha256": "0" * 64},
                    {"headers": []}, {"requestId": "0" * 64}):
        run("post", [dict(post, **changed)], fail=denied)
    run("post", [post], fail="missing or invalid host credential", secrets=False)
    run("post", [post], fail="cannot be combined", extra=("--allow-net",))
    run("post", fail="needs --http-grants", extra=("--allow-net",))
    run("post", [grants[4], post], fail=denied)
    run("post", [dict(post, url="http://example.invalid/items")], fail="invalid HTTP grant")
    assert len(records) == before
    run("duplicate", [post], fail=denied)
    assert len(records) == before + 1
    run("lost", [grants[8]], fail="outcome unknown")
    assert len(records) == before + 2
    assert len([r for r in records if r[1] == "/lost"]) == 1
    print("Grant boundaries, single-use writes and lost responses passed", flush=True)
    return len(records)


def main():
    if not __debug__:
        raise SystemExit("Run the release checks with Python assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ebo", type=Path, default=ROOT / "target/debug/ebo")
    parser.add_argument("--output", type=Path, help="add immutable versions to a local registry")
    args = parser.parse_args()
    dest = args.output.absolute() if args.output else None
    with TemporaryDirectory(prefix="ebo-openapi-", dir=dest.parent if dest else None) as temp:
        work = Path(temp)
        registry = work / "registry"
        stage(registry, args.ebo)
        verify(registry)
        with service() as (server, records):
            requests = qualify(args.ebo.resolve(), work, registry, server, records)
        verify(registry)
        checksum = sources("release", registry, PACKAGE, *([dest] if dest else []), ebo=args.ebo)
        print(json.dumps({"versions": VERSIONS, "loopbackRequests": requests,
                          "archiveSha256": checksum, "registry": str(dest) if dest else None}))


if __name__ == "__main__":
    main()
