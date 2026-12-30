import "package:flutter/material.dart";
import "package:freezed_annotation/freezed_annotation.dart";

import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/utilities/theme.dart";

part "userconfig.model.freezed.dart";

enum PreferenceKeys {
  themeMode,
  themeGroup,
  isOnboarded,
  hasSeenPairingNotice,
  crashLogsCollection,
  fontSize,
  reduceMotion,
  removeSubtitles,
  nodeMode,
  voiceModelsDirectory,
  wakeWordEnabled,
  wakePhrase,
  liveOverlayEnabled;

  String key(String scope) => "$scope:$name";
}

enum AppFontScale {
  small(0.85, "Small"),
  medium(1.0, "Medium (Default)"),
  large(1.15, "Large");

  final double scale;
  final String label;

  const AppFontScale(this.scale, this.label);
}

@freezed
abstract class UserNodeSettings with _$UserNodeSettings {
  const factory UserNodeSettings({
    required NodeMode nodeMode,
    required String voiceModelsDirectory,
    @Default(false) bool wakeWordEnabled,
    @Default("Ofo, listen") String wakePhrase,
    @Default(false) bool liveOverlayEnabled,
  }) = _UserNodeSettings;
}

@freezed
abstract class UserMetricsData with _$UserMetricsData {
  const factory UserMetricsData({
    required bool isOnboarded,
    @Default(false) bool hasSeenPairingNotice,
    @Default(true) bool crashLogsCollection,
    @Default(false) bool waitingForEmailVerification,
  }) = _UserMetricsData;
}

@freezed
abstract class UserNotificationPreferences with _$UserNotificationPreferences {
  const factory UserNotificationPreferences({required bool isPushEnabled}) =
      _UserNotificationPreferences;
}

@freezed
abstract class UserAppearancePreferences with _$UserAppearancePreferences {
  const factory UserAppearancePreferences({
    required ThemeMode themeMode,
    @Default(AppThemeGroup.defaultGroup) AppThemeGroup themeGroup,
    @Default(AppFontScale.medium) AppFontScale fontScale,
    @Default(false) bool reduceMotion,
    @Default(false) bool removeSubtitles,
  }) = _UserAppearancePreferences;
}
