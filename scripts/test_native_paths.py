"""Exercise native path remapping on tiny Rust fixtures, without building Ebo."""

import hashlib
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import native_paths
import package_native as native

LIB = "libebo_ffi.dylib" if sys.platform == "darwin" else "libebo_ffi.so"
SOURCE = """
include!(concat!(env!("OUT_DIR"), "/generated.rs"));
include!(concat!(env!("CARGO_HOME"), "/registry/dependency.rs"));
#[unsafe(no_mangle)]
pub extern "C" fn probe() -> i32 {
    println!("{} {} {}", file!(), generated(), dependency());
    42
}
#[cfg(not(library))]
fn main() {
    if std::env::args().len() > 1 { fail(); }
    println!("{}", probe());
}
"""
HOST = """
#include <stdio.h>
extern int probe(void);
int main(void) { return probe() == 42 ? 0 : 1; }
"""


class NativePaths(unittest.TestCase):
    def test_root_boundaries(self):
        root = Path("/build/fixture")
        for suffix in (b"/src/foo.rs", b"\0more", b""):
            with self.assertRaisesRegex(ValueError, "Local build path"):
                native_paths.reject_paths(b"prefix/build/fixture" + suffix, [root], "test")
        native_paths.reject_paths(b"/build/fixture-neighbor/src/foo.rs", [root], "test")

    def test_aliases(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp).resolve()
            dest = source / "real output"
            dest.mkdir()
            link = source / "output link"
            link.symlink_to(dest, target_is_directory=True)
            with patch.dict(os.environ, CARGO_TARGET_DIR=link.name):
                mappings = native_paths.roots(source)
                for path in (link, dest):
                    self.assertEqual(mappings[path], "/ebo-target")
                    with self.assertRaisesRegex(ValueError, "Local build path"):
                        native_paths.reject_paths(os.fsencode(path / "build/a.rs"), [path], "test")

    def test_literal_environment_path_survives_remapping(self):
        with tempfile.TemporaryDirectory(prefix="literal path ") as tmp:
            source = Path(tmp).resolve()
            src = source / "literal.rs"
            src.write_text('fn main() { println!("{}", env!("FIXTURE_PREFIX")); }\n')
            binary = source / "literal"
            marker = str(source / "embedded")
            sysroot = native.output("rustc", "--print", "sysroot")
            subprocess.run(
                ["rustc", *native_paths.rustflags(source, sysroot), src, "-o", binary],
                cwd=source,
                env={**os.environ, "FIXTURE_PREFIX": marker},
                check=True,
                timeout=60,
            )
            data = binary.read_bytes()
            self.assertIn(os.fsencode(marker), data)
            with self.assertRaisesRegex(ValueError, "Local build path"):
                native_paths.reject_paths(data, [source], "literal")

    def fixture(self, base, remap):
        source = base / "source tree"
        cache = base / "cargo home"
        build = base / "real output"
        link = base / "output alias"
        for p in (source, cache / "registry", build / "generated"):
            p.mkdir(parents=True)
        link.symlink_to(build, target_is_directory=True)
        src = source / "probe.rs"
        src.write_text(SOURCE)
        (build / "generated/generated.rs").write_text(
            "fn generated() -> &'static str { file!() }\n"
            'pub fn fail() { panic!("fixture panic"); }\n'
        )
        (cache / "registry/dependency.rs").write_text(
            "fn dependency() -> &'static str { file!() }\n"
        )
        sysroot = native.output("rustc", "--print", "sysroot")
        with patch.dict(
            os.environ,
            CARGO_HOME=str(cache),
            CARGO_TARGET_DIR=str(link),
            PWD=str(source),
            OUT_DIR=str(build / "generated"),
        ):
            flags = native_paths.rustflags(source, sysroot) if remap else ["-Cstrip=debuginfo"]
            roots = native_paths.roots(source, build, sysroot)
            for name, kind in [("ebo", []), (LIB, ["--crate-type=cdylib", "--cfg", "library"])]:
                if name == LIB and remap and sys.platform == "darwin":
                    # Match the cdylib-only directive in crates/ebo-cli/build.rs.
                    kind.append(f"-Clink-arg=-Wl,-install_name,@rpath/{LIB}")
                subprocess.run(
                    [
                        "rustc",
                        "--edition=2024",
                        "-Copt-level=1",
                        *flags,
                        *kind,
                        src,
                        "-o",
                        build / name,
                    ],
                    cwd=source,
                    check=True,
                    timeout=60,
                )
        prefix = base / "installed"
        subprocess.run(
            ["sh", "scripts/install.sh", prefix, build], cwd=native.ROOT, check=True, timeout=30
        )
        files = [prefix / "bin/ebo", prefix / "lib" / LIB]
        payload = [p.read_bytes() for p in files]
        for data in payload:
            if remap:
                native_paths.reject_paths(data, roots, "fixture")
            else:
                with self.assertRaisesRegex(ValueError, "Local build path"):
                    native_paths.reject_paths(data, roots, "fixture")
        if not remap:
            return
        env = {"HOME": str(base), "PATH": "/usr/bin:/bin"}
        cli = subprocess.check_output([files[0]], cwd=base, env=env, timeout=15)
        expected = b"/ebo-source/probe.rs /ebo-target/generated/generated.rs /ebo-cargo/registry/dependency.rs"
        self.assertEqual(cli.splitlines(), [expected, b"42"])
        panic = subprocess.run(
            [files[0], "panic"], check=False, cwd=base, env=env, capture_output=True, timeout=15
        )
        self.assertNotEqual(panic.returncode, 0)
        self.assertIn(b"/ebo-target/generated/generated.rs:2:", panic.stderr)
        self.assertIn(b"fixture panic", panic.stderr)
        native_paths.reject_paths(panic.stderr, roots, "panic")
        host = base / "host.c"
        host.write_text(HOST)
        origin = "@loader_path" if sys.platform == "darwin" else "$ORIGIN"
        if sys.platform == "darwin":
            self.assertEqual(
                native.output("otool", "-D", files[1]).splitlines()[-1], "@rpath/" + LIB
            )
            self.assertIn("_probe", native.output("nm", "-gUj", files[1]).splitlines())
            native.output("codesign", "--verify", "--strict", files[1])
            if native.output("uname", "-m") == "arm64":
                self.assertEqual((build / LIB).read_bytes(), files[1].read_bytes())
        native.output(
            "cc",
            host,
            "-L",
            prefix / "lib",
            "-lebo_ffi",
            f"-Wl,-rpath,{origin}/../lib",
            "-o",
            prefix / "bin/host",
            cwd=base,
        )
        moved = prefix.rename(base / "relocated prefix")
        result = subprocess.check_output([moved / "bin/host"], cwd=base, env=env, timeout=15)
        self.assertEqual(result.strip(), expected)
        return [hashlib.sha256(data).hexdigest() for data in payload]

    def test_rust_paths_and_relocation(self):
        with tempfile.TemporaryDirectory(prefix="ebo path check ") as tmp:
            root = Path(tmp).resolve()
            self.fixture(root / "strip only", False)
            first = self.fixture(root / "first", True)
            second = self.fixture(root / "second with spaces", True)
            self.assertEqual(first, second)
            print("Repeatable fixture CLI and library SHA-256", *first)


if __name__ == "__main__":
    unittest.main()
