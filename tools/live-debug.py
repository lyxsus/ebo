"""Read a private Ebo Live run or benchmark with the existing Eboscope projector."""

import argparse
import hmac
import json
import os
import re
import secrets
import subprocess
import sys
from functools import lru_cache
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SHELL = Path(__file__).with_suffix(".html").read_text()


def read(path, fallback=None):
    if not path.is_file() or path.is_symlink():
        return fallback
    try:
        return json.loads(path.read_text())
    except json.JSONDecodeError:
        return fallback


def events(path):
    if path.is_symlink() or not path.is_file():
        return []
    data = path.read_bytes()
    return [json.loads(row) for row in data[: data.rfind(b"\n") + 1].splitlines()]


def page_reads(path):
    # Never forward model payloads, stored observations or filesystem paths.
    if path.is_symlink() or not path.is_file():
        return
    with path.open("rb") as stream:
        for row in stream:
            if not row.endswith(b"\n") or b'"readPage"' not in row:
                continue
            event = json.loads(row)
            if "readPage" in event:
                page = event["readPage"]
                yield event["turn"], {k: page[k] for k in ("file", "number", "bytes")}


@lru_cache(maxsize=256)
def project(path, size, modified, remote, running):
    try:
        from execution.projection import read_trace

        return read_trace(path, remote, running=running)
    except (ValueError, OSError, ImportError, subprocess.TimeoutExpired) as e:
        return {"error": str(e), "incomplete": True}


def snapshot(directory, remote, links=None):
    suite = read(directory / "suite.json")
    entries = suite["cases"] if suite else [{"id": "", "name": "Research"}]
    rows = []
    for entry in entries:
        key = entry["id"]
        if not re.fullmatch("[A-Za-z0-9_-]*", key):
            raise ValueError("Invalid case ID")
        folder = directory / key
        if folder.is_symlink():
            raise ValueError("Invalid case directory")
        log = events(folder / "progress.ndjson")
        last = log[-1] if log else {"phase": "pending"}
        config = read(folder / "run.json", {})
        grade = read(folder / "grade.json")
        cells = {}
        for e in log:
            if "turn" not in e:
                continue
            cell = cells.setdefault(e["turn"], {})
            cell.update(e)
        for turn, page in page_reads(folder / "events.ndjson"):
            if turn in cells:
                cells[turn].setdefault("reads", []).append(page)
        for turn, cell in cells.items():
            if type(turn) is not int or "source" not in cell:
                continue
            native_turn = cell.get("nativeTurn", turn)
            if type(native_turn) is not int:
                continue
            path = folder / "native" / f"turn-{native_turn}.ndjson"
            if path.is_file() and not path.is_symlink() and not path.parent.is_symlink():
                stat = path.stat()
                view = project(
                    path, stat.st_size, stat.st_mtime_ns, remote, cell["phase"] == "evaluating"
                )
                if view:
                    cell["graph"] = view
                    if links is not None and "error" not in view:
                        key_id = links.setdefault(
                            (key, turn, native_turn), secrets.token_urlsafe(32)
                        )
                        cell["viewer"] = "/graph#" + key_id
        phase = last["phase"]
        if grade:
            phase = grade["status"]
        elif suite and phase == "complete":
            phase = "checking"
        rows.append(
            {
                "id": key,
                "name": entry["name"],
                "phase": phase,
                "grade": grade,
                "prompt": config.get("prompt"),
                "turns": config.get("turns"),
                "feedbackCount": config.get("feedbackCount"),
                "at": last.get("at"),
                "error": last.get("error"),
                "cells": list(cells.values()),
                "watches": [
                    {"at": e["at"], "run": e["run"]}
                    for e in log
                    if e.get("phase") == "watch" and e.get("run")
                ],
                "result": read(folder / "result.json"),
            }
        )
    return {"name": suite["name"] if suite else "Ebo Live", "cases": rows, "suite": bool(suite)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--eboscope", type=Path, default=ROOT.parent / "eboscope")
    parser.add_argument("--remote", type=Path, default=ROOT / "target/release/ebo-remote")
    parser.add_argument("--export", type=Path)
    args = parser.parse_args()
    host = args.eboscope.resolve() / "host"
    if not (host / "execution/projection.py").is_file():
        host = host / "eboscope"
    sys.path.insert(0, str(host))
    if not args.directory.is_dir():
        parser.error("Expected an existing run directory")
    links = {}

    def payload():
        data = snapshot(
            args.directory.resolve(), args.remote.resolve(), None if args.export else links
        )
        return json.dumps(data, separators=(",", ":"))

    if args.export:
        content = re.sub(
            r"/\*DATA\*/\s*null", lambda _: payload().replace("<", r"\u003c"), SHELL, count=1
        )
        with open(args.export, "x", opener=lambda path, flags: os.open(path, flags, 0o600)) as f:
            f.write(content)
        return
    token = secrets.token_urlsafe(32)
    # Use Eboscope's actual read-only tree, lanes and dependency UI. Each
    # opaque link resolves to a single observed turn, never a browser path.
    static = {
        "/graph": ("index.html", "text/html"),
        "/ui.css": ("ui.css", "text/css"),
        "/ui.js": ("ui.js", "text/javascript"),
    }

    def graph_state(auth):
        match = next(
            (pair for pair, cap in links.items() if hmac.compare_digest(auth, "Bearer " + cap)),
            None,
        )
        if not match:
            return None
        key, turn, native_turn = match
        folder = args.directory / key
        path = folder / "native" / f"turn-{native_turn}.ndjson"
        if (
            folder.is_symlink()
            or path.parent.is_symlink()
            or path.is_symlink()
            or not path.is_file()
        ):
            return None
        log = events(folder / "progress.ndjson")
        running = bool(log and log[-1]["phase"] == "evaluating" and log[-1]["turn"] == turn)
        stat = path.stat()
        view = project(path, stat.st_size, stat.st_mtime_ns, args.remote.resolve(), running)
        if not view or "error" in view:
            return None
        return json.dumps(
            {
                "name": f"Ebo Live {key} · Turn {turn}",
                "run": view,
                "status": "running" if running else "replay",
                "follow": running,
                "control": False,
                "canStart": False,
                "canCancel": False,
            }
        )

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            auth = self.headers.get("Authorization", "")
            if not auth.isascii():
                return self.send_error(404)
            if self.path in static:
                file, mime = static[self.path]
                page = (host / "execution" / file).read_text()
            elif self.path == "/state":
                page, mime = graph_state(auth), "application/json"
                if not page:
                    return self.send_error(404)
            elif self.path == "/":
                page, mime = SHELL, "text/html"
            elif self.path == "/snapshot" and hmac.compare_digest(auth, "Bearer " + token):
                page, mime = payload(), "application/json"
            else:
                return self.send_error(404)
            self.send_response(200)
            self.send_header("Content-Type", mime + "; charset=utf-8")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Referrer-Policy", "no-referrer")
            self.send_header(
                "Content-Security-Policy",
                "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'",
            )
            self.end_headers()
            self.wfile.write(page.encode())

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        print(f"http://127.0.0.1:{server.server_port}/#{token}", flush=True)
        server.serve_forever()


if __name__ == "__main__":
    main()
