import "dart:io";

import "package:flutter/foundation.dart";
import "package:flutter_local_notifications/flutter_local_notifications.dart";

import "package:ofo_ozi/utilities/app_logger.dart";

/// Strictly local-only OS pop-up notifications powered by `flutter_local_notifications`.
///
/// Zero cloud relays or push tokens. Never pass audio, transcripts, OTP codes, or passwords
/// into notification titles or bodies.
class LocalNotificationsService {
  LocalNotificationsService._();

  static const String _securityChannelId = "ofo_ozi_security";
  static const String _securityChannelName = "Security alerts";
  static const String _securityChannelDesc = "Kill switch and remote control halt alerts.";

  static const String _peersChannelId = "ofo_ozi_peers";
  static const String _peersChannelName = "Peer activity";
  static const String _peersChannelDesc = "New peer pairing notifications.";

  static const int _killSwitchId = 9001;
  static const int _newPeerId = 9002;
  static const int _auditAlertId = 9003;

  /// Optional test override; when `true`, no platform notification calls are made.
  @visibleForTesting
  static bool disabled = false;

  static final FlutterLocalNotificationsPlugin _plugin = FlutterLocalNotificationsPlugin();
  static bool _initialized = false;

  /// Optional tap handler invoked when a user taps a local notification with a payload.
  static void Function(String payload)? onTap;

  static bool get isSupported =>
      !kIsWeb && (Platform.isAndroid || Platform.isIOS || Platform.isMacOS || Platform.isLinux);

  static Future<bool> initialize() async {
    if (disabled || !isSupported) return false;
    if (_initialized) return true;

    try {
      const android = AndroidInitializationSettings("@drawable/ic_stat_ofo");
      const darwin = DarwinInitializationSettings(
        requestAlertPermission: false,
        requestBadgePermission: false,
        requestSoundPermission: false,
      );
      const linux = LinuxInitializationSettings(defaultActionName: "Open Ọfọ Ozi");
      const settings = InitializationSettings(
        android: android,
        iOS: darwin,
        macOS: darwin,
        linux: linux,
      );

      final ok =
          await _plugin.initialize(
            settings: settings,
            onDidReceiveNotificationResponse: (response) {
              final payload = response.payload;
              if (payload != null && payload.isNotEmpty) {
                onTap?.call(payload);
              }
            },
          ) ??
          false;
      _initialized = ok;
      return ok;
    } catch (error, stack) {
      AppLogger.error("local_notifications.init", error, stack);
      return false;
    }
  }

  static Future<bool> requestPermission() async {
    if (disabled || !isSupported) return false;
    try {
      final initialized = await initialize();
      if (!initialized) return false;

      if (Platform.isAndroid) {
        final android = _plugin
            .resolvePlatformSpecificImplementation<AndroidFlutterLocalNotificationsPlugin>();
        return await android?.requestNotificationsPermission() ?? false;
      }
      if (Platform.isIOS) {
        final ios = _plugin
            .resolvePlatformSpecificImplementation<IOSFlutterLocalNotificationsPlugin>();
        return await ios?.requestPermissions(alert: true, badge: false, sound: true) ?? false;
      }
      if (Platform.isMacOS) {
        final macos = _plugin
            .resolvePlatformSpecificImplementation<MacOSFlutterLocalNotificationsPlugin>();
        return await macos?.requestPermissions(alert: true, badge: false, sound: true) ?? false;
      }
      return true;
    } catch (error, stack) {
      AppLogger.error("local_notifications.permission", error, stack);
      return false;
    }
  }

  static Future<void> showNewPeer({required String peerLabel, String? peerNodeId}) async {
    if (disabled || !isSupported) return;
    try {
      if (!await initialize()) return;
      const details = NotificationDetails(
        android: AndroidNotificationDetails(
          _peersChannelId,
          _peersChannelName,
          channelDescription: _peersChannelDesc,
          importance: Importance.defaultImportance,
          priority: Priority.defaultPriority,
        ),
        iOS: DarwinNotificationDetails(),
        macOS: DarwinNotificationDetails(),
        linux: LinuxNotificationDetails(),
      );
      final payload = (peerNodeId != null && peerNodeId.isNotEmpty) ? "peer:$peerNodeId" : "peers";
      await _plugin.show(
        id: _newPeerId,
        title: "Peer paired",
        body: "$peerLabel paired with zero permissions.",
        notificationDetails: details,
        payload: payload,
      );
    } catch (error, stack) {
      AppLogger.error("local_notifications.new_peer", error, stack);
    }
  }

  static Future<void> showKillSwitch({required String targetLabel, required bool cleared}) async {
    if (disabled || !isSupported) return;
    try {
      if (!await initialize()) return;
      const details = NotificationDetails(
        android: AndroidNotificationDetails(
          _securityChannelId,
          _securityChannelName,
          channelDescription: _securityChannelDesc,
          importance: Importance.high,
          priority: Priority.high,
        ),
        iOS: DarwinNotificationDetails(interruptionLevel: InterruptionLevel.timeSensitive),
        macOS: DarwinNotificationDetails(interruptionLevel: InterruptionLevel.timeSensitive),
        linux: LinuxNotificationDetails(urgency: LinuxNotificationUrgency.critical),
      );
      await _plugin.show(
        id: _killSwitchId,
        title: cleared ? "Kill state cleared" : "Remote control halted",
        body: cleared
            ? "Kill state cleared on $targetLabel."
            : "Remote control stopped on $targetLabel.",
        notificationDetails: details,
      );
    } catch (error, stack) {
      AppLogger.error("local_notifications.kill", error, stack);
    }
  }

  static Future<void> showAuditAlert({required bool unavailable}) async {
    if (disabled || !isSupported) return;
    try {
      if (!await initialize()) return;
      final details = NotificationDetails(
        android: AndroidNotificationDetails(
          _securityChannelId,
          _securityChannelName,
          channelDescription: _securityChannelDesc,
          importance: unavailable ? Importance.defaultImportance : Importance.high,
          priority: unavailable ? Priority.defaultPriority : Priority.high,
          ongoing: true,
        ),
        iOS: const DarwinNotificationDetails(interruptionLevel: InterruptionLevel.timeSensitive),
        macOS: const DarwinNotificationDetails(interruptionLevel: InterruptionLevel.timeSensitive),
        linux: LinuxNotificationDetails(
          urgency: unavailable
              ? LinuxNotificationUrgency.normal
              : LinuxNotificationUrgency.critical,
        ),
      );
      await _plugin.show(
        id: _auditAlertId,
        title: unavailable ? "Audit log unavailable" : "Audit log failed its integrity check",
        body: unavailable
            ? "This device isn't accepting commands. Unlock your keyring or check storage access."
            : "This device isn't accepting commands. Review it before resuming.",
        notificationDetails: details,
      );
    } catch (error, stack) {
      AppLogger.error("local_notifications.audit_alert", error, stack);
    }
  }

  static Future<void> clearAuditAlert() async {
    if (disabled || !isSupported) return;
    try {
      if (!_initialized) return;
      await _plugin.cancel(id: _auditAlertId);
    } catch (error, stack) {
      AppLogger.error("local_notifications.audit_clear", error, stack);
    }
  }

  static Future<void> cancelAll() async {
    if (disabled || !isSupported) return;
    try {
      if (!_initialized) return;
      await _plugin.cancelAll();
    } catch (error, stack) {
      AppLogger.error("local_notifications.cancel_all", error, stack);
    }
  }
}
