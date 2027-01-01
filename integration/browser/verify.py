#!/usr/bin/env python3
"""Exercise ebo app io with both browser grants. Requires Pillow and ebo on PATH."""

import argparse
from base64 import b64decode
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path
from statistics import median
from subprocess import check_output
from tempfile import TemporaryDirectory
from time import perf_counter

from PIL import Image, ImageChops

ROOT = Path(__file__).resolve().parents[2]
DEMO = Path("integration/browser")


def image(shot, size, output=None):
    raw = b64decode(shot["base64"], validate=True)
    assert sha256(raw).hexdigest() == shot["sha256"], "incorrect PNG digest"
    with Image.open(BytesIO(raw)) as png:
        assert png.format == "PNG" and png.size == size == (shot["width"], shot["height"])
        pixels = png.convert("RGB")
    if output:
        output.write_bytes(raw)
    return pixels


def match(a, b):
    """Fraction of pixels whose largest RGB channel difference is at most 12."""
    assert a.size == b.size
    r, g, blue = ImageChops.difference(a, b).split()
    histogram = ImageChops.lighter(ImageChops.lighter(r, g), blue).histogram()
    return sum(histogram[:13]) / sum(histogram)


def check_page(page, size, output, prefix):
    assert (page["title"], page["state"], page["count"]) == ("Ebo", "saved", 2)
    view = image(page["viewport"], size, output and output / f"{prefix}-viewport.png")
    card = image(page["card"], (280, 160), output and output / f"{prefix}-card.png")
    assert view.getpixel((5, 5)) == (250, 246, 237), "page background"
    assert card.getpixel((12, 45)) == (20, 55, 71), "card background"
    assert card.getpixel((246, 34)) == (121, 237, 190), "saved indicator"
    assert match(card, view.crop((20, 20, 300, 180))) >= 0.999, "element crop"
    return view, card


def trial(engine, size, count, log):
    width, height = size
    payload = dict(engine=engine, width=width, height=height, pages=count)
    command = ["ebo", "app", "io", DEMO / "demo.ebo", json.dumps(payload)]
    grant = ["--grant", "Browser", "demo", DEMO / f"{engine}.json"]
    start = perf_counter()
    live = check_output([*command, *grant, "--record", log], cwd=ROOT, timeout=60)
    seconds = perf_counter() - start
    result = json.loads(live)["result"]
    assert result["ok"] is True, str(result)[:500]
    assert result["engine"] == engine and result["version"]
    if engine == "blood":
        assert result["version"] == "0.1.13"
    assert len(result["pages"]) == count
    replay = check_output([*command, "--replay", log], cwd=ROOT, timeout=60)
    assert live == replay, f"replay differed for {payload}"
    return result, seconds


def measure(engine, size, output):
    prefix = f"{engine}-{size[0]}x{size[1]}"
    samples = {1: [], 4: []}
    receipts = {}
    reference = None
    with TemporaryDirectory() as tmp:
        for repeat in range(3):
            for count, times in samples.items():
                log = Path(tmp) / f"{repeat}-{count}.jsonl"
                result, elapsed = trial(engine, size, count, log)
                times.append(elapsed)
                digest = sha256(log.read_bytes()).hexdigest()
                assert digest == receipts.setdefault(count, digest), (
                    f"receipt changed for {prefix}, {count} pages, trial {repeat + 1}"
                )
                for page in result["pages"]:
                    pictures = check_page(page, size, output if reference is None else None, prefix)
                    if reference is None:
                        reference = pictures
                    else:
                        assert pictures == reference, f"render changed for {prefix}"
    cold, four = median(samples[1]), median(samples[4])
    print(f"{prefix} {result['version']}  1 page {cold:.3f}s  4 pages {four:.3f}s  "
          f"shared process {four / 4:.3f}s/page including startup  receipts and replay exact")
    return reference


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, help="keep one PNG pair per engine and viewport")
    output = parser.parse_args().out
    if output:
        output.mkdir(parents=True, exist_ok=True)
    for size in [(400, 320), (800, 480)]:
        blood = measure("blood", size, output)
        chromium = measure("chromium", size, output)
        for name, left, right in zip(("viewport", "card"), blood, chromium):
            score = match(left, right)
            print(f"{size[0]}x{size[1]} {name}  {score:.2%} of pixels within 12 per channel")
            assert score >= 0.97, f"{name} images diverged"


if __name__ == "__main__":
    main()
