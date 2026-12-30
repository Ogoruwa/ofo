import "package:flutter/material.dart";

import "package:ofo_ozi/theme/theme.dart";

enum AppFeedbackKind {
  success(label: "Done", icon: Icons.check_circle_outline_rounded),
  info(label: "Info", icon: Icons.info_outline_rounded),
  problem(label: "Problem", icon: Icons.warning_amber_rounded),
  wait(label: "Please wait", icon: Icons.timer_outlined),
  critical(label: "Alert", icon: Icons.dangerous_outlined);

  const AppFeedbackKind({required this.label, required this.icon});

  final String label;
  final IconData icon;

  /// Crimson (`error`) is reserved for Kill, revocations and audit alerts.
  Color accent(ColorScheme scheme) => switch (this) {
    success || wait => scheme.primary,
    info => scheme.onSurfaceVariant,
    problem => scheme.onSurface,
    critical => scheme.error,
  };
}

/// Icon, text label and message. Colour is never the only signal.
class AppFeedbackContent extends StatelessWidget {
  const AppFeedbackContent({super.key, required this.kind, required this.message});

  final AppFeedbackKind kind;
  final String message;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final accent = kind.accent(theme.colorScheme);

    return MergeSemantics(
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          ExcludeSemantics(child: Icon(kind.icon, color: accent, size: 22)),
          const SizedBox(width: AppThemeSpacing.sm),
          Expanded(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(kind.label, style: theme.textTheme.labelLarge?.copyWith(color: accent)),
                const SizedBox(height: AppThemeSpacing.xxs),
                Text(
                  message,
                  style: theme.textTheme.bodyMedium?.copyWith(color: theme.colorScheme.onSurface),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
