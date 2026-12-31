#!/usr/bin/env python3
"""Exercise the standalone OpenAPI package against Crux's synthetic host."""
import argparse
from contextlib import contextmanager
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
from tempfile import TemporaryDirectory
import time

from qualify import ROOT, VERSIONS, stage, verify

# These are the synthetic host's public reference slugs, not production data.
SLUGS = {
    "categories": "platform-provider", "countries": "canada", "industries": "education",
    "organizations": "catalog-vendor", "people": "example-person",
    "partner-programs": "vendor-program", "tags": "analytics",
}


@contextmanager
def synthetic(binary, work):
    env = {k: v for k, v in os.environ.items() if not k.startswith("CRUX_")}
    secret = secrets.token_hex(24)
    env.update(CRUX_DEV_API_KEY=secret, CRUX_PORT="0")
    log = work / "crux.log"
    started = time.time()
    with log.open("w") as out:
        server = subprocess.Popen([str(binary), "--synthetic-fixture"], env=env, cwd=work,
                                  stdout=out, stderr=out)
    try:
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline and server.poll() is None:
            match = re.search(r"listening on 127\.0\.0\.1:(\d+)", log.read_text())
            if match:
                yield int(match[1]), secret
                return
            time.sleep(0.1)
        raise RuntimeError("Crux synthetic host did not start: " + log.read_text()[:500])
    finally:
        if server.poll() is None:
            server.terminate()
            try:
                server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
        # Crux creates a fresh disposable TempDir under /tmp on this launch.
        store = re.search(r"^Crux synthetic fixture store: (/tmp/crux-rest-synthetic-[a-zA-Z0-9]+)$",
                          log.read_text(), flags=re.M)
        if store:
            root = Path(store[1])
            if root.is_dir() and not root.is_symlink() and root.stat().st_ctime >= started:
                shutil.rmtree(root)


def get(port, path):
    http = HTTPConnection("127.0.0.1", port, timeout=15)
    try:
        http.request("GET", path)
        r = http.getresponse()
        return r.status, json.loads(r.read())
    finally:
        http.close()


def inputs(path):
    if "{identifier}" in path:
        return {"identifier": SLUGS[path.split("/")[3]]}
    if path == "/api/v1/partner-programs/":
        return {"company": "catalog-vendor"}
    return {}


def program(doc, origin, cases):
    source = r'''...std::prelude.
...std::json.
api = packages::openapi.
doc = api::parseDocument(DOC_TEXT).
origin = ORIGIN_TEXT.
cases = parseJson(CASE_TEXT).
op(c) = api::operationAtOrigin(doc,"GET",c::path,origin).
auth(c) = if(c::path=="/health",parseJson("{}"),(ApiKeyAuth:"EBO_AUTH_CRUX")).
review(c) = {
    selected = op(c).
    request = api::plan(selected,c::inputs).
    proposed = api::grant(selected,request,auth(c)).
    if(proposed::tag!="Proposed",proposed,{
        again = api::operationAt(api::exportOperation(selected),"GET",c::path).
        (path:c::path,grant:proposed::grant,roundtrip:again::tag,
            sameSecurity:again::security==selected::security,
            sameUrl:api::plan(again,c::inputs)::url==request::url)
    })
}.
inspect = map(review,cases).
acquire(c) = {
    selected = op(c).
    request = api::plan(selected,c::inputs).
    obs = api::send(selected,request).
    if(obs::tag!="Valid",(path:c::path,reply:obs),{
        root = api::field(obs,[]).
        (path:c::path,status:obs::provenance::status,ontology:obs::ontology::iri,
            declared:count(obs::ontology::terms),semantic:obs::semantic,structural:obs::structural,
            same:root::value==obs::value,requestId:obs::provenance::requestId,value:obs::value)
    })
}.
results = toJson(map(acquire,cases)).
catalog = api::operationAtOrigin(doc,"GET","/api/v1/organizations/",origin).
start = (page:1,per_page:1).
policy = (kind:"page",parameter:"page",rows:["data"],maxRows:100,maxPages:100,
    pageInfo:(current:["meta","page"],size:["meta","perPage"],total:["meta","total"])).
catalogGrant = api::pageGrant(catalog,start,policy,(ApiKeyAuth:"EBO_AUTH_CRUX"))::grant.
batch = api::fetchPages(catalog,start,policy).
summary = (coverage:batch::coverage,info:[p::pageInfo for p in batch::pages],
    receipts:[p::provenance::url for p in batch::pages],slugs:[v::slug for v in batch::rows]).
'''
    return source.replace("DOC_TEXT", json.dumps(json.dumps(doc))).replace(
        "ORIGIN_TEXT", json.dumps(origin)).replace("CASE_TEXT", json.dumps(json.dumps(cases)))


def exercise(ebo, registry, work, port, key):
    status, doc = get(port, "/openapi.json")
    assert status == 200 and doc["servers"] == [{"url": "/"}]
    assert get(port, "/docs/json") == (200, doc)
    assert get(port, "/api/v1/organizations/")[0] == 401
    paths = sorted(doc["paths"])
    assert len(paths) == 18 and all(list(doc["paths"][p]) == ["get"] for p in paths)
    origin = f"http://127.0.0.1:{port}"
    cases = [{"path": path, "inputs": inputs(path)} for path in paths]
    (work / "package.ebo").write_text(
        ':: = <ebo:project/>.\nproject: Package { name "crux-check"; version "0.1.0"; '
        'edition "2027"; entry "main.ebo" }.\n'
    )
    (work / "main.ebo").write_text(program(doc, origin, cases))
    env = dict(os.environ, EBO_REGISTRY=str(registry), NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
    env.pop("EBO_AUTH_CRUX", None)

    def command(*args, credential=None):
        run_env = dict(env)
        if credential:
            run_env["EBO_AUTH_CRUX"] = credential
        answer = subprocess.run([str(ebo), *args], cwd=work, env=run_env, timeout=480,
                                text=True, capture_output=True)
        assert key not in answer.stdout + answer.stderr
        assert answer.returncode == 0, (args, answer.stderr[:1500])
        return answer.stdout

    def run(name, grants=None):
        args = ["run", "--select", name, "--json", "--locked", "--offline"]
        if grants is not None:
            (work / "grants.json").write_text(json.dumps(grants))
            args.extend(["--http-grants", "grants.json"])
        data = command(*args, "main.ebo", credential=key if grants is not None else None)
        return json.loads(data)["values"][name]

    command("add", "openapi", "--source", "pkg:ebo-openapi", "--version", "^0.3")
    command("package", "fetch", "--offline", "main.ebo")
    lock = (work / "package.lock.ebo").read_text()
    for name, version in VERSIONS.items():
        assert f'"pkg:ebo-{name}@{version}"' in lock, f"Crux verifier resolved unexpected {name} version"
    reviewed = run("inspect")
    grants = []
    for case, item in zip(cases, reviewed):
        assert item.get("roundtrip") == "Operation" and item["sameSecurity"] and item["sameUrl"], str(item)[:600]
        path = case["path"]
        grant = item["grant"]
        url = origin + path.replace("{identifier}", case["inputs"].get("identifier", ""))
        if "company" in case["inputs"]:
            url += "?company=catalog-vendor"
        assert grant["url"] == url and grant["method"] == "GET" and not grant["headers"]
        assert grant["credentials"] == ([] if path == "/health" else [
            {"env": "EBO_AUTH_CRUX", "kind": "header", "name": "x-api-key"}
        ])
        grants.append(grant)
    assert len(grants) == 18
    print("Crux active contract, round trips and exact grants passed", flush=True)
    answers = json.loads(run("results", grants))
    assert len(answers) == 18
    bad = [a for a in answers if "reply" in a]
    assert not bad, str(bad)[:1800]
    assert len({a["ontology"] for a in answers}) == 18
    for grant, result in zip(grants, answers):
        assert result["status"] == 200 and result["requestId"] == grant["requestId"]
        assert result["declared"] > 0 and result["structural"] == "Validated" and result["same"]
        assert result["semantic"] == "Unmapped"
    values = {r["path"]: r["value"] for r in answers}
    assert values["/health"]["status"] == "ok"
    for resource, slug in SLUGS.items():
        base = f"/api/v1/{resource}/"
        assert values[base]["data"][0]["slug"] == slug
        assert values[base + "{identifier}"]["data"]["slug"] == slug
    assert values["/api/v1/organizations/{identifier}/key-people"]["data"][0]["slug"] == SLUGS["people"]
    assert values["/api/v1/partner-directory/"]["data"][0]["organization"]["keyPeople"][0]["slug"] == SLUGS["people"]
    assert values["/api/v1/organizations/sitemap"]["data"][0]["slug"] == SLUGS["organizations"]
    pagination = run("catalogGrant")
    assert pagination["url"] == origin + "/api/v1/organizations/?page=1&per_page=1"
    assert pagination["method"] == "GET" and not pagination["headers"]
    assert pagination["credentials"] == [{"env": "EBO_AUTH_CRUX", "kind": "header", "name": "x-api-key"}]
    assert pagination["continuation"]["parameter"] == "page"
    summary = run("summary", [pagination])
    total = values["/api/v1/organizations/"]["meta"]["total"]
    assert [x["current"] for x in summary["info"]] == list(range(1, total + 1))
    assert all(x["size"] == 1 and x["total"] == total for x in summary["info"])
    assert summary["receipts"] == [
        f"{origin}/api/v1/organizations/?page={page}&per_page=1" for page in range(1, total + 1)
    ]
    assert summary["slugs"][0] == SLUGS["organizations"]
    assert summary["coverage"]["reason"] == ("End" if len(summary["slugs"]) == total else "ProjectionGap")
    return {"operations": len(answers), "authenticated": len(grants) - 1, "ontologies": len(answers),
            "catalog": summary["coverage"]}


def main():
    if not __debug__:
        raise SystemExit("Run the release checks with Python assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ebo", type=Path, default=ROOT / "target/debug/ebo")
    parser.add_argument("--crux", type=Path, default=ROOT.parent / "crux/host/nexus-api/target/debug/crux-nexus-api")
    parser.add_argument("--registry", type=Path)
    args = parser.parse_args()
    with TemporaryDirectory(prefix="ebo-crux-test-") as directory:
        work = Path(directory)
        registry = args.registry.resolve() if args.registry else work / "registry"
        if not args.registry:
            stage(registry, args.ebo)
        verify(registry)
        with synthetic(args.crux.resolve(), work) as (port, key):
            result = exercise(args.ebo.resolve(), registry, work, port, key)
        print(json.dumps(result))


if __name__ == "__main__":
    main()
