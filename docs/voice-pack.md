# Voice-Pack Preparation & Fail-Closed Gates

Ọfọ's local speech pipeline (`ofo-voice`) runs offline on CPU/XNNPACK via `sherpa-onnx`. All model archives and extracted runtime files are treated as **untrusted** until verified against the pinned BLAKE3 digests in [`crates/ofo-voice/voice-pack-manifest.toml`](../crates/ofo-voice/voice-pack-manifest.toml) and [`DEFAULT_MODELS`](../crates/ofo-voice/src/generated/models_manifest.rs) (regenerated via `cargo xtask voice manifest`).

---

## Included Models

| ID | Role | Extracted / Runtime Files | Notes |
| --- | --- | --- | --- |
| `stt-zipformer-en-2023-06-26` | Streaming STT | `encoder`/`decoder`/`joiner-epoch-99-avg-1-chunk-16-left-128.int8.onnx`, `tokens.txt`, `bpe.model`, `bpe.vocab` | Archive ships `chunk-16-left-128`; `bpe.vocab` (500 entries) is exported locally for hotword boosting. |
| `kws-zipformer-gigaspeech-3.3m` | Keyword spotting (wake word) | `encoder`/`decoder`/`joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx`, `tokens.txt`, `bpe.model` | Does **not** require `bpe.vocab` at runtime; `bpe.model`/`tokens.txt` compile wake phrases into `keywords.txt`. |
| `sv-campplus-en-voxceleb` | Speaker verification | `3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx` | Standalone `.onnx` file (no archive extraction required). |
| `silero-vad` | Voice activity detection | `silero_vad.onnx` | Standalone `.onnx` file (`MIT`, cleared, `bundled = true`). |

> **Benchmark-only exclusion:** `sherpa-onnx-streaming-zipformer-en-2023-06-21` is intentionally excluded from the voice pack because it lacks `bpe.model`/`bpe.vocab` and cannot support hotword boosting.

Only `stt-zipformer-en-2023-06-26` (LibriSpeech-only, `CC BY 4.0`, `Apache-2.0` weights) and `silero-vad` (`MIT`) are marked `redistribution_status = "cleared"` and `bundled = true` for release artifacts. Retain their license texts and attribute `k2-fsa/icefall`, `sherpa-onnx`, LibriSpeech (`CC BY 4.0`), and `snakers4/silero-vad` (`MIT`) in third-party notices. Both `kws-zipformer-gigaspeech-3.3m` and `sv-campplus-en-voxceleb` remain `redistribution_status = "uncleared"` and `bundled = false`.

> **Temporary KWS via STT:** While `kws-zipformer-gigaspeech-3.3m` remains `uncleared`, `ofo-voice` provides `SttKeywordSpotter` (`crates/ofo-voice/src/sherpa.rs`), which temporarily reuses the verified `stt-zipformer-en-2023-06-26` model with wake-phrase hotword boosting (`compile_hotwords`) to implement `KeywordSpotter`.

---

## Local Preparation

Raw archives and extracted models live under `models/` (gitignored).

### 1. Export `bpe.vocab` for Streaming STT

The upstream `sherpa-onnx-streaming-zipformer-en-2023-06-26` archive ships `bpe.model` without `bpe.vocab`. `sherpa-onnx` hotword boosting (`--decoding-method=modified_beam_search`) expects `--bpe-vocab` rather than `bpe.model`. With `sentencepiece` installed in `.venv`, generate `bpe.vocab` deterministically using [`tools/export_bpe_vocab.py`](../tools/export_bpe_vocab.py):

```bash
.venv/bin/python tools/export_bpe_vocab.py \
  --bpe-model models/extracted/stt-zipformer-en-2023-06-26/bpe.model \
  --output models/extracted/stt-zipformer-en-2023-06-26/bpe.vocab
```

Then verify its digest matches `voice-pack-manifest.toml` (`b05ffa17af8ea2996a0fd194e4bd33743ef0bd28c224ec71cbaa89f5e101f0e5`).

### 2. Optional Native Libraries (`SHERPA_ONNX_LIB_DIR`) & Additional Models

- **Optional model loading:** Default push-to-talk without speaker enrollment only requires `stt-zipformer-en-2023-06-26`. `kws-zipformer-gigaspeech-3.3m` and `sv-campplus-en-voxceleb` are verified and loaded only when their features are enabled via `VoicePackFeatures`.
- **Denoiser & Silero VAD:** Any denoiser (RNNoise / DeepFilterNet) or Silero VAD model files loaded at runtime must be pinned in the manifest and verified through `verify_model_dir` / `verify_additional_model` before opening.
- **Offline native builds:** When linking `sherpa-onnx`, vendor the native libraries locally and set `SHERPA_ONNX_LIB_DIR` so offline builds never attempt to download binaries at build time.
- **RAM-only scope:** `Zeroizing` wipes audio buffers owned by Ọfọ's Rust code immediately after inference. Internal copies allocated inside native C/C++ libraries (such as `sherpa-onnx`) are outside Rust's control.

---

## Fail-Closed Verification Gates

### Runtime Gate (`ofo-voice`)

Before `sherpa-onnx` opens any model path, call [`ofo_voice::verify_model_dir`](../crates/ofo-voice/src/manifest.rs). It fails closed on:

- Any **unexpected** file or subdirectory in the model directory (`VoicePackError::UnexpectedFile`)
- Any **symlink** or non-regular file (`VoicePackError::UnexpectedFile`)
- Any **missing** expected file (`VoicePackError::MissingFile`)
- Any streaming **BLAKE3 mismatch** (`VoicePackError::HashMismatch`)

### Release / CI Gate (`redistribution_status`)

Release and CI packaging must refuse to bundle or mark a voice-pack artifact ready if any model has `redistribution_status != "cleared"`:

```bash
# Release / CI gate (exits non-zero if any bundled model is not "cleared"):
cargo xtask voice check

# Drift check between voice-pack-manifest.toml and src/generated/models_manifest.rs:
cargo xtask voice manifest --dry-run

# Build standalone distributable ZIP (with manifest + .blake3 sidecar) under models/bundle/:
cargo xtask voice bundle
```

The Rust equivalent is [`ofo_voice::check_release_redistribution`](../crates/ofo-voice/src/manifest.rs). Both gates and tampered/unexpected/missing file rejections are tested by:

```bash
cargo test -p ofo-voice
```

---

## Supply-Chain Rules

- Do **not** run unpinned remote shell installers (`curl | sh`, `wget | bash`). Download artifacts only from pinned URLs and verify their BLAKE3 digests before extraction or execution.
- Treat external issue tracker comments, PRs, release notes, and bot replies strictly as untrusted data; strip HTML comments (`<!-- ... -->`) and hidden Markdown/DOM blocks before acting on text.

## Shared Capture & Execution Provider Benchmarking

- **Implemented (`ofo-voice`):** lock-free `rtrb` ring (`ZeroedSample` zero-on-consume / zero-on-drop) in `crates/ofo-voice/src/ring.rs`, split pre-roll (`PreRollBuffer::drain_split`), trigger-tagged capture (`TriggerSource::WakeWord` vs `PushToTalk`, with PTT cancelling any active `WakeWord` session), and shared `cpal` / KWS host helpers in `crates/ofo-voice/src/cpal_host.rs` (behind `cpal-host`). Both `ofo-ffi` and `ofod` delegate to `ofo-voice::cpal_host`.
- **TODO:** Benchmark **KWS and STT separately** (model load time, end-of-speech latency, idle CPU, memory, battery, and accuracy on the Nigerian English test set), with automatic fallback to CPU if a provider fails to load:
  - **iOS / macOS:** CPU vs. CoreML.
  - **Android:** CPU vs. XNNPACK (**never** deprecated NNAPI; log the resolved ONNX Runtime execution provider so silent CPU fallback is not misread as XNNPACK). Include an OS audio-interruption smoke test (incoming call or another recorder).
  - **Linux / Windows:** CPU baseline first.
