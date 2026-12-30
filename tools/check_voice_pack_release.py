#!/usr/bin/env python3
"""Fail-closed CI/release packaging gate for Ofo voice-pack manifests.

Refuses to bundle, mirror, or mark a release artifact ready if:
- Any model included in the release pack has `redistribution_status != "cleared"`.
- Any model entry is missing required fields or has an empty `files` list.
- Any `blake3` digest is empty, `"PENDING"`, or not a valid 64-char lowercase hex string.
"""

from __future__ import annotations

import argparse
import pathlib
import re
import sys
import tomllib
from typing import Any

HEX64_RE = re.compile(r"^[0-9a-f]{64}$")
DEFAULT_MANIFEST = (
    pathlib.Path(__file__).resolve().parent.parent
    / "crates"
    / "ofo-voice"
    / "voice-pack-manifest.toml"
)


def validate_manifest(data: dict[str, Any]) -> list[str]:
    errors: list[str] = []
    models = data.get("models")
    if not isinstance(models, list) or not models:
        return ["manifest must contain at least one [[models]] entry"]

    for model in models:
        mid = model.get("id", "<missing-id>")
        for field in (
            "id",
            "role",
            "source_url",
            "stated_license",
            "training_data",
            "redistribution_status",
        ):
            val = model.get(field)
            if not isinstance(val, str) or not val.strip():
                errors.append(f"model `{mid}` is missing required non-empty `{field}`")

        status = model.get("redistribution_status")
        bundled = model.get("bundled", False)
        if not isinstance(bundled, bool):
            errors.append(f"model `{mid}` has non-boolean bundled={bundled!r}")
        if bundled and status != "cleared":
            errors.append(
                f"bundled model `{mid}` has redistribution_status={status!r}; "
                "refusing release packaging until cleared"
            )

        arch_hash = model.get("archive_blake3")
        if arch_hash is not None and (
            not isinstance(arch_hash, str) or not HEX64_RE.fullmatch(arch_hash)
        ):
            errors.append(
                f"model `{mid}` has invalid archive_blake3={arch_hash!r}"
            )

        files = model.get("files")
        if not isinstance(files, list) or not files:
            errors.append(f"model `{mid}` must declare at least one [[models.files]] entry")
            continue

        for fentry in files:
            fpath = fentry.get("path", "<missing-path>")
            fhash = fentry.get("blake3")
            if not isinstance(fpath, str) or not fpath.strip():
                errors.append(f"model `{mid}` has a file entry missing `path`")
            if not isinstance(fhash, str) or not HEX64_RE.fullmatch(fhash):
                errors.append(
                    f"model `{mid}` file `{fpath}` has invalid blake3={fhash!r}"
                )

    return errors


def check_manifest_file(path: pathlib.Path) -> list[str]:
    with path.open("rb") as fh:
        data = tomllib.load(fh)
    return validate_manifest(data)


def main() -> int:
    ap = argparse.ArgumentParser(description="Validate Ofo voice-pack manifest release gate")
    ap.add_argument(
        "--manifest",
        type=pathlib.Path,
        default=DEFAULT_MANIFEST,
        help="Path to voice-pack-manifest.toml",
    )
    args = ap.parse_args()

    errors = check_manifest_file(args.manifest)
    if errors:
        for err in errors:
            print(f"RELEASE GATE FAILED: {err}", file=sys.stderr)
        return 1

    print(f"voice-pack manifest check passed (release (bundled cleared)): {args.manifest}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
