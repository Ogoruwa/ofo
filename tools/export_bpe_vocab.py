#!/usr/bin/env python3
"""Deterministically export `bpe.vocab` from a SentencePiece `bpe.model`.

Matches `k2-fsa/sherpa-onnx`'s `scripts/export_bpe_vocab.py` format so
`sherpa-onnx` hotword boosting (`--decoding-method=modified_beam_search` +
`--bpe-vocab`) can consume the extracted `bpe.model` reproducibly.

Requires the `sentencepiece` Python package in your environment.
"""

from __future__ import annotations

import argparse
import pathlib
import sys


def export_bpe_vocab(bpe_model_path: pathlib.Path, out_vocab_path: pathlib.Path) -> int:
    try:
        import sentencepiece as spm  # type: ignore[import-not-found]
    except ImportError as exc:
        print(
            "error: missing `sentencepiece` Python package. "
            "Install it in your local venv (e.g. `pip install sentencepiece`) and rerun.",
            file=sys.stderr,
        )
        raise SystemExit(2) from exc

    sp = spm.SentencePieceProcessor()
    sp.load(str(bpe_model_path))

    lines: list[str] = []
    for idx in range(sp.get_piece_size()):
        piece = sp.id_to_piece(idx)
        score = sp.get_score(idx)
        lines.append(f"{piece}\t{score:.6g}")

    out_vocab_path.parent.mkdir(parents=True, exist_ok=True)
    out_vocab_path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    return len(lines)


def main() -> int:
    ap = argparse.ArgumentParser(description="Export bpe.vocab from SentencePiece bpe.model")
    ap.add_argument(
        "--bpe-model",
        type=pathlib.Path,
        required=True,
        help="Path to input bpe.model",
    )
    ap.add_argument(
        "--output",
        type=pathlib.Path,
        required=True,
        help="Path to output bpe.vocab",
    )
    args = ap.parse_args()

    if not args.bpe_model.is_file():
        print(f"error: bpe.model not found: {args.bpe_model}", file=sys.stderr)
        return 1

    count = export_bpe_vocab(args.bpe_model, args.output)
    print(f"wrote {count} entries to {args.output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
