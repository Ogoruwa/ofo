import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/models/notification_settings.model.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";

class NotificationTypeSettingsTile extends ConsumerWidget {
  final NotificationEventType type;

  const NotificationTypeSettingsTile({super.key, required this.type});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final entry = notificationRegistry[type];
    if (entry == null) return const SizedBox.shrink();
    final settingsAsync = ref.watch(UserConfigProviders.notifications);

    return settingsAsync.when(
      data: (_) {
        final notifier = ref.read(UserConfigProviders.notifications.notifier);
        final pushEnabled = notifier.isEnabled(type);

        return ExpansionTile(
          title: Text(type.label, style: const TextStyle(fontWeight: FontWeight.w600)),
          children: [
            if (entry.pushAvailable)
              SwitchListTile.adaptive(
                title: const Text("Push Notification"),
                subtitle: entry.mandatory
                    ? const Text(
                        "Required when no other channel is available",
                        style: TextStyle(fontSize: 12),
                      )
                    : null,
                value: pushEnabled,
                onChanged: notifier.canToggleOff(type, isPush: true)
                    ? (val) => notifier.updatePreference(type, val, isPush: true)
                    : null,
              ),
            if (entry.mandatory && !pushEnabled)
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
                child: Text(
                  "At least one channel is required for this notification.",
                  style: TextStyle(color: Theme.of(context).colorScheme.error, fontSize: 12),
                ),
              ),
          ],
        );
      },
      loading: () => const ListTile(title: CircularProgressIndicator.adaptive()),
      error: (err, stack) => ListTile(title: Text("Error: $err")),
    );
  }
}
