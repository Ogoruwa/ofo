import "package:flutter/foundation.dart";

/// Lightweight diagnostic logger for Ọfọ Ozi.
///
/// Hard invariant: NEVER pass raw audio, transcripts, OTP codes, passwords, or
/// private key material to this logger.
class AppLogger {
  AppLogger._();

  static void info(String scope, String message) {
    debugPrint("[ofo_ozi:$scope] $message");
  }

  static void error(String scope, Object error, [StackTrace? stackTrace]) {
    debugPrint("[ofo_ozi:$scope] ERROR (${error.runtimeType}): $error");
    if (kDebugMode && stackTrace != null) {
      debugPrintStack(stackTrace: stackTrace, label: "[ofo_ozi:$scope]");
    }
  }
}
