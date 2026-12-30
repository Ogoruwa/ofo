import "dart:io";
import "dart:ui";

import "package:tray_manager/tray_manager.dart";
import "package:window_manager/window_manager.dart";

/// Desktop tray & floating popover controller for the Ọfọ Ozi Mini-HUD.
///
/// Uses the native `window_manager` and `tray_manager` APIs (synchronous,
/// event-object listeners, Linux-safe context menu) and guards all calls to
/// desktop platforms (Linux, macOS, Windows) so mobile and widget tests never
/// invoke native desktop plugins.
class DesktopMiniHudController {
  static const Size miniHudSize = Size(340, 400);
  static const Size defaultMainSize = Size(960, 720);
  static const Size minimumMainSize = Size(640, 480);

  TrayIcon? _trayIcon;
  bool _isMiniHud = false;
  bool _allowClose = false;

  bool get isMiniHud => _isMiniHud;

  static bool get isSupported => Platform.isLinux || Platform.isMacOS || Platform.isWindows;

  void init({
    required void Function() onToggleMiniHud,
    required void Function() onOpenMain,
    required void Function() onHalt,
    String trayIconAsset = "assets/app/icon.png",
  }) {
    if (!isSupported) return;

    final window = WindowManager.instance.getCurrent();
    if (window != null) {
      window.title = "Ọfọ Ozi";
      window.minimumSize = minimumMainSize.toNative();
      window.addListener((event) {
        if (event is WindowCloseRequestedEvent && !_allowClose) {
          event.request.cancel();
          window.hide();
        }
      });
    }

    final tray = TrayIcon.create();
    if (tray == null) return;
    tray.icon = ImageAsset.fromAsset(trayIconAsset);
    tray.setTooltip("Ọfọ Ozi");

    final menu = Menu.create();
    if (menu != null) {
      final toggleItem = MenuItem.createWithLabelAndType("Toggle Mini-HUD", MenuItemType.normal);
      toggleItem?.addListener((e) {
        if (e is MenuItemClickedEvent) onToggleMiniHud();
      });

      final openItem = MenuItem.createWithLabelAndType("Open Ọfọ Ozi", MenuItemType.normal);
      openItem?.addListener((e) {
        if (e is MenuItemClickedEvent) onOpenMain();
      });

      final haltItem = MenuItem.createWithLabelAndType("Halt remote control", MenuItemType.normal);
      haltItem?.addListener((e) {
        if (e is MenuItemClickedEvent) onHalt();
      });

      final quitItem = MenuItem.createWithLabelAndType("Quit Ọfọ Ozi", MenuItemType.normal);
      quitItem?.addListener((e) {
        if (e is MenuItemClickedEvent) {
          _allowClose = true;
          dispose();
          WindowManager.instance.getCurrent()?.close();
        }
      });

      if (toggleItem != null) menu.addItem(toggleItem);
      if (openItem != null) menu.addItem(openItem);
      menu.addSeparator();
      if (haltItem != null) menu.addItem(haltItem);
      menu.addSeparator();
      if (quitItem != null) menu.addItem(quitItem);

      tray.setContextMenu(menu);
    }

    tray.setContextMenuTrigger(ContextMenuTrigger.rightClicked);
    tray.setVisible(true);
    // Retain reference so GC does not drop the native tray icon handle.
    _trayIcon = tray;
  }

  void enterMiniHud() {
    if (!isSupported) return;
    _isMiniHud = true;
    final window = WindowManager.instance.getCurrent();
    if (window == null) return;
    window.isAlwaysOnTop = true;
    window.setSize(miniHudSize.toNative(), false);
    window.show();
    window.focus();
  }

  void restoreMainWindow() {
    if (!isSupported) return;
    _isMiniHud = false;
    final window = WindowManager.instance.getCurrent();
    if (window == null) return;
    window.isAlwaysOnTop = false;
    window.setSize(defaultMainSize.toNative(), false);
    window.show();
    window.focus();
  }

  void toggleMiniHud() {
    if (_isMiniHud) {
      restoreMainWindow();
    } else {
      enterMiniHud();
    }
  }

  void dispose() {
    _trayIcon?.dispose();
    _trayIcon = null;
  }
}
