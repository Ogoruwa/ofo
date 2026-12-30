import "dart:async";

import "package:audioplayers/audioplayers.dart";
import "package:flutter/foundation.dart";

import "package:ofo_ozi/utilities/app_logger.dart";

/// Short, fire-and-forget UI sound cues loaded from `assets/sounds/`.
///
/// Failures (missing platform plugin in tests, muted audio device, etc.) are swallowed so
/// sound playback never blocks or fails voice capture or Halt/Kill actions.
class SoundCues {
  SoundCues._();

  static const String _listenStart = "sounds/listen_start.wav";
  static const String _listenStop = "sounds/listen_stop.wav";
  static const String _listenCancel = "sounds/listen_cancel.wav";
  static const String _killSwitch = "sounds/kill_switch.wav";

  /// Optional test override; when `true`, no platform audio calls are made.
  @visibleForTesting
  static bool disabled = false;

  static AudioPlayer? _player;

  static AudioPlayer _getPlayer() {
    final existing = _player;
    if (existing != null) return existing;
    final created = AudioPlayer()
      ..setReleaseMode(ReleaseMode.stop)
      ..setPlayerMode(PlayerMode.lowLatency);
    _player = created;
    return created;
  }

  static void playListenStart() => _play(_listenStart);
  static void playListenStop() => _play(_listenStop);
  static void playListenCancel() => _play(_listenCancel);
  static void playKillSwitch() => _play(_killSwitch);

  static void _play(String assetPath) {
    if (disabled) return;
    unawaited(
      Future<void>(() async {
        try {
          final player = _getPlayer();
          await player.stop();
          await player.play(AssetSource(assetPath));
        } catch (error, stack) {
          AppLogger.error("sound_cues.$assetPath", error, stack);
        }
      }),
    );
  }
}
