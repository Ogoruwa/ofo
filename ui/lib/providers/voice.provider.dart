import "dart:async";

import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/platform/android_overlay.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/widgets/command_receipt.widget.dart";

const String homeSurfaceId = "home";

enum VoiceCaptureState {
  idle("Tap to speak"),
  micActive("Listening"),
  listening("Listening"),
  listeningEnded("Processing"),
  parsed("Processing"),
  dispatched("Processing"),
  completed("Tap to speak"),
  awaitingConfirmation("Awaiting confirmation"),
  error("Voice error"),
  unavailable("Voice unavailable");

  final String label;

  const VoiceCaptureState(this.label);

  bool get isListening =>
      this == VoiceCaptureState.micActive || this == VoiceCaptureState.listening;

  bool get isProcessing =>
      this == VoiceCaptureState.listeningEnded ||
      this == VoiceCaptureState.parsed ||
      this == VoiceCaptureState.dispatched;

  bool get isActive =>
      isListening || isProcessing || this == VoiceCaptureState.awaitingConfirmation;
}

enum VoiceIssueKind { microphone, daemonDisconnected, unavailable, generic }

class VoiceIssue {
  final VoiceIssueKind kind;
  final String message;
  final bool offerTypeInstead;

  const VoiceIssue({required this.kind, required this.message, this.offerTypeInstead = false});
}

/// Combined state for the home voice dock: capture lifecycle, recoverable issue, and warm standby.
class VoiceState {
  final VoiceCaptureState capture;
  final VoiceIssue? issue;
  final bool paused;

  const VoiceState({this.capture = VoiceCaptureState.idle, this.issue, this.paused = false});

  VoiceState copyWith({
    VoiceCaptureState? capture,
    VoiceIssue? issue,
    bool clearIssue = false,
    bool? paused,
  }) {
    return VoiceState(
      capture: capture ?? this.capture,
      issue: clearIssue ? null : (issue ?? this.issue),
      paused: paused ?? this.paused,
    );
  }
}

/// Single shared stream of public voice events so capture state and warm standby stay in sync
/// without opening duplicate bridge subscriptions.
final voicePublicEventsProvider = StreamProvider<VoicePublicEventDto>((ref) {
  final running = ref.watch(nodeStatusProvider.select((s) => s.running));
  if (!running) {
    return const Stream.empty();
  }
  return ref.watch(ofoBridgeProvider).voiceSubscribePublic();
});

class VoiceStateNotifier extends Notifier<VoiceState> {
  @override
  VoiceState build() {
    ref.listen<AsyncValue<VoicePublicEventDto>>(voicePublicEventsProvider, (_, next) {
      if (next.hasError && state.capture.isActive) {
        state = state.copyWith(capture: VoiceCaptureState.idle);
        return;
      }
      final event = next.value;
      if (event != null) _handleEvent(event);
    });
    return const VoiceState();
  }

  void _handleEvent(VoicePublicEventDto event) {
    switch (event.kind) {
      case "standby":
        state = state.copyWith(paused: event.active ?? false);
      case "mic_active":
        if (event.active == true) {
          state = state.copyWith(capture: VoiceCaptureState.micActive, clearIssue: true);
        } else if (state.capture.isListening) {
          state = state.copyWith(capture: VoiceCaptureState.listeningEnded);
        }
      case "wake_detected":
      case "listening_started":
        state = state.copyWith(capture: VoiceCaptureState.listening, clearIssue: true);
      case "listening_ended":
        state = state.copyWith(capture: VoiceCaptureState.listeningEnded, clearIssue: true);
      case "parsed":
        state = state.copyWith(capture: VoiceCaptureState.parsed);
      case "dispatched":
        state = state.copyWith(capture: VoiceCaptureState.dispatched);
      case "completed":
        state = state.copyWith(capture: VoiceCaptureState.completed);
      case "timed_out":
        state = state.copyWith(
          capture: VoiceCaptureState.idle,
          issue: const VoiceIssue(
            kind: VoiceIssueKind.generic,
            message: "Listening timed out after 30 seconds. Tap to try again.",
          ),
        );
      case "cancelled":
        state = state.copyWith(capture: VoiceCaptureState.idle, clearIssue: true);
      case "error":
        state = state.copyWith(capture: VoiceCaptureState.error);
    }
  }

  void set(VoiceCaptureState next) {
    state = state.copyWith(capture: next);
  }

  void setIssue(VoiceIssue? issue) {
    state = state.copyWith(issue: issue, clearIssue: issue == null);
  }

  void clear() {
    state = state.copyWith(capture: VoiceCaptureState.idle, clearIssue: true);
  }

  /// Pauses or resumes warm standby (`StandbyState::PausedWarm` in Rust).
  Future<void> setPaused(bool paused) async {
    final next = await ref.read(ofoBridgeProvider).voiceSetPaused(paused: paused);
    if (!ref.mounted) return;
    state = state.copyWith(paused: next);
  }

  bool get _canStart =>
      state.capture == VoiceCaptureState.idle ||
      state.capture == VoiceCaptureState.completed ||
      state.capture == VoiceCaptureState.error ||
      state.capture == VoiceCaptureState.unavailable;

  bool _starting = false;
  bool _pendingStop = false;

  Future<void> toggleTapCapture() async {
    if (_starting) {
      _pendingStop = true;
      return;
    }
    if (_canStart) {
      await _start();
    } else if (state.capture.isListening) {
      await _stop();
    } else {
      await cancel();
    }
  }

  Future<void> startHoldCapture() async {
    if (_starting) return;
    if (_canStart) {
      await _start();
    }
  }

  Future<void> endHoldCapture() async {
    if (_starting) {
      _pendingStop = true;
      return;
    }
    if (state.capture.isListening) {
      await _stop();
    }
  }

  Future<void> _start() async {
    _starting = true;
    _pendingStop = false;
    ref.read(voicePreviewProvider.notifier).dismiss();
    state = state.copyWith(capture: VoiceCaptureState.micActive, clearIssue: true);
    try {
      final micGranted = await AndroidOverlay.ensureMicPermission();
      if (!micGranted) {
        throw Exception("Microphone permission is required for voice commands.");
      }
      await ref.read(ofoBridgeProvider).voiceStart(surfaceId: homeSurfaceId);
      if (!ref.mounted) return;
      if (state.capture == VoiceCaptureState.micActive) {
        state = state.copyWith(capture: VoiceCaptureState.listening);
      }
    } catch (error, stack) {
      AppLogger.error("voice.start", error, stack);
      _pendingStop = false;
      if (!ref.mounted) return;
      _applyError(error);
    } finally {
      _starting = false;
    }
    if (_pendingStop && ref.mounted && state.capture.isListening) {
      _pendingStop = false;
      await _stop();
    }
  }

  Future<void> _stop() async {
    state = state.copyWith(capture: VoiceCaptureState.listeningEnded);
    try {
      final session = await ref.read(ofoBridgeProvider).voiceStop();
      if (!ref.mounted) return;
      if (!session.processing && state.capture.isProcessing) {
        state = state.copyWith(capture: VoiceCaptureState.idle);
      }
    } catch (error, stack) {
      final msg = error.toString().toLowerCase();
      if (msg.contains("no active microphone capture")) {
        if (!ref.mounted) return;
        state = state.copyWith(capture: VoiceCaptureState.idle, clearIssue: true);
        return;
      }
      AppLogger.error("voice.stop", error, stack);
      if (!ref.mounted) return;
      _applyError(error);
    }
  }

  Future<void> cancel() async {
    _pendingStop = false;
    state = state.copyWith(capture: VoiceCaptureState.idle);
    try {
      await ref.read(ofoBridgeProvider).voiceCancel();
      if (!ref.mounted) return;
      state = state.copyWith(clearIssue: true);
    } catch (error, stack) {
      AppLogger.error("voice.cancel", error, stack);
      if (!ref.mounted) return;
      _applyError(error);
    }
  }

  void _applyError(Object error) {
    final raw = error.toString();
    final lower = raw.toLowerCase();
    // Auto-stop or cancel already ended the capture — reset cleanly instead of
    // falsely matching "microphone"/"capture" and showing a permission error.
    if (lower.contains("no active microphone capture") || lower.contains("no active capture")) {
      state = state.copyWith(capture: VoiceCaptureState.idle, clearIssue: true);
      return;
    }
    if (lower.contains("exceeded maximum duration") || lower.contains("timed out")) {
      state = state.copyWith(
        capture: VoiceCaptureState.idle,
        issue: const VoiceIssue(
          kind: VoiceIssueKind.generic,
          message: "Listening timed out after 30 seconds. Tap to try again.",
        ),
      );
      return;
    }
    final VoiceIssue issue;
    if (lower.contains("target-only") ||
        lower.contains("target only") ||
        lower.contains("cannot send commands or use voice")) {
      issue = const VoiceIssue(
        kind: VoiceIssueKind.unavailable,
        message: "Voice needs a Controller node. This Device is Target-only.",
      );
    } else if (lower.contains("microphone") ||
        lower.contains("permission") ||
        lower.contains("record audio") ||
        lower.contains("capture")) {
      issue = const VoiceIssue(
        kind: VoiceIssueKind.microphone,
        message: "Microphone access is needed. Allow it in Settings, or type instead.",
      );
    } else if (lower.contains("daemon") ||
        lower.contains("not connected") ||
        lower.contains("not running") ||
        lower.contains("connection") ||
        lower.contains("socket")) {
      issue = const VoiceIssue(
        kind: VoiceIssueKind.daemonDisconnected,
        message: "The Ọfọ node is not connected. Start Ọfọ on this Device, then retry.",
      );
    } else if (lower.contains("not enabled") || lower.contains("models")) {
      issue = const VoiceIssue(
        kind: VoiceIssueKind.unavailable,
        message: "Voice is unavailable on this Device. Type a command instead.",
      );
    } else {
      issue = const VoiceIssue(
        kind: VoiceIssueKind.generic,
        message: "Voice could not start. Try again, or type instead.",
      );
    }
    state = state.copyWith(
      issue: issue,
      capture: issue.kind == VoiceIssueKind.generic
          ? VoiceCaptureState.error
          : VoiceCaptureState.unavailable,
    );
  }
}

final voiceStateProvider = NotifierProvider<VoiceStateNotifier, VoiceState>(
  VoiceStateNotifier.new,
);

class VoicePreviewNotifier extends Notifier<VoicePreviewDto?> {
  StreamSubscription<VoicePreviewDto>? _subscription;

  @override
  VoicePreviewDto? build() {
    final running = ref.watch(nodeStatusProvider.select((s) => s.running));
    _subscription?.cancel();
    _subscription = null;
    if (!running) {
      return null;
    }
    final bridge = ref.watch(ofoBridgeProvider);
    _subscription = bridge
        .voiceSubscribePreview(surfaceId: homeSurfaceId)
        .listen(
          (preview) {
            _logIfError(preview);
            state = preview;
          },
          onError: (Object error, StackTrace stack) {
            AppLogger.error("voice.preview.stream", error, stack);
          },
        );
    ref.onDispose(() {
      _subscription?.cancel();
      _subscription = null;
      unawaited(bridge.voiceUnsubscribePreview(surfaceId: homeSurfaceId));
    });
    return null;
  }

  void show(VoicePreviewDto preview) {
    state = preview;
  }

  void _logIfError(VoicePreviewDto preview) {
    final receipt = CommandReceipt.fromVoicePreview(preview);
    if (!receipt.isError) return;
    // Log only a fixed error category — never log `receipt.input` / `heardText` (transcripts).
    final lower = receipt.message.trim().toLowerCase();
    final code = lower.startsWith("not sent:")
        ? "not_sent"
        : lower.startsWith("speech recognition failed")
        ? "stt_failed"
        : lower.startsWith("no response from target")
        ? "no_response"
        : "request_failed";
    AppLogger.error("command.receipt.error", code);
  }

  void dismiss() {
    state = null;
  }
}

final voicePreviewProvider = NotifierProvider<VoicePreviewNotifier, VoicePreviewDto?>(
  VoicePreviewNotifier.new,
);
