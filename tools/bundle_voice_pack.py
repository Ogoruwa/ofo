#!/usr/bin/env python3
"""Bundle cleared Ofo voice-pack models into a standalone distributable ZIP.

Creates a self-contained ZIP archive under `models/bundle/` (gitignored) with
the exact layout expected by `ofo-voice::verify_model_dir`:

    voice-pack-manifest.toml
    <model_id>/<file>
    ...

Fail-closed guarantees:
- Validates the manifest via `check_voice_pack_release.validate_manifest`.
- Refuses to bundle any model whose `redistribution_status != "cleared"`.
- Rejects missing expected files, symlinks, non-regular files, and unexpected
  extra files inside each bundled model directory.
- Verifies every bundled file's BLAKE3 digest against the manifest (uses the
  `blake3` Python module when available, otherwise `b3sum`).
- Writes a `<output>.blake3` sidecar alongside the ZIP archive.
"""

from __future__ import annotations

import argparse
import pathlib
import shutil
import subprocess
import sys
import tomllib
import zipfile

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
DEFAULT_MANIFEST = REPO_ROOT / "crates" / "ofo-voice" / "voice-pack-manifest.toml"
DEFAULT_MODELS_ROOT = REPO_ROOT / "models" / "extracted"
DEFAULT_OUTPUT = REPO_ROOT / "models" / "bundle" / "ofo-voice-pack.zip"
FIXED_ZIP_DATE = (1980, 1, 1, 0, 0, 0)

# Allow sibling import when invoked directly or via `cargo xtask voice bundle`.
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import check_voice_pack_release  # noqa: E402


def blake3_file(path: pathlib.Path) -> str:
    try:
        import blake3  # type: ignore[import-not-found]
    except ModuleNotFoundError:
        b3sum = shutil.which("b3sum")
        if b3sum is None:
            raise RuntimeError(
                "neither Python `blake3` nor `b3sum` CLI is available to verify digests"
            )
        out = subprocess.check_output([b3sum, "--no-names", str(path)], text=True)
        digest = out.strip().lower()
    else:
        hasher = blake3.blake3()
        with path.open("rb") as fh:
            for chunk in iter(lambda: fh.read(1024 * 1024), b""):
                hasher.update(chunk)
        digest = hasher.hexdigest()

    if len(digest) != 64:
        raise RuntimeError(f"unexpected BLAKE3 digest output for {path}: {digest!r}")
    return digest


def collect_and_verify_files(
    manifest_data: dict,
    models_root: pathlib.Path,
    selected_ids: list[str] | None,
) -> tuple[list[tuple[pathlib.Path, str]], list[str]]:
    errors = check_voice_pack_release.validate_manifest(manifest_data)
    if errors:
        return [], errors

    models = manifest_data["models"]
    by_id = {m["id"]: m for m in models}

    if selected_ids:
        chosen = []
        for mid in selected_ids:
            if mid not in by_id:
                errors.append(f"requested model `{mid}` not found in manifest")
            else:
                chosen.append(by_id[mid])
    else:
        chosen = [m for m in models if m.get("bundled", False)]

    if not chosen and not errors:
        errors.append("no models selected to bundle (none have bundled = true)")
    if errors:
        return [], errors

    entries: list[tuple[pathlib.Path, str]] = []
    for model in sorted(chosen, key=lambda m: m["id"]):
        mid = model["id"]
        status = model.get("redistribution_status")
        if status != "cleared":
            errors.append(
                f"model `{mid}` has redistribution_status={status!r}; "
                "refusing to bundle uncleared model"
            )
            continue

        model_dir = models_root / mid
        if not model_dir.exists() or not model_dir.is_dir():
            errors.append(f"missing model directory: {model_dir}")
            continue
        if model_dir.is_symlink():
            errors.append(f"refusing symlinked model directory: {model_dir}")
            continue

        expected_files = {f["path"]: f["blake3"] for f in model["files"]}

        # Reject unexpected files, subdirectories, or symlinks.
        for child in sorted(model_dir.iterdir()):
            if child.is_symlink():
                errors.append(f"unexpected symlink in `{mid}`: {child.name}")
            elif not child.is_file():
                errors.append(f"unexpected non-file entry in `{mid}`: {child.name}")
            elif child.name not in expected_files:
                errors.append(f"unexpected file in `{mid}`: {child.name}")

        for rel_path in sorted(expected_files):
            expected_hash = expected_files[rel_path]
            src = model_dir / rel_path
            if not src.exists():
                errors.append(f"missing expected file in `{mid}`: {rel_path}")
                continue
            if src.is_symlink() or not src.is_file():
                errors.append(f"expected regular file in `{mid}`: {rel_path}")
                continue
            actual_hash = blake3_file(src)
            if actual_hash != expected_hash:
                errors.append(
                    f"BLAKE3 mismatch for `{mid}/{rel_path}`: "
                    f"expected {expected_hash}, got {actual_hash}"
                )
                continue
            entries.append((src, f"{mid}/{rel_path}"))

    return entries, errors


def write_zip_deterministic(
    output_path: pathlib.Path,
    manifest_path: pathlib.Path,
    entries: list[tuple[pathlib.Path, str]],
) -> None:
    output_path.parent.mkdir(parents=True, exist_ok=True)
    tmp_path = output_path.with_suffix(output_path.suffix + ".tmp")

    all_entries = [(manifest_path, "voice-pack-manifest.toml"), *entries]
    with zipfile.ZipFile(tmp_path, mode="w", compression=zipfile.ZIP_DEFLATED) as zf:
        for src, arcname in all_entries:
            info = zipfile.ZipInfo(filename=arcname, date_time=FIXED_ZIP_DATE)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o644 << 16
            with src.open("rb") as fh, zf.open(info, "w") as out:
                shutil.copyfileobj(fh, out, length=1024 * 1024)

    tmp_path.replace(output_path)


def main() -> int:
    ap = argparse.ArgumentParser(
        description="Bundle cleared Ofo voice-pack models into a standalone ZIP archive"
    )
    ap.add_argument(
        "--manifest",
        type=pathlib.Path,
        default=DEFAULT_MANIFEST,
        help="Path to voice-pack-manifest.toml",
    )
    ap.add_argument(
        "--models-root",
        type=pathlib.Path,
        default=DEFAULT_MODELS_ROOT,
        help="Directory containing extracted <model_id>/ subdirectories",
    )
    ap.add_argument(
        "--output",
        type=pathlib.Path,
        default=DEFAULT_OUTPUT,
        help="Output ZIP path (default: models/bundle/ofo-voice-pack.zip)",
    )
    ap.add_argument(
        "--model",
        action="append",
        dest="models",
        help="Optional model ID to include (repeatable). Defaults to all bundled = true models.",
    )
    ap.add_argument(
        "--dry-run",
        action="store_true",
        help="Verify manifest, files, and BLAKE3 hashes without writing the ZIP",
    )
    args = ap.parse_args()

    with args.manifest.open("rb") as fh:
        manifest_data = tomllib.load(fh)

    entries, errors = collect_and_verify_files(
        manifest_data, args.models_root, args.models
    )
    if errors:
        for err in errors:
            print(f"BUNDLE FAILED: {err}", file=sys.stderr)
        return 1

    print(f"verified {len(entries)} file(s) against {args.manifest}")
    for _, arcname in entries:
        print(f"  + {arcname}")

    if args.dry_run:
        print("dry-run: no archive written")
        return 0

    write_zip_deterministic(args.output, args.manifest, entries)
    bundle_hash = blake3_file(args.output)
    hash_path = pathlib.Path(f"{args.output}.blake3")
    hash_path.write_text(f"{bundle_hash}  {args.output.name}\n", encoding="utf-8")

    size_mb = args.output.stat().st_size / (1024 * 1024)
    print(f"wrote {args.output} ({size_mb:.1f} MiB)")
    print(f"wrote {hash_path} ({bundle_hash})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
