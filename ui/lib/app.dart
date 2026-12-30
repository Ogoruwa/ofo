import "package:flutter/cupertino.dart";
import "package:flutter/material.dart";
import "package:flutter/foundation.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:pub_semver/pub_semver.dart" show Version;
import "package:flutter_native_splash/flutter_native_splash.dart" show FlutterNativeSplash;

import "package:ofo_ozi/utilities/theme.dart";
import "package:ofo_ozi/utilities/constants.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";
import "package:ofo_ozi/routes.dart" show appRouterProvider;
import "package:ofo_ozi/providers/node.provider.dart" show nodeStartupProvider;
import "package:ofo_ozi/providers/package_info.provider.dart" show packageInfoProvider;

final appConfigProvider = FutureProvider((ref) async {
  final (router, appearance, packageInfo) = await (
    ref.watch(appRouterProvider.future),
    ref.watch(UserConfigProviders.appearance.future),
    ref.watch(packageInfoProvider.future),
  ).wait;

  final appTheme = ref.watch(appThemeProvider(appearance.themeGroup));

  return (
    router: router,
    appTheme: appTheme,
    themeMode: appearance.themeMode,
    fontScale: appearance.fontScale,
    reduceMotion: appearance.reduceMotion,
    packageInfo: packageInfo,
  );
});

class NoAnimationPageTransitionsBuilder extends PageTransitionsBuilder {
  const NoAnimationPageTransitionsBuilder();

  @override
  Widget buildTransitions<T>(
    PageRoute<T> route,
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
    Widget child,
  ) {
    return child;
  }
}

class OfoOziApp extends ConsumerWidget {
  const OfoOziApp({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    ref.listen(nodeStartupProvider, (previous, next) {
      if (next.hasError && !next.isLoading) {
        debugPrint("Node start failed: ${next.error}");
      }
    });

    final appConfig = ref.watch(appConfigProvider);

    return appConfig.when(
      data: (appConfig) {
        FlutterNativeSplash.remove();

        final builders = appConfig.reduceMotion
            ? const {
                TargetPlatform.android: NoAnimationPageTransitionsBuilder(),
                TargetPlatform.iOS: NoAnimationPageTransitionsBuilder(),
                TargetPlatform.linux: NoAnimationPageTransitionsBuilder(),
                TargetPlatform.macOS: NoAnimationPageTransitionsBuilder(),
                TargetPlatform.windows: NoAnimationPageTransitionsBuilder(),
              }
            : const {
                TargetPlatform.android: CupertinoPageTransitionsBuilder(),
                TargetPlatform.iOS: CupertinoPageTransitionsBuilder(),
                TargetPlatform.linux: CupertinoPageTransitionsBuilder(),
                TargetPlatform.macOS: CupertinoPageTransitionsBuilder(),
                TargetPlatform.windows: CupertinoPageTransitionsBuilder(),
              };

        final lightTheme = appConfig.appTheme.light.copyWith(
          pageTransitionsTheme: PageTransitionsTheme(builders: builders),
        );
        final darkTheme = appConfig.appTheme.dark.copyWith(
          pageTransitionsTheme: PageTransitionsTheme(builders: builders),
        );

        return MaterialApp.router(
          title: appTitle,
          restorationScopeId: "app",
          routerConfig: appConfig.router,
          themeMode: appConfig.themeMode,
          theme: lightTheme,
          darkTheme: darkTheme,
          locale: const Locale(defaultLocaleLanguage, defaultLocaleCountry),
          supportedLocales: [const Locale(defaultLocaleLanguage, defaultLocaleCountry)],
          builder: (context, child) {
            // Initialize global handlers after the first frame
            //WidgetsBinding.instance.addPostFrameCallback((_) {
            //});

            bool updateRequired = false;
            try {
              final currentVersion = Version.parse(appConfig.packageInfo.version);
              final requiredVersion = Version.parse(appConfig.packageInfo.version);
              updateRequired = currentVersion < requiredVersion;
            } catch (e) {
              updateRequired = false;
            }

            if (updateRequired) {
              return _ForceUpdateScreen(appBaseUrl: appBaseUrl);
            }

            final mainContent = Stack(
              children: [
                Positioned.fill(
                  child: Container(color: Theme.of(context).scaffoldBackgroundColor, child: child),
                ),
                // Positioned(
                //   top: 0,
                //   left: 0,
                //   right: 0,
                //   child: SafeArea(
                //     bottom: false,
                //     child: Material(
                //       elevation: 8,
                //       color: Colors.transparent,
                //       child: RemoteConfigBanners(),
                //     ),
                //   ),
                // ),
              ],
            );

            // The builder's context sits *above* the MediaQuery we return, so
            // MediaQuery.of(context) always reads the OS/system scale — never our
            // own override — meaning there is no risk of the multiplier compounding
            // on rebuilds. AppFontSize.medium (scale = 1.0) is effectively a no-op.
            final systemScaleFactor = MediaQuery.of(context).textScaler.scale(1.0);
            final textScaler = TextScaler.linear(systemScaleFactor * appConfig.fontScale.scale);

            return MediaQuery(
              data: MediaQuery.of(context).copyWith(textScaler: textScaler),
              child: mainContent,
            );
          },
          // showSemanticsDebugger: kDebugMode,
          showPerformanceOverlay: kProfileMode,
        );
      },
      loading: () {
        return MaterialApp(
          theme: AppTheme.buildTheme(appDarkColorScheme),
          darkTheme: AppTheme.buildTheme(appDarkColorScheme),
          themeMode: ThemeMode.dark,
          home: const Scaffold(body: Center(child: CircularProgressIndicator.adaptive())),
        );
      },
      error: (err, _) {
        FlutterNativeSplash.remove();
        return MaterialApp(
          theme: AppTheme.buildTheme(appDarkColorScheme),
          darkTheme: AppTheme.buildTheme(appDarkColorScheme),
          themeMode: ThemeMode.dark,
          home: Scaffold(body: Center(child: Text("Error: $err"))),
        );
      },
    );
  }
}

class _ForceUpdateScreen extends StatelessWidget {
  final String appBaseUrl;
  const _ForceUpdateScreen({required this.appBaseUrl});

  @override
  Widget build(BuildContext context) {
    final highlightColor = getHighlightColor(context);

    return Scaffold(
      body: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 40),
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            Icon(Icons.system_update, size: 80, color: highlightColor),
            const SizedBox(height: 24),
            const Text(
              "Update Required",
              style: TextStyle(fontSize: 24, fontWeight: FontWeight.bold),
            ),
            const SizedBox(height: 16),
            const Text(
              "A new version of Ọfọ Ozi is available. Please update to continue using the app.",
              textAlign: TextAlign.center,
              style: TextStyle(fontSize: 16),
            ),
            const SizedBox(height: 32),
            ElevatedButton(
              onPressed: () => {},
              style: ElevatedButton.styleFrom(
                backgroundColor: highlightColor,
                padding: const EdgeInsets.symmetric(horizontal: 32, vertical: 16),
                shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(15)),
              ),
              child: const Text(
                "Update Now",
                style: TextStyle(fontSize: 18, fontWeight: FontWeight.bold, color: Colors.white),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
