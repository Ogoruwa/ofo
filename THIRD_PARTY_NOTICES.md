# Third-Party Notices

This document records license and attribution notices for third-party voice models and native runtime libraries bundled with or linked by Ọfọ.

Ọfọ itself is licensed under the Apache License, Version 2.0 (see [LICENSE](LICENSE)).

---

## Bundled Voice Models (`bundled = true`)

### `stt-zipformer-en-2023-06-26` (Streaming Speech-to-Text)

- **Status:** `redistribution_status = "cleared"`, `bundled = true` (see [crates/ofo-voice/voice-pack-manifest.toml](crates/ofo-voice/voice-pack-manifest.toml))
- **Source archive:** `https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-streaming-zipformer-en-2023-06-26.tar.bz2`
- **Archive BLAKE3:** `45e3b13386835c6bce648065753c02be44bae3b6fa8b11d3da7544f813d48075`
- **Model weights license:** Apache License, Version 2.0 (see [LICENSE](LICENSE) for full Apache-2.0 text)
- **Upstream model attribution:**
  - `k2-fsa/icefall` — `Zengwei/icefall-asr-librispeech-streaming-zipformer-2023-05-17` (Apache-2.0)
  - `k2-fsa/sherpa-onnx` — `csukuangfj/sherpa-onnx-streaming-zipformer-en-2023-06-26` (Apache-2.0)
- **Training dataset attribution (CC BY 4.0):**
  - **LibriSpeech ASR Corpus** — Vassil Panayotov, Guoguo Chen, Daniel Povey, and Sanjeev Khudanpur, *"LibriSpeech: An ASR corpus based on public domain audio books"*, ICASSP 2015. Licensed under [Creative Commons Attribution 4.0 International (CC BY 4.0)](https://creativecommons.org/licenses/by/4.0/).
  - Note: `bpe.vocab` is derived deterministically from the archive's `bpe.model` using [tools/export_bpe_vocab.py](tools/export_bpe_vocab.py).

### `silero-vad` (Voice Activity Detection)

- **Status:** `redistribution_status = "cleared"`, `bundled = true` (see [crates/ofo-voice/voice-pack-manifest.toml](crates/ofo-voice/voice-pack-manifest.toml))
- **Source:** `https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx` (upstream: `https://github.com/snakers4/silero-vad`)
- **File BLAKE3:** `c9bfc1f4f55286462298cfe26fd39d5ae38f7957f0e580feb8babdcd1ea78ed2`
- **License:** MIT License (Copyright (c) Silero Team)

---

## Non-Bundled Models (`bundled = false`, Excluded from Releases)

The following models appear in [crates/ofo-voice/voice-pack-manifest.toml](crates/ofo-voice/voice-pack-manifest.toml) for local development/benchmarking only and are **not** bundled in Ọfọ release artifacts (`tools/check_voice_pack_release.py` rejects any release marking them `bundled = true`):

- **`kws-zipformer-gigaspeech-3.3m`** (`redistribution_status = "uncleared"`): Trained on GigaSpeech XL (SpeechColab non-commercial research/educational terms).
- **`sv-campplus-en-voxceleb`** (`redistribution_status = "uncleared"`): Trained on VoxCeleb2 (research use; YouTube audio copyright retained by original owners).

---

## Linked Native Inference Libraries

### `sherpa-onnx` (`v2.0.4`)

- **Source:** `https://github.com/k2-fsa/sherpa-onnx` (pinned tag `v2.0.4`, linked statically on Linux and shared on Android via `SHERPA_ONNX_LIB_DIR`)
- **License:** Apache License, Version 2.0 (see [LICENSE](LICENSE))

### ONNX Runtime (bundled in `sherpa-onnx` v2.0.4 prebuilt libraries)

- **Source:** `https://github.com/microsoft/onnxruntime`
- **License:** MIT License
- **Copyright:** Copyright (c) Microsoft Corporation. Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, subject to the following copyright and permission notice being included in all copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
