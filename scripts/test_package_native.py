"""Exercise packaging without a Rust build or a foreign executable."""

import json
import os
import struct
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import check_native_archive as consumer
import package_native as native


class NativePackage(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.info = {
            "version": "1.2.3-alpha.1",
            "revision": "a" * 40,
            "dirty": True,
            "channel": "development",
            "target": "aarch64-apple-darwin",
        }

    def fixture(self, target):
        self.info["target"] = target
        prefix = self.root / target
        for path in native.payload(target):
            src = prefix / path
            src.parent.mkdir(parents=True, exist_ok=True)
            data = path.encode()
            if path.startswith(("bin/", "lib/")):
                if target.endswith("-apple-darwin"):
                    cpu = 0x100000C if target.startswith("aarch64") else 0x1000007
                    kind = 2 if path == "bin/ebo" else 6
                    data = struct.pack("<4I16x", 0xFEEDFACF, cpu, 0, kind)
                else:
                    machine = 183 if target.startswith("aarch64") else 62
                    data = struct.pack("<16sHH12x", b"\x7fELF\x02\x01\x01", 3, machine)
            src.write_bytes(data)
        (prefix / "unrelated").write_bytes(b"exclude")
        return prefix

    def test_archive_layout_and_repeatability(self):
        layouts = {
            "x86_64-unknown-linux-gnu": {"bin/ebo", "lib/libebo_ffi.so"},
            "aarch64-unknown-linux-gnu": {"bin/ebo", "lib/libebo_ffi.so"},
            "aarch64-apple-darwin": {"bin/ebo", "lib/libebo_ffi.dylib"},
            "x86_64-apple-darwin": {"bin/ebo", "lib/libebo_ffi.dylib"},
        }
        for target, files in layouts.items():
            with self.subTest(target=target):
                prefix = self.fixture(target)
                first = native.archive(prefix, self.root, self.info)
                os.utime(prefix / "LICENSE", (1000000000, 1000000000))
                second = native.archive(prefix, prefix, self.info)
                self.assertEqual(first.read_bytes(), second.read_bytes())
                name = "ebo-1.2.3-alpha.1-dev.aaaaaaaaaaaa.dirty-" + target
                self.assertEqual(first.name, name + ".tar.gz")
                first.with_name(first.name + ".sha256").write_text(native.checksum(first))
                native.unpack(first, self.root)
                tree = self.root / name
                contents = {
                    p.relative_to(tree).as_posix(): p.read_bytes()
                    for p in tree.rglob("*")
                    if p.is_file()
                }
                expected = files | {"include/ebo.h", "LICENSE", "version.json"}
                self.assertEqual(
                    contents, {path: (prefix / path).read_bytes() for path in expected}
                )
                if os.name == "posix":
                    self.assertTrue(os.access(tree / "bin/ebo", os.X_OK))
                    self.assertFalse(os.access(tree / "LICENSE", os.X_OK))

    def test_corruption_stops_before_extraction(self):
        prefix = self.fixture(self.info["target"])
        bundle = native.archive(prefix, self.root, self.info)
        bundle.with_name(bundle.name + ".sha256").write_text(native.checksum(bundle))
        with bundle.open("ab") as stream:
            stream.write(b"extra")
        with self.assertRaisesRegex(ValueError, "checksum mismatch"):
            native.unpack(bundle, self.root / "bad")
        self.assertFalse((self.root / "bad").exists())

    def test_missing_shared_library(self):
        prefix = self.fixture("x86_64-unknown-linux-gnu")
        (prefix / "lib/libebo_ffi.so").unlink()
        with self.assertRaisesRegex(ValueError, "libebo_ffi.so"):
            native.archive(prefix, self.root, self.info)

    def test_unsupported_host(self):
        for target in ("wasm32-wasip1", "x86_64-unknown-linux-musl"):
            with self.assertRaisesRegex(ValueError, "Unsupported native target"):
                native.payload(target)

    def test_linux_loader_and_exports(self):
        # These are tool outputs. Never execute a foreign binary in the test suite.
        def dynamic(text, status=0, stderr=""):
            return subprocess.CompletedProcess([], status, text, stderr)

        needed = " 0x0001 (NEEDED) Shared library: [libc.so.6]\n"
        symbols = "ebo_call_v1 T 130 20\nebo_free_v1 T 150 10\nebo_parse_all T 160 20"
        with (
            patch.object(subprocess, "run", return_value=dynamic(needed)) as readelf,
            patch.object(native, "output", return_value=symbols) as nm,
        ):
            native.check_linux_linkage(self.root)
            self.assertEqual(
                [c.args[0][-1] for c in readelf.call_args_list],
                [self.root / "bin/ebo", self.root / "lib/libebo_ffi.so"],
            )
            for bad in [
                dynamic(needed + " (RPATH) Library rpath: [$ORIGIN/../lib]"),
                dynamic(needed + " (RUNPATH) Library runpath: [/tmp/build]"),
                dynamic(needed + " (SONAME) Library soname: [/tmp/libebo_ffi.so]"),
                dynamic(needed + " (NEEDED) Shared library: [../libfoo.so]"),
                dynamic("There is no dynamic section in this file."),
                dynamic(needed, 1),
                dynamic(needed, stderr="readelf: warning"),
            ]:
                for pair in ([bad], [dynamic(needed), bad]):
                    with self.subTest(pair=pair), self.assertRaisesRegex(ValueError, "ELF"):
                        readelf.side_effect = pair
                        native.check_linux_linkage(self.root)
            readelf.side_effect = None
            for symbol in ("ebo_call_v1", "ebo_free_v1"):
                nm.return_value = symbols.replace(symbol, symbol + "_other")
                with self.assertRaisesRegex(ValueError, "Missing public"):
                    native.check_linux_linkage(self.root)

    def test_relocated_version_requires_both_flags_and_quiet_loader(self):
        version = self.info["version"]
        cli = self.root / "bin/ebo"
        line = f"ebo {version}\n"
        ok = subprocess.CompletedProcess([], 0, line, "")
        with patch.object(subprocess, "run", return_value=ok) as run:
            consumer.check_version(cli, version, self.root, {})
            self.assertEqual(
                [c.args[0] for c in run.call_args_list], [[cli, "--version"], [cli, "-V"]]
            )
            for rc, out, err in [(0, line, "loader warning"), (1, line, ""), (0, "ebo 0\n", "")]:
                bad = subprocess.CompletedProcess([], rc, out, err)
                for pair in ([bad], [ok, bad]):
                    with (
                        self.subTest(pair=pair),
                        self.assertRaisesRegex(ValueError, "Unexpected ebo"),
                    ):
                        run.side_effect = pair
                        consumer.check_version(cli, version, self.root, {})

    def test_installed_files_match_the_verified_archive(self):
        target = self.info["target"]
        prefix = self.fixture(target)
        (prefix / "version.json").write_text(json.dumps(self.info))
        bundle = native.archive(prefix, self.root, self.info)
        bundle.with_name(bundle.name + ".sha256").write_text(native.checksum(bundle))
        hashes = {}
        _, _, name, _ = consumer.inspect_archive(self.root, target, None, payload_hashes=hashes)
        self.assertEqual(set(hashes), set(native.payload(target)))
        native.unpack(bundle, self.root)
        installed = self.root / name
        consumer.check_installed_files(installed, hashes)
        for member in hashes:
            path = installed / member
            saved = path.read_bytes()
            path.write_bytes(saved + b"changed")
            with self.subTest(name=member), self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                consumer.check_installed_files(installed, hashes)
            path.write_bytes(saved)
        binary = installed / "bin/ebo"
        binary.chmod(0o600)
        with self.assertRaisesRegex(ValueError, "permissions"):
            consumer.check_installed_files(installed, hashes)
        binary.chmod(0o700)
        consumer.check_installed_files(installed, hashes)
        lib = installed / "lib"
        lib.rename(self.root / "elsewhere")
        lib.symlink_to(self.root / "elsewhere", target_is_directory=True)
        with self.assertRaisesRegex(ValueError, "regular installed file"):
            consumer.check_installed_files(installed, hashes)

    def test_consumer_rejects_changed_nonbinary_permissions(self):
        prefix = self.fixture(self.info["target"])
        (prefix / "version.json").write_text(json.dumps(self.info))
        original = native.archive(prefix, self.root, self.info)
        dest = self.root / "invalid"
        dest.mkdir()
        bundle = dest / original.name
        with tarfile.open(original, "r:gz") as src, tarfile.open(bundle, "w:gz") as out:
            for entry in src:
                if entry.name.endswith("/include/ebo.h"):
                    entry.mode = 0o666
                out.addfile(entry, src.extractfile(entry))
        bundle.with_name(bundle.name + ".sha256").write_text(native.checksum(bundle))
        with self.assertRaisesRegex(ValueError, "permissions for include/ebo.h"):
            consumer.inspect_archive(dest, self.info["target"], None)

    def test_mixed_architecture_and_local_paths(self):
        target = "aarch64-apple-darwin"
        foreign = self.fixture("x86_64-apple-darwin")
        prefix = self.fixture(target)
        for path in ("bin/ebo", "lib/libebo_ffi.dylib"):
            local = prefix / path
            original = local.read_bytes()
            local.write_bytes((foreign / path).read_bytes())
            with self.assertRaisesRegex(ValueError, "Binary header"):
                native.archive(prefix, self.root, self.info)
            local.write_bytes(original + os.fsencode(self.root / "build/source.rs"))
            with self.assertRaisesRegex(ValueError, "Local build path"):
                native.check_build_paths(prefix, target, self.root / "build")
            local.write_bytes(original)
        native.check_build_paths(prefix, target, self.root / "build")

    def test_consumer_rejects_other_host_revision_and_dirty_builds(self):
        target = self.info["target"]
        prefix = self.fixture(target)
        for dirty in (False, True):
            self.info["dirty"] = dirty
            dest = self.root / str(dirty)
            dest.mkdir()
            (prefix / "version.json").write_text(json.dumps(self.info))
            bundle = native.archive(prefix, dest, self.info)
            bundle.with_name(bundle.name + ".sha256").write_text(native.checksum(bundle))
            consumer.inspect_archive(dest, target, None, native.checksum(bundle).split()[0])
            with self.assertRaisesRegex(ValueError, "independent SHA-256"):
                consumer.inspect_archive(dest, target, None, "0" * 64)
            with self.assertRaisesRegex(ValueError, "Binary header"):
                consumer.inspect_archive(dest, "x86_64-apple-darwin", None)
            with self.assertRaisesRegex(ValueError, "clean workflow revision"):
                consumer.inspect_archive(dest, target, "b" * 40)
            if dirty:
                with self.assertRaisesRegex(ValueError, "clean workflow revision"):
                    consumer.inspect_archive(dest, target, self.info["revision"])
            else:
                consumer.inspect_archive(dest, target, self.info["revision"])
            bundle.with_name(bundle.name + ".sha256").write_text("wrong filename")
            with self.assertRaisesRegex(ValueError, "checksum mismatch"):
                consumer.inspect_archive(dest, target, None)

    def test_only_clean_matching_tag_can_drop_development_label(self):
        with (native.ROOT / "Cargo.toml").open("rb") as manifest:
            version = native.tomllib.load(manifest)["workspace"]["package"]["version"]
        tag = "v" + version
        revision = self.info["revision"]
        for ref, dirty, checked_tag, valid in [
            (tag, "", tag, True),
            ("v0.0.0-wrong", "", tag, False),
            (tag, " M Cargo.lock", tag, False),
            (tag, "", "", False),
        ]:
            with (
                self.subTest(ref=ref, dirty=dirty, checked_tag=checked_tag),
                patch.dict(
                    os.environ, GITHUB_REF_TYPE="tag", GITHUB_REF_NAME=ref, GITHUB_SHA=revision
                ),
                patch.object(
                    native,
                    "output",
                    side_effect=["host: aarch64-apple-darwin", revision, dirty, checked_tag],
                ),
            ):
                if valid:
                    info = native.metadata()
                    self.assertEqual(
                        native.package_name(info), f"ebo-{version}-aarch64-apple-darwin"
                    )
                else:
                    with self.assertRaisesRegex(ValueError, "clean checkout"):
                        native.metadata()
