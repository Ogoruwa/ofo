import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/theme/colors.dart";

export "package:ofo_ozi/theme/colors.dart";

const String appSansFontFamily = "IBM Plex Sans";
const String appMonoFontFamily = "IBM Plex Mono";

class AppThemeTextStyles {
  static const List<FontFeature> tabular = [FontFeature.tabularFigures()];

  static TextStyle mono({
    Color? color,
    double? fontSize,
    FontWeight fontWeight = FontWeight.w400,
    double? letterSpacing,
    double? height,
    TextDecoration? decoration,
    bool useTabularFigures = true,
    String? fontFamily,
  }) {
    return TextStyle(
      fontFamily: fontFamily ?? appMonoFontFamily,
      color: color,
      fontSize: fontSize ?? 14,
      fontWeight: fontWeight,
      letterSpacing: letterSpacing ?? 0.2,
      height: height,
      decoration: decoration,
      fontFeatures: useTabularFigures ? tabular : null,
    );
  }

  static TextStyle tabularFigures(TextStyle? base) {
    return (base ?? const TextStyle()).copyWith(fontFeatures: const [FontFeature.tabularFigures()]);
  }
}

extension AppTextThemeExt on TextTheme {
  /// Smallest body text tier (`12`) below `bodySmall` (`13`).
  TextStyle? get verySmall => bodySmall?.copyWith(fontSize: 12, height: 1.35);
}

TextTheme buildAppTextTheme(ColorScheme scheme, {String fontFamily = appSansFontFamily}) {
  final primary = scheme.onSurface;
  final secondary = scheme.onSurfaceVariant;

  TextStyle style({
    required double size,
    required FontWeight weight,
    double? height,
    double? letterSpacing,
    Color? color,
  }) {
    return TextStyle(
      fontFamily: fontFamily,
      fontSize: size,
      fontWeight: weight,
      height: height ?? 1.35,
      letterSpacing: letterSpacing,
      color: color ?? primary,
    );
  }

  return TextTheme(
    displayLarge: style(size: 48, weight: FontWeight.w600, height: 1.08, letterSpacing: -0.5),
    displayMedium: style(size: 40, weight: FontWeight.w600, height: 1.1, letterSpacing: -0.4),
    displaySmall: style(size: 34, weight: FontWeight.w600, height: 1.12, letterSpacing: -0.3),
    headlineLarge: style(size: 30, weight: FontWeight.w600, height: 1.16, letterSpacing: -0.2),
    headlineMedium: style(size: 26, weight: FontWeight.w600, height: 1.18),
    headlineSmall: style(size: 22, weight: FontWeight.w600, height: 1.22),
    titleLarge: style(size: 20, weight: FontWeight.w600, height: 1.25),
    titleMedium: style(size: 16, weight: FontWeight.w600, height: 1.3),
    titleSmall: style(size: 14, weight: FontWeight.w600, height: 1.3, letterSpacing: 0.1),
    bodyLarge: style(size: 16, weight: FontWeight.w400, height: 1.5),
    bodyMedium: style(size: 14, weight: FontWeight.w400, height: 1.45, color: secondary),
    bodySmall: style(size: 13, weight: FontWeight.w400, height: 1.4, color: secondary),
    labelLarge: style(size: 14, weight: FontWeight.w500, height: 1.25, letterSpacing: 0.2),
    labelMedium: style(size: 12, weight: FontWeight.w500, height: 1.25, letterSpacing: 0.3),
    labelSmall: style(
      size: 12,
      weight: FontWeight.w500,
      height: 1.25,
      letterSpacing: 0.4,
      color: secondary,
    ),
  );
}

abstract final class AppThemeSpacing {
  static const double xxs = 4;
  static const double xs = 8;
  static const double sm = 12;
  static const double md = 16;
  static const double lg = 20;
  static const double xl = 24;
  static const double xxl = 32;
  static const double xxxl = 40;
}

class AppThemeMotion {
  static const Duration fast = Duration(milliseconds: 150);
  static const Duration standard = Duration(milliseconds: 200);
  static const Duration slow = Duration(milliseconds: 250);
  static const Curve curve = Curves.easeOutCubic;

  static Duration duration(BuildContext context, Duration base) {
    return MediaQuery.disableAnimationsOf(context) ? Duration.zero : base;
  }
}

enum AppThemeGroup {
  defaultGroup(label: "Default", darkScheme: appDarkColorScheme, lightScheme: appLightColorScheme),
  blackAndWhite(
    label: "Black & White",
    darkScheme: appBlackAndWhiteDarkColorScheme,
    lightScheme: appBlackAndWhiteLightColorScheme,
  );

  final String label;
  final ColorScheme darkScheme;
  final ColorScheme lightScheme;

  const AppThemeGroup({required this.label, required this.darkScheme, required this.lightScheme});
}

class AppTheme {
  final ColorScheme lightScheme;
  final ColorScheme darkScheme;

  const AppTheme({required this.lightScheme, required this.darkScheme});

  ThemeData get light => buildTheme(lightScheme);

  ThemeData get dark => buildTheme(darkScheme);

  AppTheme copyWith({ColorScheme? lightScheme, ColorScheme? darkScheme}) {
    return AppTheme(
      lightScheme: lightScheme ?? this.lightScheme,
      darkScheme: darkScheme ?? this.darkScheme,
    );
  }

  static ThemeData buildTheme(ColorScheme scheme) {
    final textTheme = buildAppTextTheme(scheme);
    final controlTextStyle = textTheme.labelLarge?.copyWith(fontWeight: FontWeight.w600);
    final metadata = scheme.onSurfaceVariant.withValues(alpha: 0.78);

    return ThemeData(
      useMaterial3: true,
      brightness: scheme.brightness,
      fontFamily: appSansFontFamily,
      visualDensity: VisualDensity.standard,
      colorScheme: scheme,
      scaffoldBackgroundColor: scheme.surfaceContainerLowest,
      canvasColor: scheme.surfaceContainerLowest,
      cardColor: scheme.surface,
      dividerColor: scheme.outlineVariant,
      shadowColor: scheme.shadow,
      splashFactory: InkRipple.splashFactory,
      splashColor: scheme.primary.withValues(alpha: 0.12),
      highlightColor: scheme.primary.withValues(alpha: 0.08),
      textTheme: textTheme,
      primaryTextTheme: textTheme,
      iconTheme: IconThemeData(color: scheme.onSurface, size: 22),
      appBarTheme: AppBarTheme(
        backgroundColor: scheme.surfaceContainerLowest,
        foregroundColor: scheme.onSurface,
        elevation: 0,
        scrolledUnderElevation: 0,
        surfaceTintColor: Colors.transparent,
        centerTitle: true,
        titleTextStyle: textTheme.titleLarge?.copyWith(
          fontSize: 18,
          fontWeight: FontWeight.w600,
          color: scheme.onSurface,
        ),
        iconTheme: IconThemeData(color: scheme.onSurface, size: 22),
        actionsIconTheme: IconThemeData(color: scheme.onSurface, size: 22),
      ),
      cardTheme: CardThemeData(
        color: scheme.surface,
        surfaceTintColor: Colors.transparent,
        shadowColor: Colors.transparent,
        elevation: 0,
        margin: EdgeInsets.zero,
        shape: RoundedRectangleBorder(
          borderRadius: const BorderRadius.all(Radius.circular(14)),
          side: BorderSide(color: scheme.outlineVariant),
        ),
      ),
      dividerTheme: DividerThemeData(color: scheme.outlineVariant, thickness: 1, space: 1),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: scheme.surfaceContainerLow,
        hintStyle: textTheme.bodyMedium?.copyWith(color: metadata),
        labelStyle: textTheme.labelMedium?.copyWith(color: scheme.onSurfaceVariant),
        floatingLabelStyle: textTheme.labelMedium?.copyWith(color: scheme.primary),
        contentPadding: const EdgeInsets.symmetric(horizontal: AppThemeSpacing.md, vertical: 14),
        border: OutlineInputBorder(
          borderRadius: const BorderRadius.all(Radius.circular(10)),
          borderSide: BorderSide(color: scheme.outlineVariant),
        ),
        enabledBorder: OutlineInputBorder(
          borderRadius: const BorderRadius.all(Radius.circular(10)),
          borderSide: BorderSide(color: scheme.outlineVariant),
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: const BorderRadius.all(Radius.circular(10)),
          borderSide: BorderSide(color: scheme.primary, width: 1.5),
        ),
        errorBorder: OutlineInputBorder(
          borderRadius: const BorderRadius.all(Radius.circular(10)),
          borderSide: BorderSide(color: scheme.error),
        ),
        focusedErrorBorder: OutlineInputBorder(
          borderRadius: const BorderRadius.all(Radius.circular(10)),
          borderSide: BorderSide(color: scheme.error, width: 1.5),
        ),
        errorStyle: textTheme.bodySmall?.copyWith(color: scheme.error),
      ),
      elevatedButtonTheme: ElevatedButtonThemeData(
        style: ElevatedButton.styleFrom(
          backgroundColor: scheme.primary,
          foregroundColor: scheme.onPrimary,
          disabledBackgroundColor: scheme.surfaceContainerLow,
          disabledForegroundColor: scheme.onSurfaceVariant,
          minimumSize: const Size(0, 48),
          padding: const EdgeInsets.symmetric(horizontal: AppThemeSpacing.lg),
          elevation: 0,
          shadowColor: Colors.transparent,
          textStyle: controlTextStyle,
          shape: const RoundedRectangleBorder(borderRadius: BorderRadius.all(Radius.circular(10))),
        ),
      ),
      outlinedButtonTheme: OutlinedButtonThemeData(
        style: OutlinedButton.styleFrom(
          foregroundColor: scheme.onSurface,
          disabledForegroundColor: scheme.onSurfaceVariant,
          minimumSize: const Size(0, 48),
          padding: const EdgeInsets.symmetric(horizontal: AppThemeSpacing.lg),
          side: BorderSide(color: scheme.outline),
          textStyle: controlTextStyle,
          shape: const RoundedRectangleBorder(borderRadius: BorderRadius.all(Radius.circular(10))),
        ),
      ),
      textButtonTheme: TextButtonThemeData(
        style: TextButton.styleFrom(
          foregroundColor: scheme.primary,
          disabledForegroundColor: scheme.onSurfaceVariant,
          minimumSize: const Size(0, 40),
          padding: const EdgeInsets.symmetric(horizontal: AppThemeSpacing.sm),
          textStyle: controlTextStyle,
          shape: const RoundedRectangleBorder(borderRadius: BorderRadius.all(Radius.circular(10))),
        ),
      ),
      floatingActionButtonTheme: FloatingActionButtonThemeData(
        backgroundColor: scheme.primary,
        foregroundColor: scheme.onPrimary,
        elevation: 0,
        focusElevation: 0,
        hoverElevation: 0,
        highlightElevation: 0,
        shape: const RoundedRectangleBorder(borderRadius: BorderRadius.all(Radius.circular(14))),
      ),
      bottomSheetTheme: BottomSheetThemeData(
        backgroundColor: scheme.surface,
        modalBackgroundColor: scheme.surface,
        surfaceTintColor: Colors.transparent,
        elevation: 0,
        modalElevation: 0,
        showDragHandle: true,
        dragHandleColor: metadata,
        modalBarrierColor: scheme.scrim,
        shape: const RoundedRectangleBorder(
          borderRadius: BorderRadius.vertical(top: Radius.circular(18)),
        ),
      ),
      dialogTheme: DialogThemeData(
        backgroundColor: scheme.surface,
        surfaceTintColor: Colors.transparent,
        elevation: 0,
        titleTextStyle: textTheme.titleMedium?.copyWith(color: scheme.onSurface),
        contentTextStyle: textTheme.bodyMedium?.copyWith(color: scheme.onSurfaceVariant),
        shape: RoundedRectangleBorder(
          borderRadius: const BorderRadius.all(Radius.circular(16)),
          side: BorderSide(color: scheme.outline),
        ),
      ),
      snackBarTheme: SnackBarThemeData(
        backgroundColor: scheme.surfaceContainerHigh,
        contentTextStyle: textTheme.bodyMedium?.copyWith(color: scheme.onSurface),
        actionTextColor: scheme.primary,
        behavior: SnackBarBehavior.floating,
        elevation: 0,
        shape: const RoundedRectangleBorder(borderRadius: BorderRadius.all(Radius.circular(10))),
      ),
      chipTheme: ChipThemeData(
        backgroundColor: scheme.surfaceContainerLow,
        selectedColor: scheme.primary.withValues(alpha: 0.18),
        disabledColor: scheme.surfaceContainerLow,
        labelStyle: textTheme.labelMedium?.copyWith(color: scheme.onSurface),
        secondaryLabelStyle: textTheme.labelMedium?.copyWith(color: scheme.onPrimary),
        side: BorderSide(color: scheme.outlineVariant),
        shape: const RoundedRectangleBorder(borderRadius: BorderRadius.all(Radius.circular(10))),
        padding: const EdgeInsets.symmetric(horizontal: AppThemeSpacing.xs, vertical: 4),
        showCheckmark: false,
      ),
      switchTheme: SwitchThemeData(
        thumbColor: WidgetStateProperty.resolveWith(
          (states) =>
              states.contains(WidgetState.selected) ? scheme.onPrimary : scheme.onSurfaceVariant,
        ),
        trackColor: WidgetStateProperty.resolveWith(
          (states) =>
              states.contains(WidgetState.selected) ? scheme.primary : scheme.surfaceContainerLow,
        ),
        trackOutlineColor: WidgetStateProperty.resolveWith(
          (states) => states.contains(WidgetState.selected) ? scheme.primary : scheme.outline,
        ),
      ),
      progressIndicatorTheme: ProgressIndicatorThemeData(
        color: scheme.primary,
        linearTrackColor: scheme.outlineVariant,
        circularTrackColor: scheme.outlineVariant,
      ),
      textSelectionTheme: TextSelectionThemeData(
        cursorColor: scheme.primary,
        selectionColor: scheme.primary.withValues(alpha: 0.28),
        selectionHandleColor: scheme.primary,
      ),
      tooltipTheme: TooltipThemeData(
        decoration: BoxDecoration(
          color: scheme.surfaceContainerHigh,
          borderRadius: const BorderRadius.all(Radius.circular(10)),
          border: Border.all(color: scheme.outlineVariant),
        ),
        textStyle: textTheme.labelMedium?.copyWith(color: scheme.onSurface),
      ),
      scrollbarTheme: ScrollbarThemeData(
        thickness: WidgetStateProperty.all(4),
        radius: const Radius.circular(4),
        thumbColor: WidgetStateProperty.all(scheme.outline),
      ),
    );
  }
}

final appThemeProvider = Provider.family<AppTheme, AppThemeGroup>((ref, group) {
  return AppTheme(lightScheme: group.lightScheme, darkScheme: group.darkScheme);
});

bool isDarkMode(BuildContext context) {
  return Theme.of(context).brightness == Brightness.dark;
}

Color getTextColor(BuildContext context) {
  return Theme.of(context).colorScheme.onSurface;
}

Color getHighlightColor(BuildContext context) {
  return Theme.of(context).colorScheme.primary;
}

Color getColorByTheme(BuildContext context, {Color? darkThemeColor, Color? lightThemeColor}) {
  final scheme = Theme.of(context).colorScheme;
  return isDarkMode(context)
      ? (darkThemeColor ?? scheme.onSurface)
      : (lightThemeColor ?? scheme.surface);
}
