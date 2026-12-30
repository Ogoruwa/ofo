import "package:flutter/material.dart";
import "package:go_router/go_router.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/utilities/theme.dart";
import "package:ofo_ozi/utilities/native_logs.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";
import "package:ofo_ozi/widgets/app_subtitle.widget.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";

class DiagnosticsRoute extends ConsumerWidget {
  const DiagnosticsRoute({super.key});

  void _viewLogs(BuildContext context) async {
    showDialog(
      context: context,
      barrierDismissible: false,
      builder: (context) => const Center(child: CircularProgressIndicator.adaptive()),
    );

    final logs = await NativeLogs.fetchLogs();
    if (context.mounted) {
      context.pop(); // Close loader
      showModalBottomSheet(
        context: context,
        isScrollControlled: true,
        useSafeArea: true,
        builder: (context) => Scaffold(
          appBar: AppBar(
            title: const Text("System Logs"),
            actions: [
              IconButton(
                icon: const Icon(Icons.share_outlined),
                onPressed: () => NativeLogs.exportLogs(),
              ),
            ],
          ),
          body: SingleChildScrollView(
            padding: const EdgeInsets.all(16),
            child: SelectableText(
              logs,
              style: const TextStyle(fontFamily: "monospace", fontSize: 12),
            ),
          ),
        ),
      );
    }
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final highlightColor = getHighlightColor(context);

    return AppPageScaffold(
      title: "Diagnostics",
      padding: EdgeInsets.zero,
      leading: context.canPop()
          ? IconButton(
              icon: const Icon(Icons.chevron_left, size: 32),
              onPressed: () => context.pop(),
            )
          : const SizedBox.shrink(),
      body: SingleChildScrollView(
        padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 20),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text("App Health", style: TextStyle(fontSize: 18, fontWeight: FontWeight.bold)),
            const SizedBox(height: 16),
            Consumer(
              builder: (context, ref, child) {
                final crashLogsCollection = ref.watch(
                  UserConfigProviders.metrics.select((v) => v.value?.crashLogsCollection ?? true),
                );
                return _DiagnosticsSwitchCard(
                  icon: Icons.bug_report_outlined,
                  title: "Crash Reports",
                  subtitle: "Help us improve by sharing crash logs automatically",
                  value: crashLogsCollection,
                  highlightColor: highlightColor,
                  onChanged: (value) =>
                      ref.read(UserConfigProviders.metrics.notifier).collectCrashLogs(value),
                );
              },
            ),
            const SizedBox(height: 24),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 12),
              child: AppSubtitle(
                child: Text(
                  "Sharing crash reports helps our team identify and fix issues faster. These reports include technical information about your device and the state of the app when the crash occurred.",
                  style: TextStyle(
                    fontSize: 14,
                    color: Theme.of(context).colorScheme.onSurface.withValues(alpha: 0.6),
                  ),
                ),
              ),
            ),
            const SizedBox(height: 40),
            const Text("Advanced", style: TextStyle(fontSize: 18, fontWeight: FontWeight.bold)),
            const SizedBox(height: 16),
            Card(
              margin: EdgeInsets.zero,
              elevation: 0,
              shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
              child: ListTile(
                onTap: () => _viewLogs(context),
                contentPadding: const EdgeInsets.symmetric(horizontal: 20, vertical: 8),
                leading: Container(
                  padding: const EdgeInsets.all(8),
                  decoration: BoxDecoration(
                    color: highlightColor.withValues(alpha: 0.1),
                    shape: BoxShape.circle,
                  ),
                  child: Icon(Icons.terminal_rounded, color: highlightColor),
                ),
                title: const Text("System Logs", style: TextStyle(fontWeight: FontWeight.bold)),
                subtitle: AppSubtitle(
                  child: Text(
                    "View and export native device logs",
                    style: TextStyle(
                      color: Theme.of(context).colorScheme.onSurface.withValues(alpha: 0.6),
                      fontSize: 13,
                    ),
                  ),
                ),
                trailing: const Icon(Icons.chevron_right),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _DiagnosticsSwitchCard extends ConsumerWidget {
  final IconData icon;
  final String title;
  final String subtitle;
  final bool value;
  final Color highlightColor;
  final ValueChanged<bool> onChanged;

  const _DiagnosticsSwitchCard({
    required this.icon,
    required this.title,
    required this.subtitle,
    required this.value,
    required this.highlightColor,
    required this.onChanged,
  });

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final onSurface = Theme.of(context).colorScheme.onSurface;

    return Card(
      margin: EdgeInsets.zero,
      elevation: 0,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 12),
        child: Row(
          children: [
            Icon(icon, color: highlightColor, size: 28),
            const SizedBox(width: 16),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  Text(title, style: const TextStyle(fontSize: 18, fontWeight: FontWeight.bold)),
                  AppSubtitle(
                    child: Text(
                      subtitle,
                      style: TextStyle(color: onSurface.withValues(alpha: 0.6), fontSize: 14),
                    ),
                  ),
                ],
              ),
            ),
            Switch.adaptive(value: value, onChanged: onChanged, activeTrackColor: highlightColor),
          ],
        ),
      ),
    );
  }
}
