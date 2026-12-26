"""Verify a trusted Linux or macOS distribution using the published install steps."""

import argparse
import ctypes
import hashlib
import json
import platform
import re
import shutil
import stat
import subprocess
import tarfile
import tempfile
from pathlib import Path

import package_native as native


def host_target():
    machine = platform.machine().lower()
    arch = {"arm64": "aarch64", "amd64": "x86_64"}.get(machine, machine)
    suffix = {"Darwin": "apple-darwin", "Linux": "unknown-linux-gnu"}[platform.system()]
    return f"{arch}-{suffix}"


def inspect_archive(folder, target, revision, sha256=None, *, payload_hashes=None):
    """Check identity and the complete file list before the guide extracts anything."""
    bundles = list(folder.glob("ebo-*.tar.gz"))
    if len(bundles) != 1:
        raise ValueError("Expected one native archive")
    bundle = bundles[0]
    sums = bundle.with_name(bundle.name + ".sha256")
    actual = native.checksum(bundle)
    if sums.read_text(encoding="ascii") != actual:
        raise ValueError("Archive checksum mismatch")
    if sha256 is not None and actual.split()[0] != sha256.lower():
        raise ValueError("Archive differs from the independent SHA-256")
    name = bundle.name.removesuffix(".tar.gz")
    expected = {f"{name}/{path}" for path in native.payload(target)}
    with tarfile.open(bundle, "r:gz") as tar:
        for member in tar:
            if member.name not in expected or not member.isfile() or not member.size:
                raise ValueError(f"Unexpected archive member: {member.name}")
            expected.remove(member.name)
            path = member.name.removeprefix(name + "/")
            binary = path.startswith(("bin/", "lib/"))
            if member.mode != (0o755 if binary else 0o644):
                raise ValueError(f"Unexpected permissions for {path}")
            if binary:
                native.check_header(target, path, tar.extractfile(member).read(32))
            if payload_hashes is not None:
                with tar.extractfile(member) as stream:
                    payload_hashes[path] = hashlib.file_digest(stream, "sha256").digest()
        if expected:
            raise ValueError(f"Missing archive members: {sorted(expected)}")
        info = json.load(tar.extractfile(f"{name}/version.json"))
    if (
        info["target"] != target
        or info["channel"] not in {"development", "tagged"}
        or not isinstance(info["dirty"], bool)
        or (info["channel"] == "tagged" and info["dirty"])
        or not re.fullmatch(r"[0-9a-f]{40}", info["revision"])
        or not re.fullmatch(r"[0-9][0-9a-zA-Z.+-]*", info["version"])
        or native.package_name(info) != name
    ):
        raise ValueError(f"Archive does not match the host or manifest: {name}")
    if revision is not None and (info["revision"] != revision or info["dirty"] is not False):
        raise ValueError("Expected the clean workflow revision")
    return bundle, sums, name, info


def check_library(path):
    lib = ctypes.CDLL(str(path))
    lib.ebo_call_v1.argtypes = [ctypes.c_char_p] * 3
    lib.ebo_call_v1.restype = ctypes.c_void_p
    lib.ebo_free_v1.argtypes = [ctypes.c_void_p]
    lib.ebo_free_v1.restype = None
    result = lib.ebo_call_v1(b"pub double(n) = n * 2.", b"double", b"[21]")
    if not result:
        raise ValueError("Missing response from the installed library")
    try:
        if json.loads(ctypes.string_at(result)) != {"ok": 42}:
            raise ValueError("Unexpected response from the installed library")
    finally:
        lib.ebo_free_v1(result)


def check_installed_files(prefix, payload_hashes):
    """Compare the relocated files against the previously verified archive."""
    for name, expected in payload_hashes.items():
        path = prefix / name
        if (
            prefix.is_symlink()
            or path.parent.is_symlink()
            or path.is_symlink()
            or not path.is_file()
        ):
            raise ValueError(f"Expected a regular installed file: {name}")
        allowed = 0o755 if name.startswith(("bin/", "lib/")) else 0o644
        needed = 0o500 if name == "bin/ebo" else 0o400
        mode = stat.S_IMODE(path.stat().st_mode)
        if mode & ~allowed or mode & needed != needed:
            raise ValueError(f"Unexpected installed permissions for {name}")
        with path.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").digest() != expected:
                raise ValueError(f"Installed SHA-256 mismatch for {name}")


def check_version(cli, version, work, env):
    # A loader can warn about a missing weak symbol even when the CLI exits 0.
    for flag in ("--version", "-V"):
        result = subprocess.run(
            [cli, flag], check=False, cwd=work, env=env, capture_output=True, text=True, timeout=15
        )
        if result.returncode or result.stderr or result.stdout != f"ebo {version}\n":
            raise ValueError(
                f"Unexpected ebo {flag} result ({result.returncode}): "
                f"stdout={result.stdout!r}, stderr={result.stderr!r}"
            )


def check(folder, revision, sha256=None):
    target = host_target()
    hashes = {}
    bundle, sums, name, info = inspect_archive(
        folder, target, revision, sha256, payload_hashes=hashes
    )
    print(sums.read_text(encoding="ascii").strip(), flush=True)
    guide = (native.ROOT / "website/guides/install.md").read_text(encoding="utf-8")
    section = guide.split("## Install a native archive\n", 1)[1]
    (commands,) = re.findall(r"^```sh\n(.*?)^```$", section, re.MULTILINE | re.DOTALL)
    with tempfile.TemporaryDirectory(prefix="ebo fresh install ") as tmp:
        work = Path(tmp)
        home = work / "home"
        home.mkdir()
        env = {"HOME": str(home), "PATH": "/usr/bin:/bin", "EBO_CACHE": "off"}
        for file in (bundle, sums):
            shutil.copyfile(file, work / file.name)
        output = subprocess.check_output(
            ["sh", "-eu", "-c", commands], cwd=work, env=env, text=True, timeout=120
        )
        print(output, end="", flush=True)
        for line in [f"ebo {info['version']}", "2/2 passed", "answer = 49"]:
            if line not in output.splitlines():
                raise ValueError(f"Missing guide output: {line}")

        prefix = home / "Ebo tools"
        (work / "unpacked" / name).rename(prefix)
        check_installed_files(prefix, hashes)
        env["PATH"] = str(prefix / "bin")
        check_version(prefix / "bin/ebo", info["version"], work, env)
        data = subprocess.check_output(
            ["ebo", "run", "--checked", "--json", "--select", "answer", "demo/main.ebo"],
            cwd=work,
            env=env,
            timeout=60,
        )
        if json.loads(data)["values"]["answer"] != 49:
            raise ValueError("Relocated CLI failed the starter project")
        library = next(path for path in native.payload(target) if path.startswith("lib/"))
        check_library(prefix / library)
        print(f"{target}: relocated CLI returned 49 and shared library returned 42")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path, help="folder holding one archive and checksum")
    parser.add_argument("--revision", help="require this exact clean source revision")
    parser.add_argument("--sha256", help="digest from an independent trusted record")
    parser.add_argument("--inspect-target", help="inspect for this target without running Ebo")
    args = parser.parse_args()
    if args.inspect_target:
        _, _, _, info = inspect_archive(
            args.folder, args.inspect_target, args.revision, args.sha256
        )
        print(json.dumps(info, sort_keys=True))
    else:
        check(args.folder, args.revision, args.sha256)
