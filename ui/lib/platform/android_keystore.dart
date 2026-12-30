import "dart:io";

import "package:flutter/foundation.dart";
import "package:flutter/services.dart";

/// Thin Android-only wrapper for `MainActivity.kt`'s `org.ofo.ofo_ozi/keystore` channel.
///
/// Provides general-purpose AES-256-GCM secret enveloping backed by `AndroidKeyStore`
/// (OTP secrets, future local tokens, keys). Returns `null` / `false` outside Android.
class AndroidKeystoreEnvelope {
  AndroidKeystoreEnvelope._();

  static const MethodChannel _channel = MethodChannel("org.ofo.ofo_ozi/keystore");

  static bool get isSupported => !kIsWeb && Platform.isAndroid;

  static Future<Uint8List?> wrap(Uint8List plaintext) async {
    if (!isSupported) return null;
    return _channel.invokeMethod<Uint8List>("wrap", <String, Object>{"plaintext": plaintext});
  }

  static Future<Uint8List?> unwrap(Uint8List envelope) async {
    if (!isSupported) return null;
    return _channel.invokeMethod<Uint8List>("unwrap", <String, Object>{"envelope": envelope});
  }

  static Future<bool> deleteKey() async {
    if (!isSupported) return false;
    return (await _channel.invokeMethod<bool>("deleteKey")) ?? false;
  }
}
