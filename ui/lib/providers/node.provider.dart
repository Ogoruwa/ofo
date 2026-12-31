import "dart:io";

import "package:path_provider/path_provider.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/platform/android_overlay.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";
import "package:ofo_ozi/utilities/app_logger.dart";

bool isControllerOnlyNode(NodeStatusDto status) {
  return status.running && (status.mode == "controller" || !status.targetRole);
}

class NodeStatusNotifier extends Notifier<NodeStatusDto> {
  @override
  NodeStatusDto build() => ref.watch(ofoBridgeProvider).currentStatus;

  Future<void> refresh() async {
    final next = await ref.read(ofoBridgeProvider).getNodeStatus();
    if (!ref.mounted) return;
    state = next;
  }

  Future<void> start({required NodeMode mode}) async {
    final base = await getApplicationSupportDirectory();

    // Create a subdirectory because the support directory's mode is 0771
    // 'ofo' requires 0700 for the data directory
    final dir = Directory("${base.path}/node");

    await dir.create(recursive: true);

    final next = await ref.read(ofoBridgeProvider).startNode(dataDir: dir.path, mode: mode.name);
    if (!ref.mounted) return;
    state = next;
  }

  /// Restarts the embedded node immediately so a new node mode takes effect without
  /// requiring an app restart.
  Future<void> restart({required NodeMode mode}) async {
    final bridge = ref.read(ofoBridgeProvider);
    if (bridge.currentStatus.running) {
      await bridge.stopNode();
      if (!ref.mounted) return;
      state = bridge.currentStatus;
    }
    await start(mode: mode);
    if (!ref.mounted) return;
    if (state.controllerRole) {
      final settings = await ref.read(UserConfigProviders.node.future);
      if (!ref.mounted) return;
      if (settings.voiceModelsDirectory.trim().isNotEmpty) {
        try {
          await configureVoiceModels(settings.voiceModelsDirectory);
        } catch (error, stack) {
          AppLogger.error("node.restart.models", error, stack);
          // Missing or invalid voice models must not prevent switching node mode.
        }
      }
    }
  }

  Future<String> configureVoiceModels(String modelsRoot) async {
    final bridge = ref.read(ofoBridgeProvider);
    final message = await bridge.configureVoiceModels(modelsRoot: modelsRoot);
    final next = await bridge.getNodeStatus();
    if (!ref.mounted) return message;
    state = next;
    return message;
  }

  void set(NodeStatusDto status) {
    state = status;
  }
}

final nodeStatusProvider = NotifierProvider<NodeStatusNotifier, NodeStatusDto>(
  NodeStatusNotifier.new,
);

final controllerOnlyProvider = Provider<bool>((ref) {
  return ref.watch(nodeStatusProvider.select(isControllerOnlyNode));
});

final nodeStartupProvider = FutureProvider<void>((ref) async {
  final onboarded = await ref.watch(
    UserConfigProviders.metrics.selectAsync((config) => config.isOnboarded),
  );
  if (!onboarded) return;

  // Read node settings rather than watching them so mode changes in NodeSettingsRoute
  // go solely through `nodeStatusProvider.notifier.restart(...)` without racing startup.
  final nodeConfig = await ref.read(UserConfigProviders.node.future);
  final nodeStatusNotifier = ref.read(nodeStatusProvider.notifier);

  // It may still be running after a hot restart.
  await nodeStatusNotifier.refresh();

  if (!ref.read(nodeStatusProvider).running) {
    await nodeStatusNotifier.start(mode: nodeConfig.nodeMode);
  }

  final status = ref.read(nodeStatusProvider);
  final modelsDir = nodeConfig.voiceModelsDirectory.trim();
  if (status.controllerRole && modelsDir.isNotEmpty) {
    if (!Directory(modelsDir).existsSync()) {
      AppLogger.info("node.startup.models", "Voice models directory not found; skipping load.");
    } else {
      try {
        await nodeStatusNotifier.configureVoiceModels(modelsDir);
        if (nodeConfig.wakeWordEnabled) {
          final hasMic = !AndroidOverlay.isSupported || await AndroidOverlay.ensureMicPermission();
          if (hasMic) {
            await ref
                .read(ofoBridgeProvider)
                .voiceSetWakeWord(enabled: true, wakePhrase: nodeConfig.wakePhrase);
          }
          if (nodeConfig.liveOverlayEnabled &&
              AndroidOverlay.isSupported &&
              await AndroidOverlay.canDrawOverlays()) {
            await AndroidOverlay.show(
              label: status.shortNodeId.isNotEmpty ? status.shortNodeId : "Ọfọ Ozi",
              listening: false,
              paused: false,
              pauseAvailable: false,
            );
          }
        }
      } catch (error, stack) {
        AppLogger.error("node.startup.models", error, stack);
        // Invalid voice models must not prevent the node from starting.
      }
    }
  }
});

/// Shared across route lifetimes so leaving Node Settings while an async save (e.g. KWS start)
/// is running preserves the in-flight guard and final status/error message on re-entry.
class NodeSettingsSaveState {
  final bool saving;
  final NodeMode? pendingMode;
  final String? statusMessage;
  final bool isError;

  const NodeSettingsSaveState({
    this.saving = false,
    this.pendingMode,
    this.statusMessage,
    this.isError = false,
  });
}

class NodeSettingsSaveNotifier extends Notifier<NodeSettingsSaveState> {
  @override
  NodeSettingsSaveState build() => const NodeSettingsSaveState();

  void clearStatus() {
    state = NodeSettingsSaveState(saving: state.saving, pendingMode: state.pendingMode);
  }

  Future<void> run(
    Future<String?> Function() action, {
    required String successMessage,
    NodeMode? pendingMode,
  }) async {
    if (state.saving) return;
    state = NodeSettingsSaveState(saving: true, pendingMode: pendingMode);
    try {
      final overrideMessage = await action();
      state = NodeSettingsSaveState(
        saving: false,
        statusMessage: overrideMessage ?? successMessage,
        isError: false,
      );
    } catch (err, stack) {
      AppLogger.error("node_settings.save", err, stack);
      state = NodeSettingsSaveState(saving: false, statusMessage: err.toString(), isError: true);
    }
  }
}

final nodeSettingsSaveProvider =
    NotifierProvider<NodeSettingsSaveNotifier, NodeSettingsSaveState>(
      NodeSettingsSaveNotifier.new,
    );
