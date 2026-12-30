import "dart:io";
import "dart:math";

import "package:flutter/material.dart";
import "package:flutter/services.dart";
import "package:go_router/go_router.dart";
import "package:url_launcher/url_launcher.dart";
import "package:path_provider/path_provider.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:flutter_cache_manager/flutter_cache_manager.dart";

import "package:ofo_ozi/routes.dart";
import "package:ofo_ozi/platform/android_keystore.dart";
import "package:ofo_ozi/platform/local_auth.dart";
import "package:ofo_ozi/utilities/app_feedback.dart";
import "package:ofo_ozi/widgets/settings.widget.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";
import "package:ofo_ozi/widgets/app_subtitle.widget.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";

class StorageRoute extends ConsumerStatefulWidget {
  const StorageRoute({super.key});

  @override
  ConsumerState<StorageRoute> createState() => _StorageRouteState();
}

class _StorageRouteState extends ConsumerState<StorageRoute> {
  String _cacheSize = "Calculating...";
  String _totalSize = "Calculating...";

  @override
  void initState() {
    super.initState();
    _calculateStorage();
  }

  bool get _isSandboxedDocumentsPlatform => Platform.isAndroid || Platform.isIOS;

  Future<void> _calculateStorage() async {
    try {
      final cacheDir = await getApplicationCacheDirectory();
      final appSupportDir = await getApplicationSupportDirectory();

      final cacheBytes = await _getDirectorySize(cacheDir);
      var totalBytes = cacheBytes + await _getDirectorySize(appSupportDir);
      if (_isSandboxedDocumentsPlatform) {
        final appDocumentsDir = await getApplicationDocumentsDirectory();
        totalBytes += await _getDirectorySize(appDocumentsDir);
      }

      if (mounted) {
        setState(() {
          _cacheSize = _formatBytes(cacheBytes);
          _totalSize = _formatBytes(totalBytes);
        });
      }
    } catch (e) {
      debugPrint("Error calculating storage: $e");
    }
  }

  Future<int> _getDirectorySize(Directory directory) async {
    int totalSize = 0;
    try {
      if (directory.existsSync()) {
        await for (var entity in directory.list(recursive: true, followLinks: false)) {
          if (entity is File) {
            try {
              totalSize += await entity.length();
            } on FileSystemException {
              // Skip unreadable or concurrently deleted files.
            }
          }
        }
      }
    } catch (e) {
      debugPrint("Error getting directory size: $e");
    }
    return totalSize;
  }

  String _formatBytes(int bytes) {
    if (bytes <= 0) return "0 B";
    const suffixes = ["B", "KB", "MB", "GB"];
    var i = (log(bytes) / log(1024)).floor();
    return "${(bytes / pow(1024, i)).toStringAsFixed(2)} ${suffixes[i]}";
  }

  static const _systemChannel = MethodChannel("org.ofo.ofo_ozi/system");

  Future<void> _openAppSettings(BuildContext context) async {
    try {
      if (Platform.isAndroid) {
        final opened = await _systemChannel.invokeMethod<bool>("openAppSettings");
        if (opened == true) return;
      } else if (Platform.isIOS) {
        final url = Uri.parse("app-settings:");
        if (await canLaunchUrl(url)) {
          await launchUrl(url, mode: LaunchMode.externalApplication);
          return;
        }
      }

      if (context.mounted) {
        AppFeedback.showInfo(context, "Please manage storage in your device's App Info settings.");
      }
    } catch (e) {
      if (context.mounted) {
        AppFeedback.showError(context, "Could not open settings: $e");
      }
    }
  }

  Future<void> _clearCache(BuildContext context) async {
    try {
      final cacheDir = await getApplicationCacheDirectory();
      if (cacheDir.existsSync()) {
        await cacheDir.delete(recursive: true);
        await cacheDir.create(recursive: true);
      }

      await DefaultCacheManager().emptyCache();
      PaintingBinding.instance.imageCache.clear();
      PaintingBinding.instance.imageCache.clearLiveImages();

      await _calculateStorage();

      if (context.mounted) {
        AppFeedback.showSuccess(context, "Cache cleared successfully.");
      }
    } catch (e) {
      if (context.mounted) {
        AppFeedback.showError(context, "Failed to clear cache: $e");
      }
    }
  }

  Future<void> _clearAllData(BuildContext context, WidgetRef ref) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text("Clear all app data?"),
        content: const Text(
          "This will permanently delete all your local settings, cached data, and log you out. This action cannot be undone.",
        ),
        actions: [
          TextButton(onPressed: () => context.pop(false), child: const Text("Cancel")),
          TextButton(
            onPressed: () => context.pop(true),
            style: TextButton.styleFrom(foregroundColor: Theme.of(context).colorScheme.error),
            child: const Text("Clear Everything"),
          ),
        ],
      ),
    );

    if (confirmed == true) {
      try {
        final bridge = ref.read(ofoBridgeProvider);
        final prefs = ref.read(sharedPreferencesProvider);
        if (bridge.currentStatus.running) {
          final authStatus = await bridge.localAuthStatus();
          if (!authStatus.unlocked) {
            if (!LocalAuthPlatform.isSupported) {
              if (context.mounted) {
                AppFeedback.showError(context, "Unlock this device before clearing all app data.");
              }
              return;
            }
            final unlocked = await LocalAuthPlatform.unlockWithOsPrompt(bridge);
            if (!unlocked) {
              if (context.mounted) {
                AppFeedback.showError(context, "Local unlock was cancelled or not verified.");
              }
              return;
            }
          }
          final peers = await bridge.listPeers();
          for (final peer in peers) {
            await LocalAuthPlatform.runWithUnlock(
              bridge,
              () => bridge.revokePeer(nodeId: peer.nodeId),
            );
          }
          await bridge.localAuthLock();
          await bridge.stopNode();
        }

        await AndroidKeystoreEnvelope.deleteKey();
        await prefs.clear();

        final cacheDir = await getApplicationCacheDirectory();
        if (cacheDir.existsSync()) {
          await cacheDir.delete(recursive: true);
        }

        final appSupportDir = await getApplicationSupportDirectory();
        if (appSupportDir.existsSync()) {
          await appSupportDir.delete(recursive: true);
        }

        // Only delete Documents on sandboxed mobile OSes; on desktop it is the user's ~/Documents.
        if (_isSandboxedDocumentsPlatform) {
          final appDocumentsDir = await getApplicationDocumentsDirectory();
          if (appDocumentsDir.existsSync()) {
            await appDocumentsDir.delete(recursive: true);
          }
        }

        if (context.mounted) {
          AppFeedback.showSuccess(context, "All app data cleared successfully.");
          context.goNamed(AppRoutes.onboarding.name);
        }
      } catch (e) {
        if (context.mounted) {
          AppFeedback.showError(context, "Failed to clear data: $e");
          context.goNamed(AppRoutes.home.name);
        }
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final highlightColor = scheme.primary;
    final cardColor = scheme.surface;

    return AppPageScaffold(
      title: "Storage",
      padding: EdgeInsets.zero,
      leading: context.canPop()
          ? IconButton(
              icon: const Icon(Icons.arrow_back_rounded, size: 22),
              onPressed: () => context.pop(),
            )
          : const SizedBox.shrink(),
      body: SafeArea(
        child: SingleChildScrollView(
          padding: const EdgeInsets.symmetric(vertical: 20),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 8),
                child: AppSubtitle(
                  child: Text(
                    "App data currently occupies $_totalSize.",
                    style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 14),
                  ),
                ),
              ),
              const SizedBox(height: 12),
              SettingsMenuCard(
                icon: Icons.cleaning_services_outlined,
                title: "Clear Cache",
                subtitle: "Remove temporary files ($_cacheSize)",
                cardColor: cardColor,
                highlightColor: highlightColor,
                trailing: const SizedBox.shrink(),
                onTap: () => _clearCache(context),
              ),
              const SizedBox(height: 8),
              SettingsMenuCard(
                icon: Icons.settings_applications_outlined,
                title: "System Storage",
                subtitle: "Manage storage in OS settings",
                cardColor: cardColor,
                highlightColor: highlightColor,
                onTap: () => _openAppSettings(context),
              ),
              const SizedBox(height: 8),
              SettingsMenuCard(
                icon: Icons.delete_forever_outlined,
                title: "Clear App Data",
                subtitle: "Wipe all local data and sign out.",
                cardColor: cardColor,
                highlightColor: scheme.error,
                trailing: const SizedBox.shrink(),
                onTap: () => _clearAllData(context, ref),
              ),
              const SizedBox(height: 24),
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 20),
                child: Container(
                  padding: const EdgeInsets.all(16),
                  decoration: BoxDecoration(
                    color: scheme.secondary.withValues(alpha: 0.1),
                    borderRadius: BorderRadius.circular(14),
                    border: Border.all(color: scheme.secondary.withValues(alpha: 0.3)),
                  ),
                  child: Row(
                    children: [
                      Icon(Icons.warning_amber_rounded, color: scheme.secondary),
                      const SizedBox(width: 12),
                      Expanded(
                        child: Text(
                          "Clearing app data removes your local account and resets all preferences.",
                          style: TextStyle(
                            fontSize: 13,
                            color: scheme.onSurface.withValues(alpha: 0.8),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
