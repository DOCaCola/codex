import hashlib
from pathlib import Path
import tempfile
import tomllib
import unittest
from unittest.mock import patch

import build_fork_release as release
import fork_v8


class ForkReleaseTest(unittest.TestCase):
    def test_release_v8_checks_both_cached_and_downloaded_artifacts(self):
        target = "aarch64-apple-darwin"
        profile = fork_v8.v8.SANDBOX_ARTIFACT_PROFILE
        archive = f"librusty_v8_{profile}_{target}.a.gz"
        binding = f"src_binding_{profile}_{target}.rs"
        data = {archive: b"native V8", binding: b"bindings"}
        hashes = {name: hashlib.sha256(body).hexdigest() for name, body in data.items()}

        def download(url, path):
            self.assertTrue(url.endswith(f"/rusty-v8-v1.2.3/{path.name}"))
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data[path.name])

        with (
            tempfile.TemporaryDirectory() as temp,
            patch.dict(fork_v8.os.environ, {}, clear=True),
            patch.object(fork_v8.v8, "resolved_v8_crate_version", return_value="1.2.3"),
            patch.object(fork_v8, "parse_checksum_manifest", return_value=hashes),
            patch.object(fork_v8, "download_archive", side_effect=download) as fetch,
        ):
            cache = Path(temp)
            env = fork_v8.release_v8_env(target, cache)
            self.assertEqual(env["RUSTY_V8_ARCHIVE_SHA256"], hashes[archive])
            self.assertEqual(fork_v8.release_v8_env(target, cache), env)
            self.assertEqual(fetch.call_count, 2)
            Path(env["RUSTY_V8_SRC_BINDING_PATH"]).write_bytes(b"corrupt")
            with self.assertRaisesRegex(RuntimeError, "V8 checksum mismatch"):
                fork_v8.release_v8_env(target, cache)
            data[binding] = b"wrong version"
            with self.assertRaisesRegex(RuntimeError, "V8 checksum mismatch"):
                fork_v8.release_v8_env(target, cache)

    def test_native_builds_package_matching_companions_and_checksums(self):
        manifest = tomllib.loads(
            (release.REPO / "codex-rs" / "Cargo.toml").read_text(encoding="utf-8")
        )
        for platform, machine, target, suffix, archive_suffix in [
            ("win32", "AMD64", "x86_64-pc-windows-msvc", ".exe", ".zip"),
            ("darwin", "arm64", "aarch64-apple-darwin", "", ".tar.gz"),
        ]:
            with self.subTest(platform=platform), tempfile.TemporaryDirectory() as temp:
                root = Path(temp).resolve()
                migration = root / "codex-rs/state/migrations/1.sql"
                migration.parent.mkdir(parents=True)
                migration.write_bytes(b"SELECT 1;\r\n")
                output = root / "dist"
                cache = root / "cache"

                def package(command, **kwargs):
                    self.assertEqual(command[command.index("--target") + 1], target)
                    profile = command[command.index("--cargo-profile") + 1]
                    self.assertIn(profile, manifest["profile"])
                    companion = Path(command[command.index("--hpatch-bin") + 1])
                    self.assertEqual(companion.name, "hpatch" + suffix)
                    self.assertEqual(
                        kwargs["env"]["CARGO_TARGET_DIR"], str(cache / "cargo")
                    )
                    self.assertEqual(kwargs["env"]["RUSTY_V8_ARCHIVE"], "pinned")
                    archive = Path(command[command.index("--archive-output") + 1])
                    self.assertEqual(
                        archive.name, f"codex-doca-{target}{archive_suffix}"
                    )
                    archive.write_bytes(b"complete package")

                with (
                    patch.object(release, "REPO", root),
                    patch.object(release.sys, "platform", platform),
                    patch.object(release.platform, "machine", return_value=machine),
                    patch.object(
                        release.sys,
                        "argv",
                        [
                            "build",
                            "--output-dir",
                            str(output),
                            "--cache-dir",
                            str(cache),
                        ],
                    ),
                    patch.object(
                        release,
                        "release_v8_env",
                        return_value={"RUSTY_V8_ARCHIVE": "pinned"},
                    ) as v8,
                    patch.object(release, "prepare"),
                    patch.object(release, "build") as build,
                    patch.object(release.subprocess, "run", side_effect=package),
                ):
                    release.main()
                v8.assert_called_once_with(target, cache)
                self.assertEqual(build.call_args.args[1], target)
                self.assertEqual(
                    migration.read_bytes(),
                    b"SELECT 1;\n" if platform == "darwin" else b"SELECT 1;\r\n",
                )
                expected = hashlib.sha256(b"complete package").hexdigest()
                self.assertEqual(
                    (output / "SHA256SUMS").read_bytes(),
                    f"{expected}  codex-doca-{target}{archive_suffix}\n".encode(),
                )


if __name__ == "__main__":
    unittest.main()
