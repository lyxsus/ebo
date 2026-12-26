"""Package and smoke-test a trusted native Ebo build. Run with Python 3.12+."""

import argparse
import gzip
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from pathlib import Path

import native_paths

ROOT = Path(__file__).resolve().parents[1]


def output(*args, cwd=ROOT):
    return subprocess.check_output(args, cwd=cwd, encoding="utf-8", timeout=60).strip()


def metadata():
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["workspace"]["package"]["version"]
    host = re.search(r"^host: ([a-zA-Z0-9_.-]+)$", output("rustc", "-vV"), re.MULTILINE)
    if not host or not re.fullmatch(r"[0-9][0-9a-zA-Z.+-]*", version):
        raise ValueError("Expected a Rust host triple and Cargo workspace version")
    revision = output("git", "rev-parse", "HEAD")
    dirty = bool(output("git", "--no-optional-locks", "status", "--porcelain", "-unormal"))
    channel = "development"
    if os.environ.get("GITHUB_REF_TYPE") == "tag":
        tag = f"v{version}"
        if (
            os.environ.get("GITHUB_REF_NAME") != tag
            or dirty
            or os.environ.get("GITHUB_SHA") != revision
            or tag not in output("git", "tag", "--points-at", "HEAD").splitlines()
        ):
            raise ValueError(f"Expected a clean checkout tagged {tag}")
        channel = "tagged"
    return {
        "version": version,
        "target": host[1],
        "revision": revision,
        "dirty": dirty,
        "channel": channel,
    }


def package_name(info):
    name = "ebo-" + info["version"]
    if info["channel"] == "development":
        name += "-dev." + info["revision"][:12] + (".dirty" if info["dirty"] else "")
    return name + "-" + info["target"]


def payload(target):
    common = ["LICENSE", "version.json", "include/ebo.h"]
    if target in {"aarch64-apple-darwin", "x86_64-apple-darwin"}:
        return common + ["bin/ebo", "lib/libebo_ffi.dylib"]
    if target in {"aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu"}:
        return common + ["bin/ebo", "lib/libebo_ffi.so"]
    raise ValueError(f"Unsupported native target: {target}")


def check_header(target, path, header):
    """Check the target before either executable can be run, including via translation."""
    arm = target.startswith("aarch64-")
    cli = path == "bin/ebo"
    if target.endswith("-apple-darwin"):
        # Little-endian Mach-O 64, CPU_TYPE_ARM64 or CPU_TYPE_X86_64.
        matches = (
            header[:4] == b"\xcf\xfa\xed\xfe"
            and int.from_bytes(header[4:8], "little") == (0x100000C if arm else 0x1000007)
            and int.from_bytes(header[12:16], "little") == (2 if cli else 6)
        )
    else:
        # ELF64 little-endian. A position-independent CLI also uses ET_DYN.
        matches = (
            header[:7] == b"\x7fELF\x02\x01\x01"
            and int.from_bytes(header[16:18], "little") in ({2, 3} if cli else {3})
            and int.from_bytes(header[18:20], "little") == (183 if arm else 62)
        )
    if len(header) < 32 or not matches:
        raise ValueError(f"Binary header for {path} does not match {target}")


def check_build_paths(prefix, target, build, sysroot=None):
    """Catch known local path prefixes in a candidate without printing their contents."""
    roots = native_paths.roots(ROOT, build, sysroot)
    for path in payload(target):
        if path.startswith(("bin/", "lib/")):
            native_paths.reject_paths((prefix / path).read_bytes(), roots, path)


def archive(prefix, dest, info):
    """Use only the installed payload, with stable paths, times and ownership."""
    name = package_name(info)
    files = payload(info["target"])
    for path in files:
        src = prefix / path
        if src.is_symlink() or not src.is_file() or not src.stat().st_size:
            raise ValueError(f"Missing or invalid installed file: {path}")
        if path.startswith(("bin/", "lib/")):
            with src.open("rb") as binary:
                check_header(info["target"], path, binary.read(32))
    bundle = dest / (name + ".tar.gz")
    with (
        bundle.open("xb") as raw,
        gzip.GzipFile("", "wb", fileobj=raw, mtime=0) as gz,
        tarfile.open(fileobj=gz, mode="w|") as tar,
    ):
        for path in files:
            item = tarfile.TarInfo(f"{name}/{path}")
            item.size = (prefix / path).stat().st_size
            item.mode = 0o755 if path.startswith(("bin/", "lib/")) else 0o644
            with (prefix / path).open("rb") as src:
                tar.addfile(item, src)
    return bundle


def checksum(bundle):
    with bundle.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    return f"{digest}  {bundle.name}\n"


def unpack(bundle, dest):
    sums = bundle.with_name(bundle.name + ".sha256")
    if sums.read_text(encoding="ascii") != checksum(bundle):
        raise ValueError("Archive checksum mismatch")
    shutil.unpack_archive(bundle, dest, filter="data")


def check_macos_library(lib):
    if output("otool", "-D", lib).splitlines()[-1] != "@rpath/libebo_ffi.dylib":
        raise ValueError("Expected @rpath/libebo_ffi.dylib. Rebuild with scripts/build_native.sh")
    exports = set(output("nm", "-gUj", lib).splitlines())
    if not {"_ebo_call_v1", "_ebo_free_v1"}.issubset(exports):
        raise ValueError("Missing public Ebo C interface")


def check_linux_linkage(prefix):
    """Inspect only the two shipped ELF objects. The test host uses $ORIGIN."""
    lib = prefix / "lib/libebo_ffi.so"
    for binary in (prefix / "bin/ebo", lib):
        result = subprocess.run(
            ["readelf", "-dW", binary],
            check=False,
            capture_output=True,
            encoding="utf-8",
            errors="replace",
            env={**os.environ, "LC_ALL": "C"},
            timeout=60,
        )
        if result.returncode or result.stderr or "(NEEDED)" not in result.stdout:
            raise ValueError(f"Cannot confirm ELF dependencies in {binary.name}")
        for line in result.stdout.splitlines():
            if re.search(r"\((RPATH|RUNPATH)\)", line):
                raise ValueError(f"Unexpected ELF search path in {binary.name}")
            if re.search(r"\((NEEDED|SONAME)\).*\[[^]]*/", line):
                raise ValueError(f"Embedded ELF dependency path in {binary.name}")
    symbols = output("nm", "-D", "--defined-only", "--format=posix", lib)
    exports = {row.split()[0] for row in symbols.splitlines() if row.strip()}
    if not {"ebo_call_v1", "ebo_free_v1"}.issubset(exports):
        raise ValueError("Missing public Ebo C interface")
    print("Linux library exports:", *sorted(exports), flush=True)


def smoke(prefix, work):
    """Exercise the unpacked tools away from both the checkout and installer."""
    cli = prefix / "bin/ebo"
    output(cli, "new", "demo", cwd=work)
    output(cli, "test", "demo/main.ebo", cwd=work)
    data = output(
        cli, "run", "--checked", "--json", "--select", "answer", "demo/main.ebo", cwd=work
    )
    if json.loads(data)["values"]["answer"] != 49:
        raise ValueError(f"Unexpected starter result: {data}")
    print("Starter project passed outside checkout (49)", flush=True)

    host = prefix / "bin/embed"
    origin = "@loader_path" if sys.platform == "darwin" else "$ORIGIN"
    flags = ["-L", prefix / "lib", "-lebo_ffi", f"-Wl,-rpath,{origin}/../lib"]
    if sys.platform == "darwin":
        lib = prefix / "lib/libebo_ffi.dylib"
        check_macos_library(lib)
        output("codesign", "--verify", "--strict", lib)
    output(
        "cc",
        "-I",
        prefix / "include",
        ROOT / "integration/general/embed.c",
        *flags,
        "-o",
        host,
        cwd=work,
    )
    host_output = subprocess.check_output(
        [host],
        cwd=work,
        env={"HOME": str(work), "PATH": "/usr/bin:/bin", "EBO_CACHE": "off"},
        text=True,
        timeout=60,
    )
    print("C host:", host_output.strip(), flush=True)
    subprocess.run([cli, "test", "integration/general/cart.ebo"], cwd=ROOT, check=True, timeout=60)
    subprocess.run(
        [sys.executable, "scripts/check_installed.py", cli.parent],
        cwd=ROOT,
        check=True,
        timeout=360,
    )


def package(build, dest, check_paths=False):
    info = metadata()
    payload(info["target"])  # Reject unsupported hosts before invoking the installer.
    name = package_name(info)
    if dest.exists():
        raise FileExistsError(f"Choose a new output directory: {dest}")
    strict = check_paths or info["channel"] == "tagged"
    if strict and sys.platform == "darwin":
        check_macos_library(build / "libebo_ffi.dylib")
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as tmp:
        scratch = Path(tmp)
        prefix = scratch / "installed"
        subprocess.run(
            ["sh", "scripts/install.sh", prefix, build], cwd=ROOT, check=True, timeout=120
        )
        if strict:
            check_build_paths(prefix, info["target"], build, output("rustc", "--print", "sysroot"))
            if info["target"].endswith("-linux-gnu"):
                check_linux_linkage(prefix)
        shutil.copyfile(ROOT / "LICENSE", prefix / "LICENSE")
        (prefix / "version.json").write_text(
            json.dumps(info, indent=2) + "\n", encoding="utf-8", newline="\n"
        )
        ready = scratch / "ready"
        ready.mkdir()
        bundle = archive(prefix, ready, info)
        sums = bundle.with_name(bundle.name + ".sha256")
        sums.write_text(checksum(bundle), encoding="ascii", newline="\n")
        with tempfile.TemporaryDirectory(prefix="ebo unpack ") as temp:
            work = Path(temp)
            unpack(bundle, work)
            smoke(work / name, work)
        ready.rename(dest)
        print((dest / sums.name).read_text(encoding="ascii"), end="")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build", type=Path, default=Path("target/release"))
    parser.add_argument("--check-paths", action="store_true", help="reject embedded build paths")
    parser.add_argument("--out", type=Path, required=True, help="new directory for verified files")
    args = parser.parse_args()
    os.environ["EBO_CACHE"] = "off"
    package(args.build.absolute(), args.out.resolve(), args.check_paths)
