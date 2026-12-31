"""Compare two EBO_SEMANTIC_AUDIT files, pairing only identical program sites."""

import argparse
from collections import Counter
import json
from pathlib import Path


def validate(path, site, row):
    _, key = site
    binding = key.startswith("binding:")
    if not binding and not key.startswith("call:"):
        raise ValueError(f"{path} unexpected site {site}")

    def require(field, count=1):
        if len(row.get(field, [])) != count:
            raise ValueError(f"{path} {site} requires {count} {field} values")

    require("typeStatus")
    if row["typeStatus"][0] not in ("Inferred", "Unknown"):
        raise ValueError(f"{path} invalid type status at {site}")
    inferred = row["typeStatus"] == ["Inferred"]
    require("typeReason", int(not inferred))
    if row.get("conditionalSignature") and (not binding or inferred):
        raise ValueError(f"{path} conditional type counted as inferred at {site}")

    if binding:
        require("name")
        require("signatureText", int(inferred))
        return

    require("targetStatus")
    target = row["targetStatus"][0]
    if target not in ("Resolved", "OpenSet", "Unknown") or (
        bool(row.get("possibleTarget")) != (target != "Unknown")
    ):
        raise ValueError(f"{path} inconsistent dispatch evidence at {site}")
    known = bool(row.get("mayEffect"))
    unresolved = bool(row.get("unknownEffectAt"))
    statuses = (("NoKnownEffect", "Unknown"), ("Possible", "OpenSet"))
    if row.get("effectStatus") != [statuses[known][unresolved]]:
        raise ValueError(f"{path} inconsistent effect evidence at {site}")
    if row.get("effectParameter") and not unresolved:
        raise ValueError(f"{path} effect parameter without unresolved origin at {site}")


def load(path):
    entries = json.loads(path.read_text())
    if not entries:
        raise ValueError(f"{path} is empty")
    digests, sites = {}, {}
    for entry, (digest, rows) in entries.items():
        digests[entry] = digest
        for key, row in rows.items():
            site = entry, key
            validate(path, site, row)
            sites[site] = row
    return digests, sites


def edges(rows, key):
    return {(site, value) for site, row in rows.items() for value in row.get(key, [])}


def compare(before, after, details):
    old_files, old = load(before)
    files, new = load(after)
    for entry in sorted(files.keys() | old_files.keys()):
        if files.get(entry) != old_files.get(entry):
            raise ValueError(f"entry or source digest changed for {entry}")
    unmatched = old.keys() ^ new.keys()
    if unmatched:
        raise ValueError(f"unmatched site {min(unmatched)}")
    for site in new:
        if old[site].get("name") != new[site].get("name"):
            raise ValueError(f"binding changed at {site}")
    print(len(files), "entry hashes and", len(new), "sites match")
    for group, field in (
        ("binding", "typeStatus"),
        ("call", "typeStatus"),
        ("call", "targetStatus"),
        ("call", "effectStatus"),
    ):
        counts = Counter(
            (old[site][field][0], row[field][0])
            for site, row in new.items()
            if site[1].startswith(group + ":")
        )
        print(group, field, sum(counts.values()))
        for (left, right), n in sorted(counts.items()):
            print(f"  {left} -> {right}  {n}")

    for key in ("signatureText", "possibleTarget", "mayInvokeCallback", "mayEffect", "unknownEffectAt"):
        a, b = edges(old, key), edges(new, key)
        print(f"{key}  {len(a)} -> {len(b)}  (+{len(b - a)} -{len(a - b)})")
        if details:
            for marker, changes in [("-", a - b), ("+", b - a)]:
                for site, value in sorted(changes):
                    print(" ", marker, *site, *new[site].get("name", []), value)

    missing = [
        row for (_, key), row in new.items()
        if key.startswith("binding:") and row["typeStatus"] == ["Unknown"]
    ]
    blockers = Counter(row["typeReason"][0] for row in missing)
    print("Most common first unresolved constraints")
    for reason, n in blockers.most_common(12):
        print(f"  {n:4}  {reason}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--details", action="store_true", help="Show each added or removed edge")
    args = parser.parse_args()
    try:
        compare(args.before, args.after, args.details)
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as error:
        parser.error(str(error))
