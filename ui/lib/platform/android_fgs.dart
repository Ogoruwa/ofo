import "dart:io";

import "package:flutter/foundation.dart";
import "package:flutter/services.dart";

/// Thin Android-only wrapper for `MainActivity.kt`'s `org.ofo.ofo_ozi/fgs` channel.
///
/// Keeps `OfoNodeForegroundService` completely out of `OfoBridge` so the bridge stays
/// transport-agnostic. All methods are safe no-ops on non-Android platforms.
class AndroidFgs {
  AndroidFgs._();

  static const MethodChannel _channel = MethodChannel("org.ofo.ofo_ozi/fgs");

  static bool get isSupported => !kIsWeb && Platform.isAndroid;

  static Future<bool> isRunning() async {
    if (!isSupported) return false;
    return (await _channel.invokeMethod<bool>("isRunning")) ?? false;
  }

  static Future<bool> isDiscoverable() async {
    if (!isSupported) return false;
    return (await _channel.invokeMethod<bool>("isDiscoverable")) ?? false;
  }

  static Future<bool> start({required bool discoverable}) async {
    if (!isSupported) return false;
    return (await _channel.invokeMethod<bool>("start", <String, Object>{
          "discoverable": discoverable,
        })) ??
        false;
  }

  static Future<bool> stop() async {
    if (!isSupported) return false;
    return (await _channel.invokeMethod<bool>("stop")) ?? false;
  }

  /// Mirrors the discoverability flag to `OfoNodeForegroundService` (`WifiManager.MulticastLock`
  /// and notification text). Callers should check [isRunning] first because `MainActivity.kt`
  /// auto-starts the foreground service when `setDiscoverable` is invoked while stopped.
  static Future<bool> setDiscoverable(bool discoverable) async {
    if (!isSupported) return false;
    return (await _channel.invokeMethod<bool>("setDiscoverable", <String, Object>{
          "discoverable": discoverable,
        })) ??
        false;
  }

  /// Registers a callback invoked when the user taps Tier 9 Halt in the Android notification
  /// shade while the Flutter engine is alive.
  static void setTier9HaltHandler(VoidCallback? onHalt) {
    if (!isSupported) return;
    if (onHalt == null) {
      _channel.setMethodCallHandler(null);
      return;
    }
    _channel.setMethodCallHandler((call) async {
      if (call.method == "onTier9Halt") {
        onHalt();
      }
    });
  }
}
