import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:ofo_ozi/models/notification_settings.model.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";
import "package:ofo_ozi/widgets/notification_settings.widget.dart";

class NotificationSettingsRoute extends ConsumerStatefulWidget {
  const NotificationSettingsRoute({super.key});

  @override
  ConsumerState<NotificationSettingsRoute> createState() => _NotificationSettingsRouteState();
}

class _NotificationSettingsRouteState extends ConsumerState<NotificationSettingsRoute> {
  @override
  Widget build(BuildContext context) {
    final notificationsNetwork = [NotificationEventType.newPeer];
    final notificationsSpecial = [NotificationEventType.killSwitch];

    return AppPageScaffold(
      title: "Notification Settings",
      padding: EdgeInsets.zero,
      body: ListView(
        children: [
          _buildSectionHeader("Network"),
          ...notificationsNetwork.map((type) => NotificationTypeSettingsTile(type: type)),
          const Divider(),
          _buildSectionHeader("Special"),
          ...notificationsSpecial.map((type) => NotificationTypeSettingsTile(type: type)),
          const SizedBox(height: 40),
        ],
      ),
    );
  }

  Widget _buildSectionHeader(String title) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 24, 16, 8),
      child: Text(
        title.toUpperCase(),
        style: TextStyle(
          fontSize: 12,
          fontWeight: FontWeight.bold,
          color: Theme.of(context).colorScheme.primary.withValues(alpha: 0.8),
          letterSpacing: 1.2,
        ),
      ),
    );
  }
}
