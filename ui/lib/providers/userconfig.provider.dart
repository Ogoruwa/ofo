import "dart:io";

import "package:flutter/material.dart";
import "package:path_provider/path_provider.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:shared_preferences/shared_preferences.dart";

import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/models/notification_settings.model.dart";
import "package:ofo_ozi/models/userconfig.model.dart";
import "package:ofo_ozi/platform/local_notifications.dart";
import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/utilities/theme.dart";

final sharedPreferencesProvider = Provider<SharedPreferencesAsync>((ref) {
  return SharedPreferencesAsync();
});

class UserNodeSettingsNotifier extends AsyncNotifier<UserNodeSettings> {
  static const String _scope = "node";

  @override
  Future<UserNodeSettings> build() async {
    final prefs = ref.read(sharedPreferencesProvider);

    final (
      dataDir,
      voiceModelsDirectory,
      nodeModeString,
      wakeWordEnabled,
      wakePhrase,
      liveOverlayEnabled,
    ) = await (
      getApplicationSupportDirectory(),
      prefs.getString(PreferenceKeys.voiceModelsDirectory.key(_scope)),
      prefs.getString(PreferenceKeys.nodeMode.key(_scope)),
      prefs.getBool(PreferenceKeys.wakeWordEnabled.key(_scope)),
      prefs.getString(PreferenceKeys.wakePhrase.key(_scope)),
      prefs.getBool(PreferenceKeys.liveOverlayEnabled.key(_scope)),
    ).wait;

    return UserNodeSettings(
      nodeMode: nodeModeString != null
          ? NodeMode.values.firstWhere(
              (element) => nodeModeString == element.name,
              orElse: () => NodeMode.controller,
            )
          : NodeMode.controller,
      wakeWordEnabled: wakeWordEnabled ?? false,
      wakePhrase: (wakePhrase != null && wakePhrase.trim().isNotEmpty)
          ? wakePhrase.trim()
          : "Ofo, listen",
      liveOverlayEnabled: liveOverlayEnabled ?? false,
      voiceModelsDirectory:
          voiceModelsDirectory ?? "${dataDir.path}${Platform.pathSeparator}voice-models",
    );
  }

  Future<void> setVoiceModelsDirectory(String value) async {
    final prefs = ref.read(sharedPreferencesProvider);
    await prefs.setString(PreferenceKeys.voiceModelsDirectory.key(_scope), value);
    await update((current) => current.copyWith(voiceModelsDirectory: value));
  }

  Future<void> setNodeMode(NodeMode value) async {
    final prefs = ref.read(sharedPreferencesProvider);
    await prefs.setString(PreferenceKeys.nodeMode.key(_scope), value.name);
    await update((current) => current.copyWith(nodeMode: value));
  }

  Future<void> setWakeWordEnabled(bool value) async {
    final prefs = ref.read(sharedPreferencesProvider);
    await prefs.setBool(PreferenceKeys.wakeWordEnabled.key(_scope), value);
    await update((current) => current.copyWith(wakeWordEnabled: value));
  }

  Future<void> setWakePhrase(String value) async {
    final normalized = value.trim().isEmpty ? "Ofo, listen" : value.trim();
    final prefs = ref.read(sharedPreferencesProvider);
    await prefs.setString(PreferenceKeys.wakePhrase.key(_scope), normalized);
    await update((current) => current.copyWith(wakePhrase: normalized));
  }

  Future<void> setLiveOverlayEnabled(bool value) async {
    final prefs = ref.read(sharedPreferencesProvider);
    await prefs.setBool(PreferenceKeys.liveOverlayEnabled.key(_scope), value);
    await update((current) => current.copyWith(liveOverlayEnabled: value));
  }
}

class UserMetricsNotifier extends AsyncNotifier<UserMetricsData> {
  static const String _scope = "metrics";

  @override
  Future<UserMetricsData> build() async {
    final prefs = ref.read(sharedPreferencesProvider);

    return UserMetricsData(
      isOnboarded: (await prefs.getBool(PreferenceKeys.isOnboarded.key(_scope))) ?? false,
      hasSeenPairingNotice:
          (await prefs.getBool(PreferenceKeys.hasSeenPairingNotice.key(_scope))) ?? false,
      crashLogsCollection:
          (await prefs.getBool(PreferenceKeys.crashLogsCollection.key(_scope))) ?? true,
    );
  }

  Future<void> completeOnboarding() async {
    final prefs = ref.read(sharedPreferencesProvider);
    await prefs.setBool(PreferenceKeys.isOnboarded.key(_scope), true);
    await update((current) => current.copyWith(isOnboarded: true));
  }

  Future<void> markPairingNoticeSeen() async {
    final prefs = ref.read(sharedPreferencesProvider);
    await prefs.setBool(PreferenceKeys.hasSeenPairingNotice.key(_scope), true);
    await update((current) => current.copyWith(hasSeenPairingNotice: true));
  }

  Future<void> collectCrashLogs(bool value) async {
    final prefs = ref.read(sharedPreferencesProvider);
    await prefs.setBool(PreferenceKeys.crashLogsCollection.key(_scope), value);
    await update((current) => current.copyWith(crashLogsCollection: value));
  }
}

class UserNotificationNotifier extends AsyncNotifier<UserNotificationPreferences> {
  static const String _prefKey = "notifications.enabled";
  static const String _eventPrefix = "notifications.push.";

  final Map<NotificationEventType, bool> _eventPushEnabled = {};

  @override
  Future<UserNotificationPreferences> build() async {
    final prefs = ref.read(sharedPreferencesProvider);
    final enabled = await prefs.getBool(_prefKey) ?? false;
    for (final type in NotificationEventType.values) {
      final entry = notificationRegistry[type]!;
      final saved = await prefs.getBool("$_eventPrefix${type.name}");
      _eventPushEnabled[type] = entry.mandatory
          ? entry.pushAvailable
          : (saved ?? entry.pushAvailable);
    }
    return UserNotificationPreferences(isPushEnabled: enabled);
  }

  bool isEnabled(NotificationEventType type) {
    final entry = notificationRegistry[type]!;
    if (entry.mandatory) return true;
    return _eventPushEnabled[type] ?? entry.pushAvailable;
  }

  bool canToggleOff(NotificationEventType type, {required bool isPush}) {
    final entry = notificationRegistry[type]!;
    if (!entry.mandatory) return true;
    if (isPush) return false;
    return isEnabled(type);
  }

  Future<void> updatePreference(
    NotificationEventType type,
    bool value, {
    required bool isPush,
  }) async {
    if (!isPush) return;
    if (value) {
      await LocalNotificationsService.requestPermission();
    }
    if (!ref.mounted) return;
    _eventPushEnabled[type] = value;
    try {
      await ref.read(sharedPreferencesProvider).setBool("$_eventPrefix${type.name}", value);
    } catch (error, stack) {
      AppLogger.error("notifications.save", error, stack);
    }
    ref.invalidateSelf();
  }

  Future<void> setIsPushEnabled(bool isPushEnabled) async {
    var effective = isPushEnabled;
    if (isPushEnabled) {
      effective = await LocalNotificationsService.requestPermission();
    } else {
      await LocalNotificationsService.cancelAll();
    }
    await ref.read(sharedPreferencesProvider).setBool(_prefKey, effective);
    await update((current) => current.copyWith(isPushEnabled: effective));
  }
}

class UserAppearanceNotifier extends AsyncNotifier<UserAppearancePreferences> {
  static const String _scope = "appearance";

  @override
  Future<UserAppearancePreferences> build() async {
    final prefs = ref.read(sharedPreferencesProvider);
    final themeMode = await prefs.getString(PreferenceKeys.themeMode.key(_scope));
    final themeGroup = await prefs.getString(PreferenceKeys.themeGroup.key(_scope));
    final fontSizeStr = await prefs.getString(PreferenceKeys.fontSize.key(_scope));
    final reduceMotion = await prefs.getBool(PreferenceKeys.reduceMotion.key(_scope)) ?? false;
    final removeSubtitles =
        await prefs.getBool(PreferenceKeys.removeSubtitles.key(_scope)) ?? false;

    final fontScale = AppFontScale.values.firstWhere(
      (element) => element.name == fontSizeStr,
      orElse: () => AppFontScale.medium,
    );

    return UserAppearancePreferences(
      themeMode: ThemeMode.values.firstWhere(
        (element) => element.name == themeMode,
        orElse: () => ThemeMode.dark,
      ),
      themeGroup: AppThemeGroup.values.firstWhere(
        (element) => element.name == themeGroup,
        orElse: () => AppThemeGroup.defaultGroup,
      ),
      fontScale: fontScale,
      reduceMotion: reduceMotion,
      removeSubtitles: removeSubtitles,
    );
  }

  Future<void> setThemeMode(ThemeMode themeMode) async {
    final prefs = ref.read(sharedPreferencesProvider);
    await prefs.setString(PreferenceKeys.themeMode.key(_scope), themeMode.name);
    await update((current) => current.copyWith(themeMode: themeMode));
  }

  Future<void> setThemeGroup(AppThemeGroup themeGroup) async {
    final prefs = ref.read(sharedPreferencesProvider);
    await prefs.setString(PreferenceKeys.themeGroup.key(_scope), themeGroup.name);
    await update((current) => current.copyWith(themeGroup: themeGroup));
  }

  Future<void> setFontScale(AppFontScale fontScale) async {
    final prefs = ref.read(sharedPreferencesProvider);
    await prefs.setString(PreferenceKeys.fontSize.key(_scope), fontScale.name);
    await update((current) => current.copyWith(fontScale: fontScale));
  }

  Future<void> setReduceMotion(bool reduceMotion) async {
    final prefs = ref.read(sharedPreferencesProvider);
    await prefs.setBool(PreferenceKeys.reduceMotion.key(_scope), reduceMotion);
    await update((current) => current.copyWith(reduceMotion: reduceMotion));
  }

  Future<void> setRemoveSubtitles(bool removeSubtitles) async {
    final prefs = ref.read(sharedPreferencesProvider);
    await prefs.setBool(PreferenceKeys.removeSubtitles.key(_scope), removeSubtitles);
    await update((current) => current.copyWith(removeSubtitles: removeSubtitles));
  }
}

final _userNodeSettingsProvider = AsyncNotifierProvider<UserNodeSettingsNotifier, UserNodeSettings>(
  UserNodeSettingsNotifier.new,
);

final _userMetricsProvider = AsyncNotifierProvider<UserMetricsNotifier, UserMetricsData>(
  UserMetricsNotifier.new,
);

final _userNotificationProvider =
    AsyncNotifierProvider<UserNotificationNotifier, UserNotificationPreferences>(
      UserNotificationNotifier.new,
    );

final _userAppearanceProvider =
    AsyncNotifierProvider<UserAppearanceNotifier, UserAppearancePreferences>(
      UserAppearanceNotifier.new,
    );

class UserConfigProviders {
  static final node = _userNodeSettingsProvider;
  static final metrics = _userMetricsProvider;
  static final appearance = _userAppearanceProvider;
  static final notifications = _userNotificationProvider;
}
