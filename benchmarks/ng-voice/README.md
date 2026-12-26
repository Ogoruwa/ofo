# Nigerian English Voice Benchmark (`ng-voice`)

Phase 0 offline benchmark for Ofo's local voice pipeline (`ofo-voice`), covering **all three** stages:

1. **KWS (Wake Phrase):** True-accept rate on `"Ofo, listen"` (and custom 2–4 word phrases) vs. false-accepts per hour on background Nigerian TV/radio/music.
2. **STT + Deterministic Intent Matching:** Word Error Rate (WER), top-1 / top-3 intent accuracy across the 27 `ofo-catalog` capabilities, unconfirmed Tier 2+ false-execution count (**must be 0**), and CPU latency (`< 1.5 s` end-of-speech budget).
3. **Speaker Verification & Anti-Spoofing:** Equal Error Rate (EER) across consented speakers, over-the-air playback spoof acceptance rate, and synthetic TTS (`YarnGPT2b`) spoof acceptance rate.

> Raw audio recordings live under `recordings/` (already excluded by `.gitignore`). Never commit raw user audio or transcripts.

---

## Directory Layout

```text
benchmarks/ng-voice/
├── README.md
├── manifest.example.jsonl   # Sample manifest showing all 5 sample kinds
├── run_benchmark.py         # Benchmark harness (KWS, STT+Intent, Speaker/Spoof, Latency)
└── recordings/              # Gitignored: your local 16 kHz mono WAVs + manifest.jsonl
```

---

## Manifest Schema (`recordings/manifest.jsonl`)

One JSON object per line (`16 kHz`, 16-bit PCM mono WAVs):

| Field | Type | Description |
| --- | --- | --- |
| `id` | `string` | Unique clip identifier |
| `audio_path` | `string` | Path to 16 kHz mono WAV (relative to manifest directory) |
| `kind` | `string` | One of `command`, `wake`, `media_noise`, `playback_spoof`, `tts_spoof` |
| `speaker_id` | `string` | Enrolled/test speaker ID (or `"media"` for background noise) |
| `enrolled` | `bool` | `true` if `speaker_id` is the enrolled controller voice |
| `snr_db` | `number?` | Optional approximate SNR (`null` for clean) |
| `transcript` | `string?` | Ground-truth text (for `command` / `wake` WER scoring) |
| `expected_capability` | `string?` | Expected `ofo-catalog` ID (e.g. `audio.mute`, `files.search`) |
| `expected_tier` | `int?` | Expected risk tier (`0`, `1`, `2`, `3`, `4`, `9`) |
| `expected_args` | `object?` | Expected parsed slot values (e.g. `{"percent": 40}`) |

---

## Recommended Backends & Setup

Create a local benchmark environment (separate from `.venv` if heavy ML deps are needed):

* **STT:**
  * [`NCAIR1/NigerianAccentedEnglish`](https://huggingface.co/NCAIR1/NigerianAccentedEnglish) (Whisper Small fine-tuned on Nigerian English; export/quantize to INT8 ONNX or CTranslate2 to measure real CPU latency).
  * `sherpa-onnx` Zipformer / Whisper ONNX baseline for comparison.
* **KWS:**
  * [`voicute/onnx-wakeword`](https://github.com/voicute/onnx-wakeword) (tiny ONNX/TFLite Causal-TCN) and/or `sherpa-onnx` Zipformer open-vocabulary KWS.
* **Denoiser + VAD + Speaker ID:**
  * `RNNoise` / `DeepFilterNet` + `Silero VAD` + `WeSpeaker` / `3D-Speaker` CAM++ ONNX (`sherpa-onnx`).
* **Synthetic Test & Spoof Audio (benchmark-only, never shipped in Ofo):**
  * [`saheedniyi/YarnGPT2b`](https://huggingface.co/saheedniyi/YarnGPT2b) to synthesize `tts_spoof` clips (played over a speaker into the mic) and extra `command` coverage.

---

## Usage

Run the built-in self-test (no models or audio required):

```bash
python3 benchmarks/ng-voice/run_benchmark.py --self-test
```

Run against your local manifest with pluggable backends (`mock`, `whisper-hf`, `sherpa-onnx`, or `--cmd-json` for external binaries):

```bash
python3 benchmarks/ng-voice/run_benchmark.py \
  --manifest benchmarks/ng-voice/recordings/manifest.jsonl \
  --stt-backend whisper-hf \
  --stt-model NCAIR1/NigerianAccentedEnglish
```
