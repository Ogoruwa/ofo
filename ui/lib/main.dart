import "dart:async";
import "dart:io";

import "package:flutter/foundation.dart" show FlutterError, PlatformDispatcher;
import "package:flutter/widgets.dart" show runApp;
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart";
import "package:flutter/material.dart" show WidgetsFlutterBinding, WidgetsBinding;
import "package:flutter_native_splash/flutter_native_splash.dart" show FlutterNativeSplash;

import "package:ofo_ozi/app.dart" show OfoOziApp;
import "package:ofo_ozi/bridge/bridge.dart";
import "package:ofo_ozi/desktop/mini_hud_window.dart";
import "package:ofo_ozi/generated/bridge/frb_generated.dart";
import "package:ofo_ozi/platform/android_fgs.dart";
import "package:ofo_ozi/platform/local_notifications.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart" show nodeStatusProvider;
import "package:ofo_ozi/routes.dart" show AppRoutes, appRouterProvider;
import "package:ofo_ozi/utilities/app_logger.dart";

void main() async {
  WidgetsFlutterBinding.ensureInitialized();

  FlutterError.onError = (details) {
    AppLogger.error("flutter", details.exception, details.stack);
    FlutterError.presentError(details);
  };
  PlatformDispatcher.instance.onError = (error, stack) {
    AppLogger.error("platform", error, stack);
    return true;
  };

  OfoBridge bridge;
  try {
    if (Platform.isAndroid || Platform.isIOS) {
      final lib = Platform.isIOS
          ? ExternalLibrary.process(iKnowHowToUseIt: true)
          : ExternalLibrary.open("libofo_ffi.so");
      await OfoRustLib.init(externalLibrary: lib);
      bridge = FrbOfoBridge();
    } else if (Platform.isLinux || Platform.isMacOS || Platform.isWindows) {
      bridge = UnixSocketOfoBridge();
    } else {
      bridge = StubOfoBridge.dual();
    }
  } catch (error, stack) {
    AppLogger.error("bootstrap", error, stack);
    bridge = StubOfoBridge.dual();
  }

  final container = ProviderContainer(overrides: [ofoBridgeProvider.overrideWithValue(bridge)]);

  if (AndroidFgs.isSupported) {
    AndroidFgs.setTier9HaltHandler(() async {
      try {
        await container.read(nodeStatusProvider.notifier).refresh();
      } catch (error, stack) {
        AppLogger.error("fgs.halt", error, stack);
      }
    });
  }

  LocalNotificationsService.onTap = (payload) async {
    try {
      final router = await container.read(appRouterProvider.future);
      if (payload.startsWith("peer:")) {
        final peerId = payload.substring(5).trim();
        if (peerId.isNotEmpty) {
          router.goNamed(AppRoutes.peers.name, queryParameters: {"peer": peerId});
          return;
        }
      }
      if (payload == "peers") {
        router.goNamed(AppRoutes.peers.name);
      }
    } catch (error, stack) {
      AppLogger.error("local_notifications.tap", error, stack);
    }
  };
  unawaited(LocalNotificationsService.initialize());

  if (DesktopMiniHudController.isSupported) {
    final miniHud = DesktopMiniHudController();
    miniHud.init(
      onToggleMiniHud: () async {
        try {
          miniHud.toggleMiniHud();
          final router = await container.read(appRouterProvider.future);
          router.go(miniHud.isMiniHud ? AppRoutes.miniHud.path : AppRoutes.home.path);
        } catch (error, stack) {
          AppLogger.error("desktop.mini_hud", error, stack);
        }
      },
      onOpenMain: () async {
        try {
          miniHud.restoreMainWindow();
          final router = await container.read(appRouterProvider.future);
          router.go(AppRoutes.home.path);
        } catch (error, stack) {
          AppLogger.error("desktop.open_main", error, stack);
        }
      },
      onHalt: () async {
        try {
          await bridge.setLocalKill(killed: true);
        } catch (error, stack) {
          AppLogger.error("desktop.halt", error, stack);
        }
      },
    );
  }

  FlutterNativeSplash.preserve(widgetsBinding: WidgetsBinding.instance);

  runApp(UncontrolledProviderScope(container: container, child: const OfoOziApp()));
}
