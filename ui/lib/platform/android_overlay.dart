import "dart:io";

import "package:flutter/foundation.dart";
import "package:flutter/services.dart";

/// Thin Android-only wrapper for `OfoOziLiveOverlayService` (`org.ofo.ofo_ozi/overlay`),
/// displaying a draggable floating pill over other windows while opt-in KWS is enabled.
///
/// Desktop uses `DesktopMiniHudController`. iOS does not permit third-party system overlays.
class AndroidOverlay {
  AndroidOverlay._();

  static const MethodChannel _channel = MethodChannel("org.ofo.ofo_ozi/overlay");
  static const MethodChannel _systemChannel = MethodChannel("org.ofo.ofo_ozi/system");

  static bool get isSupported => !kIsWeb && Platform.isAndroid;

  static void setActionHandler(void Function(String action)? handler) {
    if (!isSupported) return;
    if (handler == null) {
      _channel.setMethodCallHandler(null);
      return;
    }
    _channel.setMethodCallHandler((call) async {
      if (call.method == "onVoiceAction" && call.arguments is String) {
        handler(call.arguments as String);
      }
    });
  }

  static Future<String?> consumePendingVoiceAction() async {
    if (!isSupported) return null;
    return _channel.invokeMethod<String>("consumePendingVoiceAction");
  }

  static Future<bool> hasMicPermission() async {
    if (!isSupported) return true;
    return (await _systemChannel.invokeMethod<bool>("hasMicPermission")) ?? false;
  }

  static Future<bool> ensureMicPermission() async {
    if (!isSupported) return true;
    final granted = await hasMicPermission();
    if (granted) return true;
    return (await _systemChannel.invokeMethod<bool>("requestMicPermission")) ?? false;
  }

  static Future<bool> canDrawOverlays() async {
    if (!isSupported) return false;
    return (await _channel.invokeMethod<bool>("canDrawOverlays")) ?? false;
  }

  static Future<bool> requestPermission() async {
    if (!isSupported) return false;
    return (await _channel.invokeMethod<bool>("requestPermission")) ?? false;
  }

  static Future<void> show({
    String label = "Ọfọ ready",
    bool listening = false,
    bool paused = false,
    bool pauseAvailable = false,
  }) async {
    if (!isSupported) return;
    await _channel.invokeMethod<bool>("show", <String, Object>{
      "label": label,
      "listening": listening,
      "paused": paused,
      "pauseAvailable": pauseAvailable,
    });
  }

  static Future<void> update({
    required String label,
    required bool listening,
    bool paused = false,
    bool pauseAvailable = false,
  }) async {
    if (!isSupported) return;
    await _channel.invokeMethod<bool>("update", <String, Object>{
      "label": label,
      "listening": listening,
      "paused": paused,
      "pauseAvailable": pauseAvailable,
    });
  }

  static Future<void> hide() async {
    if (!isSupported) return;
    await _channel.invokeMethod<bool>("hide");
  }

  /// Opens Android's battery optimization settings (falls back to App Info).
  static Future<bool> openBatteryOptimizationSettings() async {
    if (!isSupported) return false;
    final opened = await _systemChannel.invokeMethod<bool>("openBatteryOptimizationSettings");
    return opened ?? false;
  }

  /// Opens Android's security / screen-lock settings (falls back to App Info).
  static Future<bool> openSecuritySettings() async {
    if (!isSupported) return false;
    final opened = await _systemChannel.invokeMethod<bool>("openSecuritySettings");
    return opened ?? false;
  }

  static Future<void> updateWidget({
    required String nodeName,
    String? targetName,
    bool? kwsEnabled,
    bool? listening,
    bool? paused,
    bool? pauseAvailable,
  }) async {
    if (!isSupported) return;
    await _systemChannel.invokeMethod<bool>("updateWidget", <String, Object?>{
      "nodeName": nodeName,
      "targetName": targetName,
      "kwsEnabled": kwsEnabled,
      "listening": listening,
      "paused": paused,
      "pauseAvailable": pauseAvailable,
    });
  }
}
