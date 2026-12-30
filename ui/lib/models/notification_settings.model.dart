enum NotificationEventType {
  newPeer("new_peer", "New Peer"),
  killSwitch("kill", "Kill Switch");

  final String key;
  final String label;
  const NotificationEventType(this.key, this.label);

  static NotificationEventType fromKey(String key) =>
      NotificationEventType.values.firstWhere((e) => e.key == key);
}

class RegistryEntry {
  final bool pushAvailable;
  final bool mandatory;

  const RegistryEntry({required this.pushAvailable, required this.mandatory});
}

class NotificationPreference {
  bool pushEnabled;

  NotificationPreference({required this.pushEnabled});
}

final Map<NotificationEventType, RegistryEntry> notificationRegistry = {
  NotificationEventType.newPeer: const RegistryEntry(pushAvailable: true, mandatory: false),
  NotificationEventType.killSwitch: const RegistryEntry(pushAvailable: true, mandatory: true),
};
