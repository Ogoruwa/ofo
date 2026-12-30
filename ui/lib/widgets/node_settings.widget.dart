import "package:flutter/material.dart";
import "package:flutter/services.dart";

import "package:ofo_ozi/models/node.model.dart";

enum NodeSettingsTab { controller, target }

class NodeModeSelector extends StatelessWidget {
  const NodeModeSelector({
    super.key,
    required this.value,
    required this.onChanged,
    this.enabled = true,
  });

  final NodeMode value;
  final bool enabled;
  final ValueChanged<NodeMode> onChanged;

  static const _modes = [
    (mode: NodeMode.controller, label: "Controller", icon: Icons.north_east_rounded),
    (mode: NodeMode.dual, label: "Dual", icon: Icons.swap_horiz_rounded),
    (mode: NodeMode.target, label: "Target", icon: Icons.south_west_rounded),
  ];

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final index = _modes.indexWhere((m) => m.mode == value).clamp(0, 2);

    return Opacity(
      opacity: enabled ? 1.0 : 0.55,
      child: Container(
        height: 54,
        padding: const EdgeInsets.all(4),
        decoration: BoxDecoration(
          color: scheme.surfaceContainerHighest,
          borderRadius: BorderRadius.circular(14),
          border: Border.all(color: scheme.outlineVariant),
        ),
        child: Stack(
          children: [
            AnimatedAlign(
              alignment: Alignment(index - 1.0, 0),
              duration: const Duration(milliseconds: 200),
              curve: Curves.easeOutCubic,
              child: FractionallySizedBox(
                widthFactor: 1 / 3,
                heightFactor: 1,
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    color: scheme.primary,
                    borderRadius: BorderRadius.circular(10),
                  ),
                ),
              ),
            ),
            Row(
              children: [
                for (final item in _modes)
                  Expanded(
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onTap: !enabled || item.mode == value
                          ? null
                          : () {
                              HapticFeedback.selectionClick();
                              onChanged(item.mode);
                            },
                      child: Column(
                        mainAxisAlignment: MainAxisAlignment.center,
                        children: [
                          Icon(
                            item.icon,
                            size: 18,
                            color: item.mode == value ? scheme.onPrimary : scheme.onSurfaceVariant,
                          ),
                          const SizedBox(height: 2),
                          Text(
                            item.label,
                            style: theme.textTheme.labelMedium?.copyWith(
                              color: item.mode == value
                                  ? scheme.onPrimary
                                  : scheme.onSurfaceVariant,
                              fontWeight: item.mode == value ? FontWeight.w700 : FontWeight.w500,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

/// Two-tab switcher between Controller and Target settings, gated by active node mode.
class NodeSettingsTabBar extends StatelessWidget {
  const NodeSettingsTabBar({
    super.key,
    required this.selected,
    required this.controllerEnabled,
    required this.targetEnabled,
    required this.onChanged,
  });

  final NodeSettingsTab selected;
  final bool controllerEnabled;
  final bool targetEnabled;
  final ValueChanged<NodeSettingsTab> onChanged;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;

    return Container(
      decoration: BoxDecoration(
        border: Border(bottom: BorderSide(color: scheme.outlineVariant)),
      ),
      child: Row(
        children: [
          Expanded(
            child: _SettingsTabButton(
              label: "Controller",
              icon: Icons.north_east_rounded,
              selected: selected == NodeSettingsTab.controller,
              enabled: controllerEnabled,
              onTap: () => onChanged(NodeSettingsTab.controller),
            ),
          ),
          Expanded(
            child: _SettingsTabButton(
              label: "Target",
              icon: Icons.south_west_rounded,
              selected: selected == NodeSettingsTab.target,
              enabled: targetEnabled,
              onTap: () => onChanged(NodeSettingsTab.target),
            ),
          ),
        ],
      ),
    );
  }
}

class _SettingsTabButton extends StatelessWidget {
  const _SettingsTabButton({
    required this.label,
    required this.icon,
    required this.selected,
    required this.enabled,
    required this.onTap,
  });

  final String label;
  final IconData icon;
  final bool selected;
  final bool enabled;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final fg = !enabled
        ? scheme.onSurfaceVariant.withValues(alpha: 0.4)
        : selected
        ? scheme.primary
        : scheme.onSurfaceVariant;

    return InkWell(
      onTap: enabled && !selected ? onTap : null,
      child: Container(
        padding: const EdgeInsets.symmetric(vertical: 12),
        decoration: BoxDecoration(
          border: Border(
            bottom: BorderSide(
              color: selected && enabled ? scheme.primary : Colors.transparent,
              width: 2.5,
            ),
          ),
        ),
        child: Row(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            Icon(icon, size: 16, color: fg),
            const SizedBox(width: 6),
            Text(
              label,
              style: theme.textTheme.labelLarge?.copyWith(
                color: fg,
                fontWeight: selected && enabled ? FontWeight.w700 : FontWeight.w500,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Settings that apply when the node can send commands (`controller` or `dual`).
class ControllerSettingsSection extends StatelessWidget {
  const ControllerSettingsSection({
    super.key,
    required this.wakeWordEnabled,
    required this.modelsConfigured,
    required this.onWakeWordChanged,
    this.enabled = true,
    this.children = const [],
  });

  final bool wakeWordEnabled;
  final bool modelsConfigured;
  final ValueChanged<bool> onWakeWordChanged;
  final bool enabled;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    return _SettingsCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(
                modelsConfigured ? Icons.graphic_eq_rounded : Icons.mic_off_outlined,
                size: 18,
                color: modelsConfigured ? scheme.primary : scheme.onSurfaceVariant,
              ),
              const SizedBox(width: 10),
              Expanded(child: Text("On-device voice models", style: theme.textTheme.bodyMedium)),
              Text(
                modelsConfigured ? "Ready" : "Not configured",
                style: theme.textTheme.labelMedium?.copyWith(
                  color: modelsConfigured ? scheme.primary : scheme.onSurfaceVariant,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ],
          ),
          Divider(height: 24, color: scheme.outlineVariant.withValues(alpha: 0.6)),
          SwitchListTile(
            key: const Key("wake_word_switch"),
            contentPadding: EdgeInsets.zero,
            title: const Text("Wake word (KWS)"),
            subtitle: const Text(
              "Opt-in hands-free trigger. Keeps listening in the background, uses more battery, and keeps the OS microphone indicator on.",
            ),
            value: wakeWordEnabled,
            onChanged: enabled ? onWakeWordChanged : null,
          ),
          if (children.isNotEmpty) ...[
            Divider(height: 16, color: scheme.outlineVariant.withValues(alpha: 0.6)),
            ...children,
          ],
        ],
      ),
    );
  }
}

/// Settings that apply when the node accepts incoming control (`target` or `dual`).
class TargetSettingsSection extends StatelessWidget {
  const TargetSettingsSection({super.key, this.children = const []});

  /// Additional target-specific tiles (e.g. discoverability, active profile, approval policy).
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    return _SettingsCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(Icons.shield_outlined, size: 18, color: scheme.primary),
              const SizedBox(width: 10),
              Expanded(
                child: Text(
                  "Incoming remote control",
                  style: theme.textTheme.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                ),
              ),
              Text(
                "Active",
                style: theme.textTheme.labelMedium?.copyWith(
                  color: scheme.primary,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ],
          ),
          const SizedBox(height: 8),
          Text(
            "This node accepts commands from paired Controllers according to its configured authority profile and audit ledger.",
            style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant, height: 1.4),
          ),
          if (children.isNotEmpty) ...[
            Divider(height: 24, color: scheme.outlineVariant.withValues(alpha: 0.6)),
            ...children,
          ],
        ],
      ),
    );
  }
}

class _SettingsCard extends StatelessWidget {
  const _SettingsCard({required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Material(
      color: scheme.surface,
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(16),
        side: BorderSide(color: scheme.outlineVariant),
      ),
      clipBehavior: Clip.antiAlias,
      child: SizedBox(
        width: double.infinity,
        child: Padding(padding: const EdgeInsets.all(16), child: child),
      ),
    );
  }
}
