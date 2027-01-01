import "dart:io";

import "package:file_selector/file_selector.dart";
import "package:flutter/material.dart";
import "package:flutter/services.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";
import "package:flutter/foundation.dart";
import "package:go_router/go_router.dart";
import "package:path_provider/path_provider.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/platform/local_auth.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";
import "package:ofo_ozi/utilities/app_feedback.dart";
import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/utilities/voice_pack_zip.dart";
import "package:ofo_ozi/widgets/advanced_settings.widget.dart";

class AdvancedSettingsRoute extends ConsumerStatefulWidget {
  const AdvancedSettingsRoute({super.key});

  @override
  ConsumerState<AdvancedSettingsRoute> createState() => _AdvancedSettingsRouteState();
}

class _AdvancedSettingsRouteState extends ConsumerState<AdvancedSettingsRoute> {
  final TextEditingController _modelsRootController = TextEditingController();
  bool _prefilled = false;
  bool _saving = false;
  String? _statusMessage;
  bool _isError = false;
  List<SettingDto> _nodeSettings = const [];
  final Map<String, double> _pendingSettingValues = {};
  bool _loadingSettings = false;
  String? _settingsError;

  @override
  void initState() {
    super.initState();
    _prefillModelsRoot();
    _loadNodeSettings();
  }

  Future<void> _loadNodeSettings() async {
    if (!ref.read(nodeStatusProvider).running) return;
    setState(() {
      _loadingSettings = true;
      _settingsError = null;
    });
    try {
      final settings = await ref.read(ofoBridgeProvider).getSettings();
      if (!mounted) return;
      setState(() {
        _nodeSettings = settings;
        _pendingSettingValues.clear();
      });
    } catch (error, stack) {
      AppLogger.error("advanced_settings.load_settings", error, stack);
      if (!mounted) return;
      setState(() => _settingsError = "Could not load node limits: $error");
    } finally {
      if (mounted) setState(() => _loadingSettings = false);
    }
  }

  Future<void> _saveNodeSetting(String name, int value) async {
    final bridge = ref.read(ofoBridgeProvider);
    try {
      final updated = await LocalAuthPlatform.runWithUnlock(
        bridge,
        () => bridge.setSetting(name: name, value: value),
      );
      if (!mounted) return;
      setState(() {
        _nodeSettings = updated;
        _pendingSettingValues.remove(name);
      });
    } catch (error) {
      if (!mounted) return;
      setState(() => _pendingSettingValues.remove(name));
      if (!LocalAuthPlatform.needsUnlock(error)) {
        AppFeedback.showError(context, "Could not update $name: $error");
      }
    }
  }

  String _settingLabel(String name) {
    return switch (name) {
      "max_sessions_per_controller" => "Max sessions per controller",
      "session_idle_timeout_ms" => "Session idle timeout",
      "keepalive_interval_ms" => "Keepalive interval",
      "kill_ack_timeout_ms" => "Kill acknowledgement timeout",
      "peer_probe_interval_secs" => "Peer probe interval",
      "voice_num_threads" => "Voice model threads (applies on reload)",
      "require_auth_for_local_halt" => "Require local authentication for Halt",
      _ => name,
    };
  }

  String _formatSettingValue(String name, int value) {
    if (name == "voice_num_threads" && value == 0) {
      return "Auto";
    }
    if (name.endsWith("_ms")) {
      return value >= 1000 && value % 1000 == 0 ? "${value ~/ 1000} s" : "$value ms";
    }
    if (name.endsWith("_secs")) {
      return "$value s";
    }
    return "$value";
  }

  List<SettingDto> get _orderedNodeSettings {
    final bools = <SettingDto>[];
    final others = <SettingDto>[];
    for (final s in _nodeSettings) {
      if (s.min == 0 && s.max == 1) {
        bools.add(s);
      } else {
        others.add(s);
      }
    }
    return [...bools, ...others];
  }

  Future<void> _resetNodeSettingsToDefaults() async {
    for (final setting in _nodeSettings) {
      if (setting.value != setting.defaultValue) {
        setState(() => _pendingSettingValues[setting.name] = setting.defaultValue.toDouble());
        await _saveNodeSetting(setting.name, setting.defaultValue);
      }
    }
  }

  int _settingDivisions(SettingDto setting) {
    final span = setting.max - setting.min;
    if (span <= 0) return 1;
    if (setting.name.endsWith("_ms")) {
      if (span >= 10000) return (span ~/ 5000).clamp(1, 100);
      return (span ~/ 250).clamp(1, 100);
    }
    return span.clamp(1, 100);
  }

  Future<void> _prefillModelsRoot() async {
    try {
      final settings = await ref.read(UserConfigProviders.node.future);
      if (!mounted || _prefilled || _modelsRootController.text.isNotEmpty) return;
      _prefilled = true;
      _modelsRootController.text = settings.voiceModelsDirectory;
    } catch (error, stack) {
      AppLogger.error("advanced_settings.prefill", error, stack);
      // Leave empty if settings cannot be loaded yet.
    }
  }

  @override
  void dispose() {
    _modelsRootController.dispose();
    super.dispose();
  }

  static const _systemChannel = MethodChannel("org.ofo.ofo_ozi/system");

  Future<void> _pickVoicePackZip() async {
    try {
      String? picked;
      if (!kIsWeb && Platform.isAndroid) {
        // Stream via MainActivity.kt instead of file_selector_android, which buffers the
        // entire ZIP (~168 MB) into a Java ByteArrayOutputStream and OOM-crashes on Android.
        picked = await _systemChannel.invokeMethod<String>("pickVoicePack");
      } else {
        const zipGroup = XTypeGroup(label: "ZIP files", extensions: <String>["zip"]);
        final file = await openFile(acceptedTypeGroups: const <XTypeGroup>[zipGroup]);
        picked = file?.path;
      }
      if (!mounted || picked == null || picked.trim().isEmpty) return;
      final trimmed = picked.trim();
      _modelsRootController.text = trimmed;
      setState(() {
        _statusMessage = "Selected $trimmed. Tap Verify & Load to import.";
        _isError = false;
      });
    } catch (error, stack) {
      AppLogger.error("advanced_settings.pick_voice_pack", error, stack);
      if (!mounted) return;
      setState(() {
        _statusMessage = "Could not open file picker: $error";
        _isError = true;
      });
    }
  }

  Future<void> _applyModelsRoot() async {
    final path = _modelsRootController.text.trim();
    if (path.isEmpty) {
      setState(() {
        _statusMessage = "Enter a local directory containing the verified voice model pack.";
        _isError = true;
      });
      return;
    }

    setState(() {
      _saving = true;
      _statusMessage = null;
      _isError = false;
    });

    try {
      String targetDir = path;
      if (path.toLowerCase().endsWith(".zip")) {
        final zipFile = File(path);
        if (!zipFile.existsSync()) {
          throw FileSystemException("Voice-pack ZIP not found.", path);
        }
        final base = await getApplicationSupportDirectory();
        final stagingDir = Directory("${base.path}${Platform.pathSeparator}voice-models-new");
        final finalDir = Directory("${base.path}${Platform.pathSeparator}voice-models");
        final backupDir = Directory("${base.path}${Platform.pathSeparator}voice-models-old");

        if (stagingDir.existsSync()) {
          await stagingDir.delete(recursive: true);
        }
        final count = await extractVoicePackZip(zipFile: zipFile, destinationDir: stagingDir);

        if (backupDir.existsSync()) {
          await backupDir.delete(recursive: true);
        }
        if (finalDir.existsSync()) {
          await finalDir.rename(backupDir.path);
        }
        await stagingDir.rename(finalDir.path);
        if (backupDir.existsSync()) {
          await backupDir.delete(recursive: true);
        }

        if (!mounted) return;
        setState(() {
          _statusMessage = "Extracted $count files. Verifying BLAKE3 hashes...";
        });
        targetDir = finalDir.path;
      }

      final message = await ref.read(nodeStatusProvider.notifier).configureVoiceModels(targetDir);
      await ref.read(UserConfigProviders.node.notifier).setVoiceModelsDirectory(targetDir);
      if (!mounted) return;
      setState(() {
        _statusMessage = message;
        _isError = false;
      });
    } catch (error, stack) {
      AppLogger.error("advanced_settings.apply_models_root", error, stack);
      if (!mounted) return;
      setState(() {
        _statusMessage = error.toString();
        _isError = true;
      });
    } finally {
      if (mounted) {
        setState(() => _saving = false);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final highlightColor = scheme.secondary;
    final status = ref.watch(nodeStatusProvider);

    return AppPageScaffold(
      title: "Advanced Settings",
      padding: EdgeInsets.zero,
      leading: context.canPop()
          ? IconButton(
              icon: const Icon(Icons.chevron_left, size: 32),
              onPressed: () => context.pop(),
            )
          : const SizedBox.shrink(),
      body: SafeArea(
        child: SingleChildScrollView(
          padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                "Voice Models",
                style: TextStyle(
                  color: scheme.onSurface.withValues(alpha: 0.7),
                  fontSize: 14,
                  fontWeight: FontWeight.bold,
                  letterSpacing: 1.1,
                ),
              ),
              const SizedBox(height: 12),
              AppSurfaceCard(
                padding: const EdgeInsets.all(16),
                borderRadius: BorderRadius.circular(16),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Icon(
                          status.modelsConfigured
                              ? Icons.verified_outlined
                              : Icons.mic_off_outlined,
                          color: status.modelsConfigured ? highlightColor : scheme.onSurfaceVariant,
                          size: 20,
                        ),
                        const SizedBox(width: 8),
                        Expanded(
                          child: Text(
                            status.modelsConfigured
                                ? "Voice models verified and loaded"
                                : "Voice models not configured",
                            style: theme.textTheme.titleSmall?.copyWith(
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 8),
                    Text(
                      status.controllerRole
                          ? "Enter the local directory holding stt-zipformer-en-2023-06-26 or a .zip bundle path. "
                                "Files are verified against pinned BLAKE3 digests before loading."
                          : "Voice models are disabled on target-only devices.",
                      style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                    ),
                    if (status.controllerRole) ...[
                      const SizedBox(height: 12),
                      TextField(
                        key: const Key("models_root_field"),
                        controller: _modelsRootController,
                        enabled: !_saving,
                        decoration: const InputDecoration(
                          labelText: "Models directory or .zip bundle path",
                          hintText: "/path/to/ofo-voice-pack.zip or models/extracted",
                          border: OutlineInputBorder(),
                        ),
                      ),
                      const SizedBox(height: 12),
                      Wrap(
                        alignment: WrapAlignment.end,
                        spacing: 8,
                        runSpacing: 8,
                        children: [
                          OutlinedButton.icon(
                            key: const Key("models_root_browse_button"),
                            onPressed: _saving ? null : _pickVoicePackZip,
                            icon: const Icon(Icons.folder_open_outlined),
                            label: const Text("Browse ZIP"),
                          ),
                          FilledButton.icon(
                            key: const Key("models_root_apply_button"),
                            onPressed: _saving ? null : _applyModelsRoot,
                            icon: _saving
                                ? const SizedBox(
                                    width: 16,
                                    height: 16,
                                    child: CircularProgressIndicator(strokeWidth: 2),
                                  )
                                : const Icon(Icons.check_circle_outline),
                            label: Text(_saving ? "Verifying..." : "Verify & Load"),
                          ),
                        ],
                      ),
                    ],

                    if (_statusMessage != null) ...[
                      const SizedBox(height: 12),
                      Row(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Icon(
                            _isError ? Icons.info_outline : Icons.check_circle_outline,
                            size: 18,
                            color: _isError ? scheme.secondary : highlightColor,
                          ),
                          const SizedBox(width: 8),
                          Expanded(
                            child: Text(
                              _statusMessage!,
                              style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurface),
                            ),
                          ),
                        ],
                      ),
                    ],
                  ],
                ),
              ),
              const SizedBox(height: 32),
              Text(
                "Node Limits",
                style: TextStyle(
                  color: scheme.onSurface.withValues(alpha: 0.7),
                  fontSize: 14,
                  fontWeight: FontWeight.bold,
                  letterSpacing: 1.1,
                ),
              ),
              const SizedBox(height: 12),
              AppSurfaceCard(
                key: const Key("advanced_node_limits_card"),
                padding: const EdgeInsets.all(16),
                borderRadius: BorderRadius.circular(16),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Expanded(
                          child: Text(
                            "Resource and timing limits saved locally on this node. Security TTLs and rate limits cannot be edited here.",
                            style: theme.textTheme.bodySmall?.copyWith(
                              color: scheme.onSurfaceVariant,
                            ),
                          ),
                        ),
                        IconButton(
                          key: const Key("reset_node_limits_button"),
                          tooltip: "Reset to defaults",
                          visualDensity: VisualDensity.compact,
                          icon: const Icon(Icons.restart_alt_rounded, size: 20),
                          onPressed:
                              status.running &&
                                  !_loadingSettings &&
                                  _nodeSettings.any((s) => s.value != s.defaultValue)
                              ? _resetNodeSettingsToDefaults
                              : null,
                        ),
                      ],
                    ),
                    AnimatedSize(
                      duration: const Duration(milliseconds: 180),
                      curve: Curves.easeOutCubic,
                      alignment: Alignment.topCenter,
                      child: ConstrainedBox(
                        constraints: const BoxConstraints(minHeight: 520),
                        child: !status.running
                            ? Padding(
                                padding: const EdgeInsets.only(top: 16),
                                child: Text(
                                  "Start the node to adjust session and timeout limits.",
                                  style: theme.textTheme.bodySmall?.copyWith(
                                    color: scheme.onSurfaceVariant,
                                  ),
                                ),
                              )
                            : _loadingSettings
                            ? const SizedBox(
                                height: 520,
                                child: Center(child: CircularProgressIndicator(strokeWidth: 2)),
                              )
                            : _settingsError != null
                            ? Padding(
                                padding: const EdgeInsets.only(top: 16),
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    Text(
                                      _settingsError!,
                                      style: theme.textTheme.bodySmall?.copyWith(
                                        color: scheme.onSurface,
                                      ),
                                    ),
                                    const SizedBox(height: 8),
                                    OutlinedButton(
                                      onPressed: _loadNodeSettings,
                                      child: const Text("Retry"),
                                    ),
                                  ],
                                ),
                              )
                            : Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  for (final setting in _orderedNodeSettings) ...[
                              const SizedBox(height: 16),
                              if (setting.min == 0 && setting.max == 1)
                                SwitchListTile(
                                  key: Key("setting_switch_${setting.name}"),
                                  contentPadding: EdgeInsets.zero,
                                  title: Text(
                                    _settingLabel(setting.name),
                                    style: theme.textTheme.bodyMedium?.copyWith(
                                      fontWeight: FontWeight.w500,
                                    ),
                                  ),
                                  value:
                                      (_pendingSettingValues[setting.name] ??
                                              setting.value.toDouble())
                                          .round() !=
                                      0,
                                  onChanged: (enabled) {
                                    final next = enabled ? 1.0 : 0.0;
                                    setState(() => _pendingSettingValues[setting.name] = next);
                                    _saveNodeSetting(setting.name, enabled ? 1 : 0);
                                  },
                                )
                              else ...[
                                Row(
                                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                                  children: [
                                    Expanded(
                                      child: Text(
                                        _settingLabel(setting.name),
                                        style: theme.textTheme.bodyMedium?.copyWith(
                                          fontWeight: FontWeight.w500,
                                        ),
                                      ),
                                    ),
                                    Text(
                                      _formatSettingValue(
                                        setting.name,
                                        (_pendingSettingValues[setting.name] ??
                                                setting.value.toDouble())
                                            .round(),
                                      ),
                                      style: theme.textTheme.bodySmall?.copyWith(
                                        color: scheme.onSurfaceVariant,
                                        fontFeatures: const [FontFeature.tabularFigures()],
                                      ),
                                    ),
                                  ],
                                ),
                                Slider(
                                  key: Key("setting_slider_${setting.name}"),
                                  value:
                                      (_pendingSettingValues[setting.name] ??
                                              setting.value.toDouble())
                                          .clamp(setting.min.toDouble(), setting.max.toDouble()),
                                  min: setting.min.toDouble(),
                                  max: setting.max.toDouble(),
                                  divisions: _settingDivisions(setting),
                                  onChanged: (next) {
                                    setState(() => _pendingSettingValues[setting.name] = next);
                                  },
                                  onChangeEnd: (next) =>
                                      _saveNodeSetting(setting.name, next.round()),
                                  ),
                                ],
                              ],
                            ],
                          ),
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 32),
              if (kDebugMode) ...[
                Text(
                  "Debug Mode Tools",
                  style: TextStyle(
                    color: scheme.onSurface.withValues(alpha: 0.6),
                    fontSize: 14,
                    fontWeight: FontWeight.bold,
                    letterSpacing: 1.1,
                  ),
                ),
                const SizedBox(height: 12),
                AdvancedActionCard(
                  icon: Icons.bolt,
                  title: "Force Crash",
                  subtitle: "Test crash handling",
                  highlightColor: highlightColor,
                  onTap: () => throw Exception("Test Crash for Firebase"),
                ),
                const SizedBox(height: 32),
              ],
            ],
          ),
        ),
      ),
    );
  }
}
