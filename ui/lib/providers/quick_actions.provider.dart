import "dart:convert";

import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/models/quick_action.model.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";

/// Dedicated `InteractionSession` surface ID so Quick Actions never cross-talk
/// with `"home"` or a floating desktop mini-HUD.
const String quickActionsSurfaceId = "quick_actions";
const String _quickActionsPrefsKey = "quick_actions.pinned";
const String _quickActionGroupsPrefsKey = "quick_actions.groups";

class QuickActionGroupsNotifier extends Notifier<List<QuickActionGroup>> {
  bool _dirty = false;

  @override
  List<QuickActionGroup> build() {
    _dirty = false;
    Future.microtask(_loadPersisted);
    return const [];
  }

  Future<void> _loadPersisted() async {
    try {
      final prefs = ref.read(sharedPreferencesProvider);
      final raw = await prefs.getString(_quickActionGroupsPrefsKey);
      if (raw == null || raw.isEmpty || _dirty || !ref.mounted) return;
      final decoded = jsonDecode(raw) as List<dynamic>;
      final loaded = <QuickActionGroup>[];
      for (final item in decoded) {
        if (item is Map<String, dynamic>) {
          final id = item["id"] as String?;
          final name = item["name"] as String?;
          final peers = (item["peerIds"] as List<dynamic>?)?.whereType<String>().toList() ?? [];
          if (id != null && name != null && name.trim().isNotEmpty) {
            loaded.add(QuickActionGroup(id: id, name: name.trim(), peerIds: peers));
          }
        }
      }
      if (!ref.mounted) return;
      state = loaded;
    } catch (error, stack) {
      AppLogger.error("quick_action_groups.load", error, stack);
    }
  }

  Future<void> _persist(List<QuickActionGroup> groups) async {
    try {
      final prefs = ref.read(sharedPreferencesProvider);
      final encoded = jsonEncode([
        for (final g in groups) {"id": g.id, "name": g.name, "peerIds": g.peerIds},
      ]);
      await prefs.setString(_quickActionGroupsPrefsKey, encoded);
    } catch (error, stack) {
      AppLogger.error("quick_action_groups.save", error, stack);
    }
  }

  void save(QuickActionGroup group) {
    final trimmed = group.name.trim();
    if (trimmed.isEmpty) return;
    _dirty = true;
    final normalized = QuickActionGroup(
      id: group.id,
      name: trimmed,
      peerIds: List<String>.unmodifiable(group.peerIds),
    );
    final next = [...state.where((g) => g.id != normalized.id), normalized];
    state = next;
    _persist(next);
  }

  void remove(String id) {
    _dirty = true;
    final next = state.where((g) => g.id != id).toList();
    state = next;
    _persist(next);
  }
}

final quickActionGroupsProvider =
    NotifierProvider<QuickActionGroupsNotifier, List<QuickActionGroup>>(
      QuickActionGroupsNotifier.new,
    );

class QuickActionsNotifier extends Notifier<List<QuickAction>> {
  bool _dirty = false;

  @override
  List<QuickAction> build() {
    _dirty = false;
    Future.microtask(_loadPersisted);
    return const [];
  }

  Future<void> _loadPersisted() async {
    try {
      final prefs = ref.read(sharedPreferencesProvider);
      final raw = await prefs.getString(_quickActionsPrefsKey);
      if (raw == null || raw.isEmpty || _dirty || !ref.mounted) return;
      final decoded = jsonDecode(raw) as List<dynamic>;
      final loaded = <QuickAction>[];
      for (final item in decoded) {
        if (item is Map<String, dynamic>) {
          final id = item["id"] as String?;
          final label = item["label"] as String?;
          final cmd = item["commandText"] as String?;
          final target = item["targetLabel"] as String? ?? "";
          final tier = (item["tier"] as num?)?.toInt() ?? 0;
          final kindName = item["kind"] as String?;
          final kind = QuickActionKind.values.firstWhere(
            (k) => k.name == kindName,
            orElse: () => QuickActionKind.command,
          );
          if (id != null && label != null && cmd != null) {
            loaded.add(
              QuickAction(
                id: id,
                label: label,
                commandText: cmd,
                tier: tier,
                targetLabel: target,
                kind: kind,
              ),
            );
          }
        }
      }
      if (!ref.mounted) return;
      state = loaded;
    } catch (error, stack) {
      AppLogger.error("quick_actions.load", error, stack);
    }
  }

  Future<void> _persist(List<QuickAction> actions) async {
    try {
      final prefs = ref.read(sharedPreferencesProvider);
      final encoded = jsonEncode([
        for (final a in actions)
          {
            "id": a.id,
            "label": a.label,
            "commandText": a.commandText,
            "tier": a.tier,
            "targetLabel": a.targetLabel,
            "kind": a.kind.name,
          },
      ]);
      await prefs.setString(_quickActionsPrefsKey, encoded);
    } catch (error, stack) {
      AppLogger.error("quick_actions.save", error, stack);
    }
  }

  void pin(QuickAction action) {
    final trimmedLabel = action.label.trim();
    final trimmedCmd = action.commandText.trim();
    if (trimmedLabel.isEmpty || trimmedCmd.isEmpty) return;

    final normalized = action.copyWith(
      label: trimmedLabel,
      commandText: trimmedCmd,
      targetLabel: action.targetLabel.trim(),
    );
    _dirty = true;
    final next = [...state.where((item) => item.id != normalized.id), normalized];
    state = next;
    _persist(next);
  }

  void unpin(String id) {
    _dirty = true;
    final next = state.where((item) => item.id != id).toList(growable: false);
    state = next;
    _persist(next);
  }

  void reorder(int oldIndex, int newIndex) {
    if (oldIndex < 0 || oldIndex >= state.length) return;
    if (newIndex < 0 || newIndex > state.length) return;
    _dirty = true;
    final list = [...state];
    final targetIndex = newIndex > oldIndex ? newIndex - 1 : newIndex;
    final item = list.removeAt(oldIndex);
    list.insert(targetIndex, item);
    state = list;
    _persist(list);
  }

  /// Dispatches strictly through the normal `OfoBridge.submitCommandText` path
  /// using the isolated [quickActionsSurfaceId] session.
  ///
  /// Quick Actions never bypass Target policy, confirmation/OTP, or `audit.db`.
  Future<CommandOutcomeDto> run(QuickAction action) async {
    final outcome = await ref
        .read(ofoBridgeProvider)
        .submitCommandText(surfaceId: quickActionsSurfaceId, text: action.commandText);
    ref.read(quickActionOutcomeProvider.notifier).set(outcome);
    return outcome;
  }

  Future<CommandOutcomeDto> replyConfirmation({
    required String challengeId,
    required bool approved,
  }) async {
    final outcome = await ref
        .read(ofoBridgeProvider)
        .replyConfirmation(challengeId: challengeId, approved: approved);
    ref.read(quickActionOutcomeProvider.notifier).set(outcome);
    return outcome;
  }
}

final quickActionsProvider = NotifierProvider<QuickActionsNotifier, List<QuickAction>>(
  QuickActionsNotifier.new,
);

/// Strictly ephemeral in-memory outcome banner for the most recent Quick Action tap.
class QuickActionOutcomeNotifier extends Notifier<CommandOutcomeDto?> {
  @override
  CommandOutcomeDto? build() => null;

  void set(CommandOutcomeDto? outcome) {
    state = outcome;
  }

  void clear() {
    state = null;
  }
}

final quickActionOutcomeProvider = NotifierProvider<QuickActionOutcomeNotifier, CommandOutcomeDto?>(
  QuickActionOutcomeNotifier.new,
);
