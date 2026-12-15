"""Use upstream's pinned sandboxed V8 release pair for native fork builds."""

import hashlib
import os
from pathlib import Path
import sys

from codex_package.dotslash import download_archive
from codex_package.targets import REPO_ROOT
from codex_package.v8 import cargo_v8_env

sys.path.insert(0, str(REPO_ROOT / ".github/scripts"))

import rusty_v8_bazel as v8
from rusty_v8_module_bazel import parse_checksum_manifest


def release_v8_env(target: str, cache: Path) -> dict[str, str]:
    if (
        os.environ.get("RUSTY_V8_ARCHIVE")
        or os.environ.get("RUSTY_V8_SRC_BINDING_PATH")
        or os.environ.get("V8_FROM_SOURCE") in {"true", "1", "yes"}
        or os.environ.get("RUSTY_V8_SKIP_DOWNLOAD") in {"true", "1", "yes"}
    ):
        return cargo_v8_env(target)

    version = v8.resolved_v8_crate_version()
    checksums = parse_checksum_manifest(v8.rusty_v8_checksum_manifest_path(version))
    base = f"https://github.com/openai/codex/releases/download/rusty-v8-v{version}"
    profile = v8.SANDBOX_ARTIFACT_PROFILE
    names = {
        "RUSTY_V8_ARCHIVE": v8.staged_archive_name(target, cache, profile),
        "RUSTY_V8_SRC_BINDING_PATH": v8.staged_binding_name(target, profile),
    }
    env = {}
    for key, name in names.items():
        expected = checksums[name]
        path = cache / f"rusty-v8-{version}-{target}" / name
        if not path.is_file():
            download_archive(f"{base}/{name}", path)
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        if digest != expected:
            path.unlink()
            raise RuntimeError(f"V8 checksum mismatch for {name}")
        env[key] = str(path)
    env["RUSTY_V8_ARCHIVE_SHA256"] = checksums[names["RUSTY_V8_ARCHIVE"]]
    return env
