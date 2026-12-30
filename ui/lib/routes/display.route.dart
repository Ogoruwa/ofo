import "package:flutter/material.dart";
import "package:go_router/go_router.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/utilities/theme.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";
import "package:ofo_ozi/widgets/app_subtitle.widget.dart";
import "package:ofo_ozi/models/userconfig.model.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";

class DisplaySettingsRoute extends ConsumerWidget {
  const DisplaySettingsRoute({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final appearance = ref.watch(UserConfigProviders.appearance).value;
    final themeMode = appearance?.themeMode ?? ThemeMode.dark;
    final themeGroup = appearance?.themeGroup ?? AppThemeGroup.defaultGroup;
    final fontScale = appearance?.fontScale ?? AppFontScale.medium;
    final reduceMotion = appearance?.reduceMotion ?? false;
    final removeSubtitles = appearance?.removeSubtitles ?? false;
    final highlightColor = getHighlightColor(context);

    return AppPageScaffold(
      title: "Display",
      padding: EdgeInsets.zero,
      leading: context.canPop()
          ? IconButton(
              icon: const Icon(Icons.chevron_left, size: 32),
              onPressed: () => context.pop(),
            )
          : const SizedBox.shrink(),
      body: SingleChildScrollView(
        padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            _buildSectionTitle(context, "Theme"),
            Card(
              margin: EdgeInsets.zero,
              elevation: 0,
              shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
              child: Column(
                children: [
                  _ThemeOptionTile(
                    title: "System Default",
                    icon: Icons.brightness_auto,
                    isSelected: themeMode == ThemeMode.system,
                    onTap: () => ref
                        .read(UserConfigProviders.appearance.notifier)
                        .setThemeMode(ThemeMode.system),
                    highlightColor: highlightColor,
                  ),
                  _ThemeOptionTile(
                    title: "Light Mode",
                    icon: Icons.light_mode,
                    isSelected: themeMode == ThemeMode.light,
                    onTap: () => ref
                        .read(UserConfigProviders.appearance.notifier)
                        .setThemeMode(ThemeMode.light),
                    highlightColor: highlightColor,
                  ),
                  _ThemeOptionTile(
                    title: "Dark Mode",
                    icon: Icons.dark_mode,
                    isSelected: themeMode == ThemeMode.dark,
                    onTap: () => ref
                        .read(UserConfigProviders.appearance.notifier)
                        .setThemeMode(ThemeMode.dark),
                    highlightColor: highlightColor,
                  ),
                ],
              ),
            ),
            const SizedBox(height: 24),
            _buildSectionTitle(context, "Theme Colors"),
            Card(
              margin: EdgeInsets.zero,
              elevation: 0,
              shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
              child: Column(
                children: AppThemeGroup.values.map((group) {
                  return ListTile(
                    contentPadding: const EdgeInsets.symmetric(horizontal: 24, vertical: 4),
                    onTap: () =>
                        ref.read(UserConfigProviders.appearance.notifier).setThemeGroup(group),
                    leading: Icon(
                      Icons.palette_outlined,
                      color: themeGroup == group ? highlightColor : null,
                    ),
                    title: Text(
                      group.label,
                      style: TextStyle(fontWeight: themeGroup == group ? FontWeight.bold : null),
                    ),
                    trailing: themeGroup == group
                        ? Icon(Icons.check_circle, color: highlightColor)
                        : const Icon(Icons.circle_outlined),
                  );
                }).toList(),
              ),
            ),
            const SizedBox(height: 24),
            _buildSectionTitle(context, "Text Size"),
            Card(
              margin: EdgeInsets.zero,
              elevation: 0,
              shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
              child: Column(
                children: AppFontScale.values.map((scale) {
                  return _TextSizeOptionTile(
                    fontScale: scale,
                    isSelected: fontScale == scale,
                    onTap: () =>
                        ref.read(UserConfigProviders.appearance.notifier).setFontScale(scale),
                    highlightColor: highlightColor,
                  );
                }).toList(),
              ),
            ),
            const SizedBox(height: 24),
            _buildSectionTitle(context, "Accessibility"),
            Card(
              margin: EdgeInsets.zero,
              elevation: 0,
              shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
              child: Column(
                children: [
                  SwitchListTile.adaptive(
                    contentPadding: const EdgeInsets.symmetric(horizontal: 20, vertical: 8),
                    activeThumbColor: highlightColor,
                    title: const Text(
                      "Reduce Motion",
                      style: TextStyle(fontWeight: FontWeight.bold),
                    ),
                    subtitle: AppSubtitle.of(
                      ref,
                      Text(
                        "Minimize screen animations and transitions",
                        style: TextStyle(
                          color: Theme.of(context).colorScheme.onSurface.withValues(alpha: 0.6),
                          fontSize: 13,
                        ),
                      ),
                    ),
                    value: reduceMotion,
                    onChanged: (value) {
                      ref.read(UserConfigProviders.appearance.notifier).setReduceMotion(value);
                    },
                  ),
                  const Divider(height: 1),
                  SwitchListTile.adaptive(
                    contentPadding: const EdgeInsets.symmetric(horizontal: 20, vertical: 8),
                    activeThumbColor: highlightColor,
                    title: const Text(
                      "Remove Subtitles",
                      style: TextStyle(fontWeight: FontWeight.bold),
                    ),
                    subtitle: AppSubtitle.of(
                      ref,
                      Text(
                        "Hide labels under icons and secondary titles",
                        style: TextStyle(
                          color: Theme.of(context).colorScheme.onSurface.withValues(alpha: 0.6),
                          fontSize: 13,
                        ),
                      ),
                    ),
                    value: removeSubtitles,
                    onChanged: (value) {
                      ref.read(UserConfigProviders.appearance.notifier).setRemoveSubtitles(value);
                    },
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildSectionTitle(BuildContext context, String title) {
    return Padding(
      padding: const EdgeInsets.only(left: 4, bottom: 12),
      child: Text(
        title,
        style: TextStyle(
          color: Theme.of(context).colorScheme.onSurface.withValues(alpha: 0.6),
          fontSize: 14,
          fontWeight: FontWeight.bold,
          letterSpacing: 1.1,
        ),
      ),
    );
  }
}

class _ThemeOptionTile extends StatelessWidget {
  final String title;
  final IconData icon;
  final bool isSelected;
  final VoidCallback onTap;
  final Color highlightColor;

  const _ThemeOptionTile({
    required this.title,
    required this.icon,
    required this.isSelected,
    required this.onTap,
    required this.highlightColor,
  });

  @override
  Widget build(BuildContext context) {
    return ListTile(
      contentPadding: const EdgeInsets.symmetric(horizontal: 24, vertical: 4),
      onTap: onTap,
      leading: Icon(icon, color: isSelected ? highlightColor : null),
      title: Text(
        title,
        style: TextStyle(fontWeight: isSelected ? FontWeight.bold : FontWeight.normal),
      ),
      trailing: isSelected
          ? Icon(Icons.check_circle, color: highlightColor)
          : const Icon(Icons.circle_outlined),
    );
  }
}

class _TextSizeOptionTile extends StatelessWidget {
  final AppFontScale fontScale;
  final bool isSelected;
  final VoidCallback onTap;
  final Color highlightColor;

  const _TextSizeOptionTile({
    required this.fontScale,
    required this.isSelected,
    required this.onTap,
    required this.highlightColor,
  });

  @override
  Widget build(BuildContext context) {
    return ListTile(
      contentPadding: const EdgeInsets.symmetric(horizontal: 24, vertical: 4),
      onTap: onTap,
      title: Text(
        fontScale.label,
        style: TextStyle(
          fontWeight: isSelected ? FontWeight.bold : FontWeight.normal,
          fontSize: fontScale == AppFontScale.small
              ? 14
              : (fontScale == AppFontScale.large ? 18 : 16),
        ),
      ),
      trailing: isSelected
          ? Icon(Icons.check_circle, color: highlightColor)
          : const Icon(Icons.circle_outlined),
    );
  }
}
