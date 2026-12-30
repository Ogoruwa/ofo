/// Type of pinned Quick Action.
///
/// Mirrors Ọfọ's canonical invariants:
/// - `command`: one Capability on one Target.
/// - `plan`: ordered sequential steps aimed at a **single** Target.
/// - `batch`: a **single** Command fanned out to a group of Targets.
enum QuickActionKind {
  command("Command"),
  plan("Plan"),
  batch("Batch");

  final String label;
  const QuickActionKind(this.label);
}

/// Named group of paired Target peer node IDs for `batch` Quick Actions.
class QuickActionGroup {
  final String id;
  final String name;
  final List<String> peerIds;

  const QuickActionGroup({required this.id, required this.name, required this.peerIds});
}

/// Pinned one-tap UI tile routed strictly through Target policy, confirmation/OTP, and `audit.db`.
class QuickAction {
  final String id;
  final String label;
  final String commandText;
  final QuickActionKind kind;
  final String targetLabel;
  final int tier;

  const QuickAction({
    required this.id,
    required this.label,
    required this.commandText,
    this.kind = QuickActionKind.command,
    this.targetLabel = "",
    this.tier = 0,
  });

  QuickAction copyWith({
    String? id,
    String? label,
    String? commandText,
    QuickActionKind? kind,
    String? targetLabel,
    int? tier,
  }) {
    return QuickAction(
      id: id ?? this.id,
      label: label ?? this.label,
      commandText: commandText ?? this.commandText,
      kind: kind ?? this.kind,
      targetLabel: targetLabel ?? this.targetLabel,
      tier: tier ?? this.tier,
    );
  }
}
