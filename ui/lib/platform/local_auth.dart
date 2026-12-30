import "dart:io";

import "package:flutter/foundation.dart";
import "package:flutter/services.dart";

import "package:ofo_ozi/bridge/ofo_bridge.dart";
import "package:ofo_ozi/utilities/app_logger.dart";

/// Thin wrapper around the native `org.ofo.ofo_ozi/local_auth` channel on Android
/// (`OfoLocalAuth` / `BiometricPrompt.CryptoObject`) and iOS (`OfoLocalAuth` / `LAContext`).
///
/// The challenge bytes are wrapped in hardware-backed storage and handed directly to Rust
/// on unlock — plaintext proof bytes never return to Dart.
class LocalAuthPlatform {
  LocalAuthPlatform._();

  static const MethodChannel _channel = MethodChannel("org.ofo.ofo_ozi/local_auth");

  static bool get isSupported =>
      !kIsWeb && (Platform.isAndroid || Platform.isIOS || Platform.isLinux);

  /// Returns `true` when [error] indicates that a fresh local unlock is required
  /// (`ERROR_CODE_NEEDS_UNLOCK = 11`).
  static bool needsUnlock(Object error) {
    return error.toString().contains("(code 11)");
  }

  /// Runs [action], automatically prompting for OS local unlock and retrying once if Rust
  /// rejects the call for missing fresh local unlock.
  static Future<T> runWithUnlock<T>(OfoBridge bridge, Future<T> Function() action) async {
    try {
      return await action();
    } catch (error) {
      if (!needsUnlock(error)) rethrow;
      AppLogger.info("local_auth", "Action requires fresh local unlock; prompting user.");
      final unlocked = await unlockWithOsPrompt(bridge);
      if (!unlocked) rethrow;
      return action();
    }
  }

  /// Runs the full OS-native fresh local unlock flow. Returns `true` if Rust verified the
  /// unlock challenge and opened the local unlock window.
  static Future<bool> unlockWithOsPrompt(OfoBridge bridge) async {
    if (!isSupported) return false;
    try {
      if (Platform.isLinux) {
        final token = await bridge.localAuthBegin();
        return token.isNotEmpty;
      }
      final challenge = await bridge.localAuthBegin();
      if (challenge.isEmpty) return false;
      final prepared =
          await _channel.invokeMethod<bool>("prepare", <String, Object>{"challenge": challenge}) ??
          false;
      if (!prepared) {
        AppLogger.error("local_auth.prepare", "Native keystore failed to prepare challenge.");
        return false;
      }
      final unlocked = await _channel.invokeMethod<bool>("unlock") ?? false;
      if (!unlocked) {
        AppLogger.info("local_auth", "Local unlock prompt cancelled or failed.");
      }
      return unlocked;
    } catch (error, stack) {
      AppLogger.error("local_auth.unlock", error, stack);
      rethrow;
    }
  }
}
