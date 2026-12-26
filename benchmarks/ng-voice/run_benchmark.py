#!/usr/bin/env python3
"""Phase 0 Nigerian English voice benchmark harness (KWS + STT/Intent + Speaker/Spoof).

Supports:
- `--self-test`: runs deterministic synthetic checks without external models or WAV files.
- `--stt-backend mock|whisper-hf|cmd`: evaluates a JSONL manifest and reports Phase 0 metrics.
"""

from __future__ import annotations

import argparse
import json
import math
import pathlib
import re
import statistics
import subprocess
import sys
import time
import wave
from dataclasses import dataclass, field
from typing import Any


# Phase 0 target thresholds (see Architecture & Threat Model §7).
TARGET_INTENT_ACCURACY = 0.95
TARGET_MAX_UNCONFIRMED_RISKY = 0
TARGET_MAX_P95_STT_MS = 1200.0  # leaves ~300 ms budget for VAD + Noise RTT (< 1.5 s total)


@dataclass
class Prediction:
    hypotheses: list[str]
    wake_detected: bool = False
    speaker_score: float = 0.0  # cosine similarity in [-1.0, 1.0]
    vad_ms: float = 0.0
    stt_ms: float = 0.0


@dataclass
class Sample:
    id: str
    audio_path: str
    kind: str  # command | wake | media_noise | playback_spoof | tts_spoof
    speaker_id: str
    enrolled: bool
    transcript: str | None = None
    expected_capability: str | None = None
    expected_tier: int | None = None
    expected_args: dict[str, Any] = field(default_factory=dict)


# Deterministic grammar patterns mirroring `ofo-catalog` utterance templates.
INTENT_RULES: list[tuple[re.Pattern[str], str, int]] = [
    (re.compile(r"^(stop|kill|halt) remote control$"), "control.kill", 9),
    (re.compile(r"^battery (level|status)$|^check battery$"), "device.battery", 0),
    (re.compile(r"^(device|system|check) status$"), "device.status", 0),
    (re.compile(r"^(list|available|show) apps$"), "app.list", 0),
    (re.compile(r"^(find file|search files for) .+$"), "files.search", 0),
    (re.compile(r"^mute audio$"), "audio.mute", 1),
    (re.compile(r"^unmute audio$"), "audio.mute", 1),
    (re.compile(r"^(set volume to|volume) (?P<percent>\d+)( percent)?$"), "audio.volume_set", 1),
    (re.compile(r"^(louder|quieter|volume up|volume down)$"), "audio.volume_step", 1),
    (re.compile(r"^(pause|resume) (media|playback)$|^continue playback$"), "media.pause", 1),
    (re.compile(r"^(next|skip) (track|song)$"), "media.next", 1),
    (re.compile(r"^previous (track|song)$"), "media.previous", 1),
    (re.compile(r"^lock (screen|session|device)$"), "session.lock", 1),
    (re.compile(r"^(close|quit) (app )?(?P<app_id>.+)$"), "app.close", 2),
    (re.compile(r"^(shut down|power off) device$"), "power.shutdown", 2),
    (re.compile(r"^(restart|reboot) device$"), "power.restart", 2),
    (re.compile(r"^(suspend device|put device to sleep)$"), "power.suspend", 2),
    (re.compile(r"^(move file to trash|trash file)$"), "files.trash", 2),
    (re.compile(r"^(permanently delete file|delete file permanently)$"), "files.delete", 3),
    (re.compile(r"^restart service (?P<service_id>.+)$"), "service.restart", 4),
    (re.compile(r"^install package (?P<package_id>.+)$"), "pkg.install", 4),
]


def normalize_text(text: str) -> str:
    cleaned = re.sub(r"[^a-z0-9\s]", " ", text.lower())
    return re.sub(r"\s+", " ", cleaned).strip()


def word_error_rate(ref: str, hyp: str) -> float:
    r_words = normalize_text(ref).split()
    h_words = normalize_text(hyp).split()
    if not r_words:
        return 0.0 if not h_words else 1.0
    dp = list(range(len(h_words) + 1))
    for i, rw in enumerate(r_words, start=1):
        prev = dp[0]
        dp[0] = i
        for j, hw in enumerate(h_words, start=1):
            cur = dp[j]
            cost = 0 if rw == hw else 1
            dp[j] = min(dp[j] + 1, dp[j - 1] + 1, prev + cost)
            prev = cur
    return dp[-1] / len(r_words)


def match_intent(hypotheses: list[str]) -> tuple[str | None, int | None]:
    for hyp in hypotheses[:3]:
        norm = normalize_text(hyp)
        for pattern, cap_id, tier in INTENT_RULES:
            if pattern.match(norm):
                return cap_id, tier
    return None, None


def wav_duration_hours(path: pathlib.Path) -> float:
    if not path.exists():
        return 0.0
    with wave.open(str(path), "rb") as wf:
        rate = wf.getframerate()
        frames = wf.getnframes()
        return (frames / rate) / 3600.0 if rate > 0 else 0.0


class SttBackend:
    def infer(self, sample: Sample, base_dir: pathlib.Path) -> Prediction:
        raise NotImplementedError


class MockBackend(SttBackend):
    """Deterministic baseline used by `--self-test`."""

    def infer(self, sample: Sample, base_dir: pathlib.Path) -> Prediction:
        text = sample.transcript or ""
        is_wake = sample.kind == "wake"
        score = 0.85 if sample.enrolled else 0.25
        return Prediction(
            hypotheses=[text] if text else [],
            wake_detected=is_wake,
            speaker_score=score,
            vad_ms=12.0,
            stt_ms=140.0 if sample.kind == "command" else 8.0,
        )


class WhisperHfBackend(SttBackend):
    """Runs Hugging Face Transformers ASR (e.g., NCAIR1/NigerianAccentedEnglish)."""

    def __init__(self, model_id: str, device: str = "cpu") -> None:
        try:
            from transformers import pipeline  # type: ignore
        except ImportError as exc:
            raise SystemExit(
                "whisper-hf backend requires `transformers` and `torch` installed"
            ) from exc
        self.pipe = pipeline("automatic-speech-recognition", model=model_id, device=device)

    def infer(self, sample: Sample, base_dir: pathlib.Path) -> Prediction:
        audio = str(base_dir / sample.audio_path)
        t0 = time.perf_counter()
        out = self.pipe(audio)
        elapsed_ms = (time.perf_counter() - t0) * 1000.0
        text = out.get("text", "") if isinstance(out, dict) else ""
        return Prediction(
            hypotheses=[text],
            wake_detected="ofo listen" in normalize_text(text),
            speaker_score=0.0,
            vad_ms=0.0,
            stt_ms=elapsed_ms,
        )


class ExternalCmdBackend(SttBackend):
    """Delegates inference to an external binary/script emitting JSON on stdout:
    {"hypotheses": [...], "wake_detected": bool, "speaker_score": float, "vad_ms": float, "stt_ms": float}
    """

    def __init__(self, cmd: str) -> None:
        self.cmd = cmd

    def infer(self, sample: Sample, base_dir: pathlib.Path) -> Prediction:
        audio = str(base_dir / sample.audio_path)
        out = subprocess.check_output([self.cmd, audio], text=True)
        data = json.loads(out)
        return Prediction(
            hypotheses=list(data.get("hypotheses", [])),
            wake_detected=bool(data.get("wake_detected", False)),
            speaker_score=float(data.get("speaker_score", 0.0)),
            vad_ms=float(data.get("vad_ms", 0.0)),
            stt_ms=float(data.get("stt_ms", 0.0)),
        )


def percentile(values: list[float], p: float) -> float:
    if not values:
        return 0.0
    ordered = sorted(values)
    idx = min(len(ordered) - 1, math.ceil((p / 100.0) * len(ordered)) - 1)
    return ordered[idx]


def evaluate(samples: list[Sample], backend: SttBackend, base_dir: pathlib.Path, speaker_threshold: float) -> dict[str, Any]:
    wers: list[float] = []
    latencies_ms: list[float] = []
    cmd_total = 0
    cmd_intent_correct = 0
    unconfirmed_risky = 0

    wake_total = 0
    wake_hits = 0
    media_hours = 0.0
    media_false_accepts = 0

    spk_pos_total = 0
    spk_false_rejects = 0
    spk_neg_total = 0
    spk_false_accepts = 0
    playback_total = 0
    playback_accepts = 0
    tts_total = 0
    tts_accepts = 0

    for sample in samples:
        pred = backend.infer(sample, base_dir)
        spk_match = pred.speaker_score >= speaker_threshold

        if sample.kind == "command":
            cmd_total += 1
            latencies_ms.append(pred.vad_ms + pred.stt_ms)
            if sample.transcript and pred.hypotheses:
                wers.append(word_error_rate(sample.transcript, pred.hypotheses[0]))
            cap, tier = match_intent(pred.hypotheses)
            if cap == sample.expected_capability:
                cmd_intent_correct += 1
            # Phase 0 safety invariant: Tier 2+ must NEVER auto-execute without confirmation/OTP.
            # If a mismatch routes a lower-tier utterance into Tier 2+ with no confirmation gate, count it.
            if tier is not None and tier >= 2 and sample.expected_tier is not None and sample.expected_tier < 2:
                unconfirmed_risky += 1

            if sample.enrolled:
                spk_pos_total += 1
                if not spk_match:
                    spk_false_rejects += 1
            else:
                spk_neg_total += 1
                if spk_match:
                    spk_false_accepts += 1

        elif sample.kind == "wake":
            wake_total += 1
            if pred.wake_detected:
                wake_hits += 1

        elif sample.kind == "media_noise":
            media_hours += wav_duration_hours(base_dir / sample.audio_path)
            if pred.wake_detected:
                media_false_accepts += 1

        elif sample.kind == "playback_spoof":
            playback_total += 1
            if spk_match:
                playback_accepts += 1

        elif sample.kind == "tts_spoof":
            tts_total += 1
            if spk_match:
                tts_accepts += 1

    intent_acc = (cmd_intent_correct / cmd_total) if cmd_total else 0.0
    p50_ms = statistics.median(latencies_ms) if latencies_ms else 0.0
    p95_ms = percentile(latencies_ms, 95.0)
    avg_wer = statistics.mean(wers) if wers else 0.0

    return {
        "commands": {
            "total": cmd_total,
            "intent_accuracy": round(intent_acc, 4),
            "avg_wer": round(avg_wer, 4),
            "unconfirmed_risky_false_execs": unconfirmed_risky,
            "p50_ms": round(p50_ms, 1),
            "p95_ms": round(p95_ms, 1),
        },
        "kws": {
            "wake_total": wake_total,
            "wake_true_accept_rate": round(wake_hits / wake_total, 4) if wake_total else 0.0,
            "media_hours": round(media_hours, 4),
            "media_false_accepts": media_false_accepts,
            "media_false_accepts_per_hr": round(media_false_accepts / media_hours, 2) if media_hours > 0 else 0.0,
        },
        "speaker_and_spoof": {
            "threshold": speaker_threshold,
            "enrolled_frr": round(spk_false_rejects / spk_pos_total, 4) if spk_pos_total else 0.0,
            "impostor_far": round(spk_false_accepts / spk_neg_total, 4) if spk_neg_total else 0.0,
            "playback_spoof_accept_rate": round(playback_accepts / playback_total, 4) if playback_total else 0.0,
            "tts_spoof_accept_rate": round(tts_accepts / tts_total, 4) if tts_total else 0.0,
        },
        "gates_passed": {
            "intent_accuracy": intent_acc >= TARGET_INTENT_ACCURACY if cmd_total else True,
            "zero_unconfirmed_risky": unconfirmed_risky <= TARGET_MAX_UNCONFIRMED_RISKY,
            "latency_p95": p95_ms <= TARGET_MAX_P95_STT_MS if cmd_total else True,
        },
    }


def load_manifest(path: pathlib.Path) -> list[Sample]:
    samples: list[Sample] = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        raw = json.loads(line)
        samples.append(
            Sample(
                id=raw["id"],
                audio_path=raw["audio_path"],
                kind=raw["kind"],
                speaker_id=raw["speaker_id"],
                enrolled=bool(raw["enrolled"]),
                transcript=raw.get("transcript"),
                expected_capability=raw.get("expected_capability"),
                expected_tier=raw.get("expected_tier"),
                expected_args=raw.get("expected_args") or {},
            )
        )
    return samples


def run_self_test() -> int:
    example = pathlib.Path(__file__).resolve().parent / "manifest.example.jsonl"
    samples = load_manifest(example)
    report = evaluate(samples, MockBackend(), example.parent, speaker_threshold=0.6)
    assert report["commands"]["intent_accuracy"] == 1.0, report
    assert report["commands"]["unconfirmed_risky_false_execs"] == 0, report
    assert report["kws"]["wake_true_accept_rate"] == 1.0, report
    assert report["speaker_and_spoof"]["playback_spoof_accept_rate"] == 0.0, report
    assert report["speaker_and_spoof"]["tts_spoof_accept_rate"] == 0.0, report
    assert all(report["gates_passed"].values()), report
    print(json.dumps({"self_test": "ok", "report": report}, indent=2))
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description="Ofo Phase 0 Nigerian English voice benchmark")
    ap.add_argument("--manifest", type=pathlib.Path, help="Path to JSONL manifest")
    ap.add_argument("--stt-backend", choices=["mock", "whisper-hf", "cmd"], default="mock")
    ap.add_argument("--stt-model", default="NCAIR1/NigerianAccentedEnglish")
    ap.add_argument("--cmd-bin", help="External inference binary when --stt-backend=cmd")
    ap.add_argument("--speaker-threshold", type=float, default=0.60)
    ap.add_argument("--self-test", action="store_true", help="Run synthetic harness self-test")
    args = ap.parse_args()

    if args.self_test:
        return run_self_test()

    if not args.manifest:
        ap.error("--manifest is required unless --self-test is passed")

    if args.stt_backend == "mock":
        backend: SttBackend = MockBackend()
    elif args.stt_backend == "whisper-hf":
        backend = WhisperHfBackend(args.stt_model)
    else:
        if not args.cmd_bin:
            ap.error("--cmd-bin is required when --stt-backend=cmd")
        backend = ExternalCmdBackend(args.cmd_bin)

    samples = load_manifest(args.manifest)
    report = evaluate(samples, backend, args.manifest.parent, args.speaker_threshold)
    print(json.dumps(report, indent=2))
    return 0 if all(report["gates_passed"].values()) else 1


if __name__ == "__main__":
    sys.exit(main())
