import "package:flutter/material.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";
import "package:go_router/go_router.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/platform/android_ble.dart";
import "package:ofo_ozi/platform/android_fgs.dart";
import "package:ofo_ozi/platform/android_overlay.dart";
import "package:ofo_ozi/platform/local_auth.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";
import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/widgets/node_settings.widget.dart";

class NodeSettingsRoute extends ConsumerStatefulWidget {
  const NodeSettingsRoute({super.key});

  @override
  ConsumerState<NodeSettingsRoute> createState() => _NodeSettingsRouteState();
}

class _NodeSettingsRouteState extends ConsumerState<NodeSettingsRoute> with WidgetsBindingObserver {
  bool _fgsRunning = false;
  bool _micGranted = true;
  bool _overlayGranted = true;
  NodeSettingsTab _selectedTab = NodeSettingsTab.controller;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _loadInitialState();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      _refreshPermissions();
    }
  }

  Future<void> _refreshPermissions() async {
    if (!AndroidOverlay.isSupported) return;
    final mic = await AndroidOverlay.hasMicPermission();
    final overlay = await AndroidOverlay.canDrawOverlays();
    if (!mounted) return;
    setState(() {
      _micGranted = mic;
      _overlayGranted = overlay;
    });
  }

  Future<void> _loadInitialState() async {
    try {
      await ref.read(nodeStatusProvider.notifier).refresh();
    } catch (error, stack) {
      AppLogger.error("node_settings.init", error, stack);
      // Leave current cached status if the node is stopped or unreachable.
    }
    await _refreshPermissions();
    if (!AndroidFgs.isSupported) return;
    final running = await AndroidFgs.isRunning();
    if (running) {
      final status = ref.read(nodeStatusProvider);
      final expected = status.visibility == "discoverable" || status.visibility == "lan";
      final actual = await AndroidFgs.isDiscoverable();
      if (actual != expected) {
        await AndroidFgs.setDiscoverable(expected);
      }
    }
    if (!mounted) return;
    setState(() => _fgsRunning = running);
  }

  Future<void> _runSave(
    Future<void> Function() action, {
    required String successMessage,
    NodeMode? pendingMode,
  }) {
    return ref.read(nodeSettingsSaveProvider.notifier).run(
      () async {
        await action();
        return null;
      },
      successMessage: successMessage,
      pendingMode: pendingMode,
    );
  }

  Future<void> _setNodeMode(NodeMode nodeMode) async {
    setState(() {
      if (nodeMode == NodeMode.controller) {
        _selectedTab = NodeSettingsTab.controller;
      } else if (nodeMode == NodeMode.target) {
        _selectedTab = NodeSettingsTab.target;
      }
    });
    final nodeNotifier = ref.read(UserConfigProviders.node.notifier);
    final nodeStatusNotifier = ref.read(nodeStatusProvider.notifier);
    await _runSave(
      () async {
        await nodeNotifier.setNodeMode(nodeMode);
        await nodeStatusNotifier.restart(mode: nodeMode);
      },
      successMessage: "Node mode updated to ${_modeLabel(nodeMode)}.",
      pendingMode: nodeMode,
    );
  }

  Future<void> _toggleWakeWord(bool enabled) async {
    if (!enabled) {
      final nodeNotifier = ref.read(UserConfigProviders.node.notifier);
      final bridge = ref.read(ofoBridgeProvider);
      await ref.read(nodeSettingsSaveProvider.notifier).run(() async {
        // Always persist false first so wake word cannot auto-start on next launch even if
        // stopping the live listener fails.
        await nodeNotifier.setWakeWordEnabled(false);
        String? message;
        try {
          await bridge.voiceSetWakeWord(enabled: false);
        } catch (error, stack) {
          AppLogger.error("node_settings.kws_stop", error, stack);
          message = "Wake word disabled, but stopping the active listener failed.";
        }
        await AndroidOverlay.hide();
        return message;
      }, successMessage: "Wake word disabled.");
      return;
    }

    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text("Enable opt-in wake word?"),
        content: const Text(
          "Wake word keeps listening in the background on this device, which increases battery usage and keeps the OS microphone indicator visible. Push-to-talk remains available anytime.",
        ),
        actions: [
          TextButton(onPressed: () => ctx.pop(false), child: const Text("Cancel")),
          FilledButton(onPressed: () => ctx.pop(true), child: const Text("Enable")),
        ],
      ),
    );

    if (confirmed == true && mounted) {
      final nodeNotifier = ref.read(UserConfigProviders.node.notifier);
      final bridge = ref.read(ofoBridgeProvider);
      final initialSettings = ref.read(UserConfigProviders.node).value;
      final wakePhrase = initialSettings?.wakePhrase ?? "Ofo, listen";
      final liveOverlayEnabled = initialSettings?.liveOverlayEnabled ?? false;
      await _runSave(() async {
        final micGranted = await AndroidOverlay.ensureMicPermission();
        if (!micGranted) {
          throw Exception("Microphone permission is required for wake word listening.");
        }
        // Start KWS before persisting `true` so the UI never claims wake word is on when it failed.
        final started = await bridge.voiceSetWakeWord(enabled: true, wakePhrase: wakePhrase);
        if (!started) {
          throw Exception("Wake word is not available on this device.");
        }
        await nodeNotifier.setWakeWordEnabled(true);
        if (liveOverlayEnabled && AndroidOverlay.isSupported) {
          if (await AndroidOverlay.canDrawOverlays()) {
            await AndroidOverlay.show(label: "Ọfọ ready");
          } else {
            await AndroidOverlay.requestPermission();
          }
        }
      }, successMessage: "Wake word enabled.");
    }
  }

  Future<void> _editWakePhrase(String currentPhrase) async {
    final updated = await showDialog<String>(
      context: context,
      builder: (_) => _WakePhraseDialog(initialPhrase: currentPhrase),
    );
    if (updated == null || !mounted) return;
    final nodeNotifier = ref.read(UserConfigProviders.node.notifier);
    final bridge = ref.read(ofoBridgeProvider);
    final wakeEnabled = ref.read(UserConfigProviders.node).value?.wakeWordEnabled ?? false;
    await _runSave(() async {
      final savedPhrase = updated.trim().isEmpty ? "Ofo, listen" : updated.trim();
      if (wakeEnabled) {
        final micGranted = await AndroidOverlay.ensureMicPermission();
        if (!micGranted) {
          throw Exception("Microphone permission is required for wake word listening.");
        }
        final started = await bridge.voiceSetWakeWord(enabled: true, wakePhrase: savedPhrase);
        if (!started) {
          throw Exception("Wake word is not available on this device.");
        }
      }
      await nodeNotifier.setWakePhrase(updated);
    }, successMessage: "Wake phrase updated.");
  }

  Future<void> _setLiveOverlayEnabled(bool enabled) async {
    final nodeNotifier = ref.read(UserConfigProviders.node.notifier);
    final wakeWordEnabled = ref.read(UserConfigProviders.node).value?.wakeWordEnabled ?? false;
    await _runSave(() async {
      await nodeNotifier.setLiveOverlayEnabled(enabled);
      if (AndroidOverlay.isSupported) {
        if (enabled && wakeWordEnabled) {
          if (await AndroidOverlay.canDrawOverlays()) {
            await AndroidOverlay.show(label: "Ọfọ ready");
          } else {
            await AndroidOverlay.requestPermission();
          }
        } else if (!enabled) {
          await AndroidOverlay.hide();
        }
      }
    }, successMessage: enabled ? "Live overlay enabled." : "Live overlay disabled.");
  }

  Future<void> _setDiscoverable(bool enabled) async {
    final visibility = enabled ? "discoverable" : "hidden";
    final bridge = ref.read(ofoBridgeProvider);
    final nodeStatusNotifier = ref.read(nodeStatusProvider.notifier);
    await _runSave(() async {
      final updated = await LocalAuthPlatform.runWithUnlock(
        bridge,
        () => bridge.setVisibility(visibility: visibility),
      );
      nodeStatusNotifier.set(updated);
      if (AndroidFgs.isSupported && await AndroidFgs.isRunning()) {
        await AndroidFgs.setDiscoverable(enabled);
      }
      if (AndroidBleDiscovery.isSupportedPlatform) {
        if (enabled && updated.listenAddr != null && updated.listenAddr!.isNotEmpty) {
          if (await AndroidBleDiscovery.hasAdvertisePermission()) {
            await AndroidBleDiscovery.startAdvertising(
              addr: updated.listenAddr!,
              label: updated.shortNodeId,
              pairingOpen: false,
            );
          }
        } else {
          await AndroidBleDiscovery.stopAdvertising();
        }
      }
    }, successMessage: enabled ? "Node discoverability enabled." : "Node hidden from discovery.");
  }

  Future<void> _setBackgroundListener(bool enabled, {required bool isDiscoverable}) async {
    await _runSave(() async {
      if (enabled) {
        await AndroidFgs.start(discoverable: isDiscoverable);
      } else {
        await AndroidFgs.stop();
      }
      if (!mounted) return;
      setState(() => _fgsRunning = enabled);
    }, successMessage: enabled ? "Background listener started." : "Background listener stopped.");
  }

  static String _modeLabel(NodeMode mode) => switch (mode) {
    NodeMode.controller => "Controller",
    NodeMode.dual => "Dual",
    NodeMode.target => "Target",
  };

  static String _modeDescription(NodeMode mode) => switch (mode) {
    NodeMode.controller =>
      "Sends text and voice commands to paired Targets. Incoming remote control is disabled.",
    NodeMode.dual =>
      "Sends commands to paired Targets and accepts remote control from paired Controllers.",
    NodeMode.target =>
      "Accepts remote control from paired Controllers. Outgoing commands and voice are disabled.",
  };

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final saveState = ref.watch(nodeSettingsSaveProvider);
    final saving = saveState.saving;
    final statusMessage = saveState.statusMessage;
    final isError = saveState.isError;
    final status = ref.watch(nodeStatusProvider);
    final nodeSettings = ref.watch(UserConfigProviders.node).value;
    final wakeWordEnabled = nodeSettings?.wakeWordEnabled ?? false;
    final wakePhrase = nodeSettings?.wakePhrase ?? "Ofo, listen";
    final liveOverlayEnabled = nodeSettings?.liveOverlayEnabled ?? false;
    final isDiscoverable = status.visibility == "discoverable" || status.visibility == "lan";

    final activeMode =
        saveState.pendingMode ??
        NodeMode.values.firstWhere((m) => m.name == status.mode, orElse: () => NodeMode.controller);

    final controllerEnabled = activeMode == NodeMode.controller || activeMode == NodeMode.dual;
    final targetEnabled = activeMode == NodeMode.target || activeMode == NodeMode.dual;

    final activeTab = switch (_selectedTab) {
      NodeSettingsTab.controller when !controllerEnabled => NodeSettingsTab.target,
      NodeSettingsTab.target when !targetEnabled => NodeSettingsTab.controller,
      _ => _selectedTab,
    };

    return AppPageScaffold(
      title: "Node Settings",
      padding: EdgeInsets.zero,
      leading: context.canPop()
          ? IconButton(
              icon: const Icon(Icons.chevron_left, size: 32),
              onPressed: () => context.pop(),
            )
          : const SizedBox.shrink(),
      body: SafeArea(
        child: SingleChildScrollView(
          padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (saving) const LinearProgressIndicator(minHeight: 2),
              // 1. Primary setting: Node Mode
              AppSurfaceCard(
                padding: const EdgeInsets.all(16),
                borderRadius: BorderRadius.circular(16),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      "NODE MODE",
                      style: theme.textTheme.labelSmall?.copyWith(
                        color: scheme.onSurfaceVariant,
                        fontWeight: FontWeight.w600,
                        letterSpacing: 1.0,
                      ),
                    ),
                    const SizedBox(height: 10),
                    NodeModeSelector(value: activeMode, enabled: !saving, onChanged: _setNodeMode),
                    const SizedBox(height: 12),
                    Text(
                      _modeDescription(activeMode),
                      style: theme.textTheme.bodySmall?.copyWith(
                        color: scheme.onSurfaceVariant,
                        height: 1.4,
                      ),
                    ),
                  ],
                ),
              ),

              const SizedBox(height: 20),

              // 2. Role-gated tab bar
              NodeSettingsTabBar(
                selected: activeTab,
                controllerEnabled: controllerEnabled,
                targetEnabled: targetEnabled,
                onChanged: (tab) => setState(() => _selectedTab = tab),
              ),

              const SizedBox(height: 16),

              // 3. Active tab settings
              AnimatedSwitcher(
                duration: const Duration(milliseconds: 180),
                child: activeTab == NodeSettingsTab.controller
                    ? ControllerSettingsSection(
                        key: const ValueKey("controller_settings"),
                        wakeWordEnabled: wakeWordEnabled,
                        modelsConfigured: status.modelsConfigured,
                        enabled: !saving,
                        onWakeWordChanged: _toggleWakeWord,
                        children: [
                          Material(
                            type: MaterialType.transparency,
                            child: ListTile(
                              key: const Key("wake_phrase_tile"),
                              contentPadding: EdgeInsets.zero,
                              title: const Text("Wake phrase"),
                              subtitle: Text(
                                wakePhrase,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                              ),
                              trailing: const Icon(Icons.edit_outlined, size: 18),
                              enabled: !saving,
                              onTap: !saving ? () => _editWakePhrase(wakePhrase) : null,
                            ),
                          ),
                          if (AndroidOverlay.isSupported) ...[
                            if (!_micGranted)
                              ListTile(
                                key: const Key("mic_permission_tile"),
                                contentPadding: EdgeInsets.zero,
                                leading: Icon(Icons.mic_off_outlined, color: scheme.secondary),
                                title: const Text("Microphone access needed"),
                                subtitle: const Text("Required for voice commands and wake word."),
                                trailing: TextButton(
                                  onPressed: () async {
                                    await AndroidOverlay.ensureMicPermission();
                                    await _refreshPermissions();
                                  },
                                  child: const Text("Allow"),
                                ),
                              ),
                            ListTile(
                              key: const Key("battery_optimization_tile"),
                              contentPadding: EdgeInsets.zero,
                              leading: Icon(
                                Icons.battery_saver_outlined,
                                color: scheme.onSurfaceVariant,
                              ),
                              title: const Text("Battery optimization"),
                              subtitle: const Text(
                                "Set Ọfọ Ozi to Unrestricted so Android doesn't stop background listening.",
                              ),
                              trailing: TextButton(
                                onPressed: () async {
                                  await AndroidOverlay.openBatteryOptimizationSettings();
                                },
                                child: const Text("Settings"),
                              ),
                            ),
                            SwitchListTile(
                              key: const Key("live_overlay_switch"),
                              contentPadding: EdgeInsets.zero,
                              title: const Text("Live overlay"),
                              subtitle: const Text(
                                "Show a draggable floating pill over other apps while wake word is enabled.",
                              ),
                              value: liveOverlayEnabled,
                              onChanged: !saving ? _setLiveOverlayEnabled : null,
                            ),
                            if (!_overlayGranted)
                              ListTile(
                                key: const Key("overlay_permission_tile"),
                                contentPadding: EdgeInsets.zero,
                                leading: Icon(Icons.layers_outlined, color: scheme.secondary),
                                title: const Text("Display over other apps needed"),
                                subtitle: const Text("Required to show the Live overlay pill."),
                                trailing: TextButton(
                                  onPressed: () async {
                                    await AndroidOverlay.requestPermission();
                                    await _refreshPermissions();
                                  },
                                  child: const Text("Allow"),
                                ),
                              ),
                          ],
                        ],
                      )
                    : TargetSettingsSection(
                        key: const ValueKey("target_settings"),
                        children: [
                          SwitchListTile(
                            key: const Key("lan_discoverability_switch"),
                            contentPadding: EdgeInsets.zero,
                            title: const Text("LAN discoverability"),
                            subtitle: const Text(
                              "Advertise this node on the local network so paired Controllers can find it.",
                            ),
                            value: isDiscoverable,
                            onChanged: !saving ? _setDiscoverable : null,
                          ),
                          if (AndroidFgs.isSupported) ...[
                            Divider(
                              height: 16,
                              color: scheme.outlineVariant.withValues(alpha: 0.6),
                            ),
                            SwitchListTile(
                              key: const Key("background_listener_switch"),
                              contentPadding: EdgeInsets.zero,
                              title: const Text("Background listener"),
                              subtitle: const Text(
                                "Keep listening for paired Controllers in a foreground service with a quick Halt action.",
                              ),
                              value: _fgsRunning,
                              onChanged: !saving
                                  ? (enabled) => _setBackgroundListener(
                                      enabled,
                                      isDiscoverable: isDiscoverable,
                                    )
                                  : null,
                            ),
                          ],
                        ],
                      ),
              ),

              if (statusMessage != null) ...[
                const SizedBox(height: 16),
                _StatusBanner(
                  message: statusMessage,
                  isError: isError,
                  onDismiss: () => ref.read(nodeSettingsSaveProvider.notifier).clearStatus(),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

class _StatusBanner extends StatelessWidget {
  const _StatusBanner({required this.message, required this.isError, required this.onDismiss});

  final String message;
  final bool isError;
  final VoidCallback onDismiss;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final accent = isError ? scheme.error : scheme.primary;

    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      decoration: BoxDecoration(
        color: accent.withValues(alpha: 0.10),
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: accent.withValues(alpha: 0.45)),
      ),
      child: Row(
        children: [
          Icon(isError ? Icons.error_outline : Icons.check_circle_outline, size: 18, color: accent),
          const SizedBox(width: 10),
          Expanded(
            child: Text(
              message,
              style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurface),
            ),
          ),
          IconButton(
            onPressed: onDismiss,
            icon: const Icon(Icons.close, size: 16),
            visualDensity: VisualDensity.compact,
            tooltip: "Dismiss",
          ),
        ],
      ),
    );
  }
}

class _WakePhraseDialog extends StatefulWidget {
  final String initialPhrase;

  const _WakePhraseDialog({required this.initialPhrase});

  @override
  State<_WakePhraseDialog> createState() => _WakePhraseDialogState();
}

class _WakePhraseDialogState extends State<_WakePhraseDialog> {
  late final TextEditingController _controller;

  @override
  void initState() {
    super.initState();
    _controller = TextEditingController(text: widget.initialPhrase);
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text("Wake phrase"),
      content: TextField(
        key: const Key("wake_phrase_input"),
        controller: _controller,
        autofocus: true,
        decoration: const InputDecoration(
          labelText: "Phrase",
          hintText: "Ofo, listen",
          helperText: "Leave empty to reset to default.",
        ),
        onSubmitted: (value) => context.pop(value),
      ),
      actions: [
        TextButton(onPressed: () => context.pop(), child: const Text("Cancel")),
        FilledButton(onPressed: () => context.pop(_controller.text), child: const Text("Save")),
      ],
    );
  }
}
