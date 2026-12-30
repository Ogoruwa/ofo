import "package:flutter/material.dart";
import "package:go_router/go_router.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/routes.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";
import "package:ofo_ozi/widgets/settings.widget.dart";
import "package:ofo_ozi/providers/package_info.provider.dart";

class SettingsRoute extends ConsumerWidget {
  const SettingsRoute({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final highlightColor = scheme.primary;
    final cardColor = scheme.surface;
    final packageInfo = ref.watch(packageInfoProvider);

    return AppPageScaffold(
      title: "Settings",
      padding: EdgeInsets.zero,
      leading: context.canPop()
          ? IconButton(
              icon: const Icon(Icons.arrow_back_rounded),
              tooltip: "Back",
              onPressed: () => context.pop(),
            )
          : const SizedBox.shrink(),
      body: SafeArea(
        bottom: false,
        child: ListView(
          padding: const EdgeInsets.only(top: 12, bottom: 40),
          children: [
            const _SettingsSectionHeader("Node & Security"),
            SettingsMenuCard(
              icon: Icons.hub_outlined,
              title: "Node",
              subtitle: "Mode, wake word, discoverability, and listener.",
              cardColor: cardColor,
              highlightColor: highlightColor,
              onTap: () => context.pushNamed(AppRoutes.nodeSettings.name),
            ),
            SettingsMenuCard(
              icon: Icons.shield_outlined,
              title: "Security",
              subtitle: "Protect this Device and its local data.",
              cardColor: cardColor,
              highlightColor: highlightColor,
              onTap: () => context.pushNamed(AppRoutes.security.name),
            ),

            const _SettingsSectionHeader("Preferences"),
            SettingsMenuCard(
              icon: Icons.palette_outlined,
              title: "Display",
              subtitle: "Theme, typography, and motion.",
              cardColor: cardColor,
              highlightColor: highlightColor,
              onTap: () => context.pushNamed(AppRoutes.displaySettings.name),
            ),
            SettingsMenuCard(
              icon: Icons.notifications_none_outlined,
              title: "Notifications",
              subtitle: "Notification preferences.",
              cardColor: cardColor,
              highlightColor: highlightColor,
              onTap: () => context.pushNamed(AppRoutes.notificationSettings.name),
            ),

            const _SettingsSectionHeader("System"),
            SettingsMenuCard(
              icon: Icons.analytics_outlined,
              title: "Diagnostics",
              subtitle: "App health and crash reports.",
              cardColor: cardColor,
              highlightColor: highlightColor,
              onTap: () => context.pushNamed(AppRoutes.diagnostics.name),
            ),
            SettingsMenuCard(
              icon: Icons.storage_outlined,
              title: "Storage",
              subtitle: "Manage app data and cache.",
              cardColor: cardColor,
              highlightColor: highlightColor,
              onTap: () => context.pushNamed(AppRoutes.storage.name),
            ),
            SettingsMenuCard(
              icon: Icons.developer_mode,
              title: "Advanced Settings",
              subtitle: "Voice models and advanced configuration.",
              cardColor: cardColor,
              highlightColor: highlightColor,
              onTap: () => context.pushNamed(AppRoutes.advancedSettings.name),
            ),

            const SizedBox(height: 24),
            Center(
              child: packageInfo.when(
                data: (info) => Text(
                  "Ọfọ Ozi v${info.version} (${info.buildNumber})",
                  style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                ),
                loading: () => const SizedBox.shrink(),
                error: (_, _) => const SizedBox.shrink(),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _SettingsSectionHeader extends StatelessWidget {
  const _SettingsSectionHeader(this.title);

  final String title;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    return Padding(
      padding: const EdgeInsets.fromLTRB(20, 16, 20, 6),
      child: Text(
        title.toUpperCase(),
        style: theme.textTheme.labelSmall?.copyWith(
          color: scheme.onSurfaceVariant,
          fontWeight: FontWeight.w600,
          letterSpacing: 1.0,
        ),
      ),
    );
  }
}
