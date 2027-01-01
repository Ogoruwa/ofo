import "dart:async";

import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/platform/local_notifications.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/utilities/sound_cues.dart";

/// Dedicated `InteractionSession` surface ID for the floating Desktop Mini-HUD.
///
/// Kept strictly separate from `"home"` and `"quick_actions"` so previews and
/// clarifications never cross-talk across UI surfaces.
const String miniHudSurfaceId = "mini_hud";

/// Combined ephemeral in-memory state scoped to [miniHudSurfaceId].
class MiniHudState {
  final VoicePreviewDto? preview;
  final CommandOutcomeDto? outcome;
  final bool micActive;

  const MiniHudState({this.preview, this.outcome, this.micActive = false});

  MiniHudState copyWith({
    VoicePreviewDto? preview,
    bool clearPreview = false,
    CommandOutcomeDto? outcome,
    bool clearOutcome = false,
    bool? micActive,
  }) {
    return MiniHudState(
      preview: clearPreview ? null : (preview ?? this.preview),
      outcome: clearOutcome ? null : (outcome ?? this.outcome),
      micActive: micActive ?? this.micActive,
    );
  }
}

/// Controller actions and ephemeral preview/outcome streams scoped strictly to [miniHudSurfaceId].
class MiniHudNotifier extends Notifier<MiniHudState> {
  StreamSubscription<VoicePreviewDto>? _subscription;

  @override
  MiniHudState build() {
    final running = ref.watch(nodeStatusProvider.select((s) => s.running));
    _subscription?.cancel();
    _subscription = null;
    if (!running) {
      return const MiniHudState();
    }
    final bridge = ref.watch(ofoBridgeProvider);
    _subscription = bridge
        .voiceSubscribePreview(surfaceId: miniHudSurfaceId)
        .listen(
          (preview) {
            if (preview.surfaceId == miniHudSurfaceId) {
              state = state.copyWith(preview: preview);
            }
          },
          onError: (Object error, StackTrace stack) {
            AppLogger.error("mini_hud.preview.stream", error, stack);
          },
        );
    ref.onDispose(() {
      _subscription?.cancel();
      _subscription = null;
      unawaited(bridge.voiceUnsubscribePreview(surfaceId: miniHudSurfaceId));
    });
    return const MiniHudState();
  }

  void dismissPreview() {
    state = state.copyWith(clearPreview: true);
  }

  void clearOutcome() {
    state = state.copyWith(clearOutcome: true);
  }

  Future<CommandOutcomeDto> submitText(String text) async {
    final trimmed = text.trim();
    if (trimmed.isEmpty) {
      throw ArgumentError("Enter a command.");
    }
    final outcome = await ref
        .read(ofoBridgeProvider)
        .submitCommandText(surfaceId: miniHudSurfaceId, text: trimmed);
    state = state.copyWith(outcome: outcome);
    return outcome;
  }

  Future<VoiceSessionDto> startVoice() async {
    final session = await ref.read(ofoBridgeProvider).voiceStart(surfaceId: miniHudSurfaceId);
    state = state.copyWith(micActive: session.micActive);
    return session;
  }

  Future<VoiceSessionDto> stopVoice() async {
    final session = await ref.read(ofoBridgeProvider).voiceStop();
    state = state.copyWith(micActive: session.micActive);
    return session;
  }

  Future<VoiceSessionDto> cancelVoice() async {
    final session = await ref.read(ofoBridgeProvider).voiceCancel();
    state = state.copyWith(micActive: session.micActive);
    return session;
  }

  Future<void> halt() async {
    SoundCues.playKillSwitch();
    await ref.read(ofoBridgeProvider).setLocalKill(killed: true);
    unawaited(LocalNotificationsService.showKillSwitch(targetLabel: "this device", cleared: false));
    state = state.copyWith(
      micActive: false,
      outcome: CommandOutcomeDto(
        status: "ok",
        message: "Remote control halted on this device.",
        surfaceId: miniHudSurfaceId,
        tier: 9,
        freshUnlockRequired: false,
        otpRequired: false,
        dispatchAttempted: false,
        resultStatus: "ok",
        pendingRequestIds: const [],
      ),
    );
  }
}

final miniHudProvider = NotifierProvider<MiniHudNotifier, MiniHudState>(MiniHudNotifier.new);
