import "dart:async";

import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/platform/android_overlay.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/utilities/app_logger.dart";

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

class VoiceIssueNotifier extends Notifier<VoiceIssue?> {
  @override
  VoiceIssue? build() => null;

  void set(VoiceIssue? issue) {
    state = issue;
  }

  void clear() {
    state = null;
  }
}

final voiceIssueProvider = NotifierProvider<VoiceIssueNotifier, VoiceIssue?>(
  VoiceIssueNotifier.new,
);

/// Single shared stream of public voice events so capture state and warm standby stay in sync
/// without opening duplicate bridge subscriptions.
final voicePublicEventsProvider = StreamProvider<VoicePublicEventDto>((ref) {
  return ref.watch(ofoBridgeProvider).voiceSubscribePublic();
});

class VoiceStateNotifier extends Notifier<VoiceCaptureState> {
  @override
  VoiceCaptureState build() {
    ref.listen<AsyncValue<VoicePublicEventDto>>(voicePublicEventsProvider, (_, next) {
      if (next.hasError && state.isActive) {
        state = VoiceCaptureState.idle;
        return;
      }
      final event = next.value;
      if (event != null) _handleEvent(event);
    });
    return VoiceCaptureState.idle;
  }

  void _handleEvent(VoicePublicEventDto event) {
    if (event.kind == "standby") return;
    switch (event.kind) {
      case "mic_active":
        if (event.active == true) {
          ref.read(voiceIssueProvider.notifier).clear();
          state = VoiceCaptureState.micActive;
        } else if (state.isListening) {
          state = VoiceCaptureState.listeningEnded;
        }
      case "wake_detected":
      case "listening_started":
        ref.read(voiceIssueProvider.notifier).clear();
        state = VoiceCaptureState.listening;
      case "listening_ended":
        ref.read(voiceIssueProvider.notifier).clear();
        state = VoiceCaptureState.listeningEnded;
      case "parsed":
        state = VoiceCaptureState.parsed;
      case "dispatched":
        state = VoiceCaptureState.dispatched;
      case "completed":
        state = VoiceCaptureState.completed;
      case "cancelled":
        ref.read(voiceIssueProvider.notifier).clear();
        state = VoiceCaptureState.idle;
      case "error":
        state = VoiceCaptureState.error;
    }
  }

  void set(VoiceCaptureState next) {
    state = next;
  }

  void clear() {
    ref.read(voiceIssueProvider.notifier).clear();
    state = VoiceCaptureState.idle;
  }

  bool get _canStart =>
      state == VoiceCaptureState.idle ||
      state == VoiceCaptureState.completed ||
      state == VoiceCaptureState.error ||
      state == VoiceCaptureState.unavailable;

  bool _starting = false;
  bool _pendingStop = false;

  Future<void> toggleTapCapture() async {
    if (_starting) {
      _pendingStop = true;
      return;
    }
    if (_canStart) {
      await _start();
    } else if (state.isListening) {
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
    if (state.isListening) {
      await _stop();
    }
  }

  Future<void> _start() async {
    _starting = true;
    _pendingStop = false;
    ref.read(voiceIssueProvider.notifier).clear();
    ref.read(voicePreviewProvider.notifier).dismiss();
    state = VoiceCaptureState.micActive;
    try {
      final micGranted = await AndroidOverlay.ensureMicPermission();
      if (!micGranted) {
        throw Exception("Microphone permission is required for voice commands.");
      }
      await ref.read(ofoBridgeProvider).voiceStart(surfaceId: homeSurfaceId);
      if (!ref.mounted) return;
      if (state == VoiceCaptureState.micActive) {
        state = VoiceCaptureState.listening;
      }
    } catch (error, stack) {
      AppLogger.error("voice.start", error, stack);
      _pendingStop = false;
      if (!ref.mounted) return;
      _applyError(error);
    } finally {
      _starting = false;
    }
    if (_pendingStop && ref.mounted && state.isListening) {
      _pendingStop = false;
      await _stop();
    }
  }

  Future<void> _stop() async {
    state = VoiceCaptureState.listeningEnded;
    try {
      final session = await ref.read(ofoBridgeProvider).voiceStop();
      if (!ref.mounted) return;
      if (!session.processing && state.isProcessing) {
        state = VoiceCaptureState.idle;
      }
    } catch (error, stack) {
      AppLogger.error("voice.stop", error, stack);
      if (!ref.mounted) return;
      _applyError(error);
    }
  }

  Future<void> cancel() async {
    _pendingStop = false;
    state = VoiceCaptureState.idle;
    try {
      await ref.read(ofoBridgeProvider).voiceCancel();
      if (!ref.mounted) return;
      ref.read(voiceIssueProvider.notifier).clear();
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
      ref.read(voiceIssueProvider.notifier).clear();
      state = VoiceCaptureState.idle;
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
    ref.read(voiceIssueProvider.notifier).set(issue);
    state = issue.kind == VoiceIssueKind.generic
        ? VoiceCaptureState.error
        : VoiceCaptureState.unavailable;
  }
}

final voiceCaptureStateProvider = NotifierProvider<VoiceStateNotifier, VoiceCaptureState>(
  VoiceStateNotifier.new,
);

/// Warm standby backed by `StandbyState::PausedWarm` in Rust: pauses new triggers while
/// models stay loaded. Never cancels an active capture. State follows the `standby` public
/// event so every UI surface stays in sync.
class VoiceListeningPausedNotifier extends Notifier<bool> {
  @override
  bool build() {
    ref.listen<AsyncValue<VoicePublicEventDto>>(voicePublicEventsProvider, (_, next) {
      final event = next.value;
      if (event != null && event.kind == "standby") {
        state = event.active ?? false;
      }
    });
    return false;
  }

  Future<void> setPaused(bool paused) async {
    final next = await ref.read(ofoBridgeProvider).voiceSetPaused(paused: paused);
    if (!ref.mounted) return;
    state = next;
  }

  Future<void> toggle() => setPaused(!state);
}

final voiceListeningPausedProvider = NotifierProvider<VoiceListeningPausedNotifier, bool>(
  VoiceListeningPausedNotifier.new,
);

class VoicePreviewNotifier extends Notifier<VoicePreviewDto?> {
  StreamSubscription<VoicePreviewDto>? _subscription;

  @override
  VoicePreviewDto? build() {
    final bridge = ref.watch(ofoBridgeProvider);
    _subscription?.cancel();
    _subscription = bridge.voiceSubscribePreview(surfaceId: homeSurfaceId).listen((preview) {
      state = preview;
    });
    ref.onDispose(() {
      _subscription?.cancel();
      unawaited(bridge.voiceUnsubscribePreview(surfaceId: homeSurfaceId));
    });
    return null;
  }

  void show(VoicePreviewDto preview) {
    state = preview;
  }

  void dismiss() {
    state = null;
  }
}

final voicePreviewProvider = NotifierProvider<VoicePreviewNotifier, VoicePreviewDto?>(
  VoicePreviewNotifier.new,
);
