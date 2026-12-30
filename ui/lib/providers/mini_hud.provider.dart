import "dart:async";

import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/platform/local_notifications.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/utilities/sound_cues.dart";

/// Dedicated `InteractionSession` surface ID for the floating Desktop Mini-HUD.
///
/// Kept strictly separate from `"home"` and `"quick_actions"` so previews and
/// clarifications never cross-talk across UI surfaces.
const String miniHudSurfaceId = "mini_hud";

/// Strictly ephemeral in-memory **Command receipt** stream scoped
/// to [miniHudSurfaceId].
class MiniHudPreviewNotifier extends Notifier<VoicePreviewDto?> {
  StreamSubscription<VoicePreviewDto>? _subscription;

  @override
  VoicePreviewDto? build() {
    final bridge = ref.watch(ofoBridgeProvider);
    _subscription?.cancel();
    _subscription = bridge.voiceSubscribePreview(surfaceId: miniHudSurfaceId).listen((preview) {
      if (preview.surfaceId == miniHudSurfaceId) {
        state = preview;
      }
    });
    ref.onDispose(() {
      _subscription?.cancel();
      unawaited(bridge.voiceUnsubscribePreview(surfaceId: miniHudSurfaceId));
    });
    return null;
  }

  void dismiss() {
    state = null;
  }
}

final miniHudPreviewProvider = NotifierProvider<MiniHudPreviewNotifier, VoicePreviewDto?>(
  MiniHudPreviewNotifier.new,
);

/// Strictly ephemeral in-memory outcome for the last text command or Halt
/// triggered from the Mini-HUD.
class MiniHudOutcomeNotifier extends Notifier<CommandOutcomeDto?> {
  @override
  CommandOutcomeDto? build() => null;

  void set(CommandOutcomeDto? outcome) {
    state = outcome;
  }

  void clear() {
    state = null;
  }
}

final miniHudOutcomeProvider = NotifierProvider<MiniHudOutcomeNotifier, CommandOutcomeDto?>(
  MiniHudOutcomeNotifier.new,
);

/// Controller actions scoped to [miniHudSurfaceId].
class MiniHudActionsNotifier extends Notifier<bool> {
  @override
  bool build() => false;

  Future<CommandOutcomeDto> submitText(String text) async {
    final trimmed = text.trim();
    if (trimmed.isEmpty) {
      throw ArgumentError("Enter a command.");
    }
    final outcome = await ref
        .read(ofoBridgeProvider)
        .submitCommandText(surfaceId: miniHudSurfaceId, text: trimmed);
    ref.read(miniHudOutcomeProvider.notifier).set(outcome);
    return outcome;
  }

  Future<VoiceSessionDto> startVoice() async {
    final session = await ref.read(ofoBridgeProvider).voiceStart(surfaceId: miniHudSurfaceId);
    state = session.micActive;
    return session;
  }

  Future<VoiceSessionDto> stopVoice() async {
    final session = await ref.read(ofoBridgeProvider).voiceStop();
    state = session.micActive;
    return session;
  }

  Future<VoiceSessionDto> cancelVoice() async {
    final session = await ref.read(ofoBridgeProvider).voiceCancel();
    state = session.micActive;
    return session;
  }

  Future<void> halt() async {
    SoundCues.playKillSwitch();
    await ref.read(ofoBridgeProvider).setLocalKill(killed: true);
    unawaited(LocalNotificationsService.showKillSwitch(targetLabel: "this device", cleared: false));
    state = false;
    ref
        .read(miniHudOutcomeProvider.notifier)
        .set(
          CommandOutcomeDto(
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

final miniHudMicActiveProvider = NotifierProvider<MiniHudActionsNotifier, bool>(
  MiniHudActionsNotifier.new,
);
