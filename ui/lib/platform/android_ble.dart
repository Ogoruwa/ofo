import "dart:io";

import "package:flutter/foundation.dart";
import "package:flutter/services.dart";

import "package:ofo_ozi/bridge/ofo_bridge.dart";

/// Thin Android-only wrapper for `MainActivity.kt`'s `org.ofo.ofo_ozi/ble` channel.
///
/// Supports both Controller-side scanning (feeding hints into `WarmDiscoveryCache` via
/// `bridge.injectDiscoveredEndpoint(...)`) and Target-side BLE advertising using the pinned
/// service UUID `4ea31a4e-70b1-4371-8eb0-2b2e7de9d456` (see `docs/wire-protocol.md`).
/// Safe no-op outside Android.
class AndroidBleDiscovery {
  AndroidBleDiscovery._();

  static const MethodChannel _channel = MethodChannel("org.ofo.ofo_ozi/ble");

  static bool get isSupportedPlatform => !kIsWeb && (Platform.isAndroid || Platform.isIOS);

  static Future<bool> isSupported() async {
    if (!isSupportedPlatform) return false;
    return (await _channel.invokeMethod<bool>("isSupported")) ?? false;
  }

  static Future<bool> hasScanPermission() async {
    if (!isSupportedPlatform) return false;
    return (await _channel.invokeMethod<bool>("hasScanPermission")) ?? false;
  }

  static Future<bool> hasAdvertisePermission() async {
    if (!isSupportedPlatform) return false;
    return (await _channel.invokeMethod<bool>("hasAdvertisePermission")) ?? false;
  }

  static Future<bool> requiresLocationForScan() async {
    if (!isSupportedPlatform) return false;
    return (await _channel.invokeMethod<bool>("requiresLocationForScan")) ?? false;
  }

  static Future<bool> requestPermissions() async {
    if (!isSupportedPlatform) return false;
    return (await _channel.invokeMethod<bool>("requestPermissions")) ?? false;
  }

  static Future<bool> startScan(OfoBridge bridge) async {
    if (!isSupportedPlatform) return false;
    _channel.setMethodCallHandler((call) async {
      if (call.method == "onEndpointDiscovered") {
        final args = call.arguments as Map<Object?, Object?>?;
        final addr = args?["addr"] as String?;
        final label = (args?["label"] as String?) ?? "";
        final pairingOpen = (args?["pairingOpen"] as bool?) ?? false;
        if (addr != null && addr.isNotEmpty) {
          await bridge.injectDiscoveredEndpoint(
            addr: addr,
            ephemeralLabel: label,
            pairingOpen: pairingOpen,
          );
        }
      }
    });
    return (await _channel.invokeMethod<bool>("startScan")) ?? false;
  }

  static Future<void> stopScan() async {
    if (!isSupportedPlatform) return;
    _channel.setMethodCallHandler(null);
    await _channel.invokeMethod<bool>("stopScan");
  }

  static Future<bool> startAdvertising({
    required String addr,
    required String label,
    required bool pairingOpen,
  }) async {
    if (!isSupportedPlatform) return false;
    return (await _channel.invokeMethod<bool>("startAdvertising", <String, Object>{
          "addr": addr,
          "label": label,
          "pairingOpen": pairingOpen,
        })) ??
        false;
  }

  static Future<void> stopAdvertising() async {
    if (!isSupportedPlatform) return;
    await _channel.invokeMethod<bool>("stopAdvertising");
  }
}
