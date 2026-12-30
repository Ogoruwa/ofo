import "package:flutter/material.dart";
import "package:flutter_test/flutter_test.dart";

import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

void main() {
  testWidgets("dark theme exposes the Ofo tokens", (WidgetTester tester) async {
    ThemeData? captured;

    await tester.pumpWidget(
      MaterialApp(
        theme: AppTheme(lightScheme: appLightColorScheme, darkScheme: appDarkColorScheme).dark,
        home: Builder(
          builder: (context) {
            captured = Theme.of(context);
            return const SizedBox.shrink();
          },
        ),
      ),
    );

    final theme = captured!;
    expect(theme.useMaterial3, isTrue);
    expect(theme.scaffoldBackgroundColor, appDarkColorScheme.surfaceContainerLowest);
    expect(theme.colorScheme.surface, appDarkColorScheme.surface);
    expect(theme.cardTheme.color, appDarkColorScheme.surface);
    expect(theme.bottomSheetTheme.backgroundColor, appDarkColorScheme.surface);
    expect(theme.textTheme.headlineMedium?.fontFamily, appSansFontFamily);
    expect(theme.textTheme.bodyMedium?.fontFamily, appSansFontFamily);
    expect(theme.textTheme.labelLarge?.fontFamily, appSansFontFamily);
    expect(appMonoFontFamily, "IBM Plex Mono");
    expect(AppThemeTextStyles.mono().fontFamily, appMonoFontFamily);
    expect(AppThemeTextStyles.mono().fontFeatures, isNotEmpty);
  });

  testWidgets("monospace identifiers use IBM Plex Mono", (WidgetTester tester) async {
    await tester.pumpWidget(
      MaterialApp(
        theme: AppTheme(lightScheme: appLightColorScheme, darkScheme: appDarkColorScheme).dark,
        home: const Scaffold(body: AppMonoText("7C4E-91A2")),
      ),
    );

    final text = tester.widget<Text>(find.text("7C4E-91A2"));
    expect(text.style?.fontFamily, appMonoFontFamily);
    expect(text.style?.fontFeatures, isNotEmpty);
  });

  testWidgets("AppTheme carries custom schemes into ThemeData", (WidgetTester tester) async {
    final customScheme = appDarkColorScheme.copyWith(
      surfaceContainerLowest: const Color(0xFF123456),
      surface: const Color(0xFF223344),
      primary: const Color(0xFF44AA88),
      scrim: const Color(0xCC000000),
    );
    final appTheme = AppTheme(lightScheme: appLightColorScheme, darkScheme: customScheme);
    ThemeData? captured;

    await tester.pumpWidget(
      MaterialApp(
        theme: appTheme.dark,
        home: Builder(
          builder: (context) {
            captured = Theme.of(context);
            return const Scaffold(body: AppMonoText("ABC123"));
          },
        ),
      ),
    );

    final theme = captured!;
    expect(theme.scaffoldBackgroundColor, const Color(0xFF123456));
    expect(theme.colorScheme.surface, const Color(0xFF223344));
    expect(theme.colorScheme.primary, const Color(0xFF44AA88));
    expect(theme.textTheme.titleMedium?.fontFamily, appSansFontFamily);
    expect(tester.widget<Text>(find.text("ABC123")).style?.fontFamily, appMonoFontFamily);
  });

  testWidgets("Black & White theme uses explicit monochrome schemes", (WidgetTester tester) async {
    await tester.pumpWidget(
      MaterialApp(
        // Distinct keys mount a fresh MaterialApp so AnimatedTheme does not read the
        // previous dark theme at t=0 of its 200ms transition.
        key: const ValueKey("bw_dark"),
        theme: AppTheme(
          lightScheme: appBlackAndWhiteLightColorScheme,
          darkScheme: appBlackAndWhiteDarkColorScheme,
        ).dark,
        home: Builder(
          builder: (context) {
            final theme = Theme.of(context);
            expect(theme.scaffoldBackgroundColor, const Color(0xFF000000));
            expect(theme.colorScheme.primary, const Color(0xFFFFFFFF));
            return const SizedBox.shrink();
          },
        ),
      ),
    );

    await tester.pumpWidget(
      MaterialApp(
        key: const ValueKey("bw_light"),
        theme: AppTheme(
          lightScheme: appBlackAndWhiteLightColorScheme,
          darkScheme: appBlackAndWhiteDarkColorScheme,
        ).light,
        home: Builder(
          builder: (context) {
            final theme = Theme.of(context);
            expect(theme.scaffoldBackgroundColor, const Color(0xFFFFFFFF));
            expect(theme.colorScheme.primary, const Color(0xFF000000));
            return const SizedBox.shrink();
          },
        ),
      ),
    );
  });
}
