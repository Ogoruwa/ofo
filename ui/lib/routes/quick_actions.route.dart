import "package:flutter/material.dart";
import "package:go_router/go_router.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/models/quick_action.model.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/providers/peer.provider.dart";
import "package:ofo_ozi/providers/quick_actions.provider.dart";
import "package:ofo_ozi/routes.dart";
import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

class QuickActionsRoute extends ConsumerStatefulWidget {
  const QuickActionsRoute({super.key});

  @override
  ConsumerState<QuickActionsRoute> createState() => _QuickActionsRouteState();
}

class _QuickActionsRouteState extends ConsumerState<QuickActionsRoute> {
  String? _runningId;

  void _recordQuickActionError(String tag, Object error, StackTrace stack) {
    AppLogger.error(tag, error, stack);
    ref
        .read(quickActionOutcomeProvider.notifier)
        .set(
          CommandOutcomeDto(
            status: "error",
            message: error.toString(),
            surfaceId: quickActionsSurfaceId,
            freshUnlockRequired: false,
            otpRequired: false,
            dispatchAttempted: true,
            resultStatus: "error",
            pendingRequestIds: const [],
          ),
        );
  }

  Future<void> _runAction(QuickAction action) async {
    setState(() => _runningId = action.id);
    try {
      await ref.read(quickActionsProvider.notifier).run(action);
    } catch (error, stack) {
      _recordQuickActionError("quick_actions.run", error, stack);
    } finally {
      if (mounted) {
        setState(() => _runningId = null);
      }
    }
  }

  Future<void> _replyConfirmation(String challengeId, bool approved) async {
    try {
      await ref
          .read(quickActionsProvider.notifier)
          .replyConfirmation(challengeId: challengeId, approved: approved);
    } catch (error, stack) {
      _recordQuickActionError("quick_actions.confirm", error, stack);
    }
  }

  Future<void> _showPinSheet({QuickAction? editing}) async {
    final saved = await showModalBottomSheet<QuickAction>(
      context: context,
      isScrollControlled: true,
      builder: (_) => _PinQuickActionSheet(editing: editing),
    );

    if (saved != null && mounted) {
      ref.read(quickActionsProvider.notifier).pin(saved);
    }
  }

  Future<void> _executeAndGoHome(QuickAction action) async {
    setState(() => _runningId = action.id);
    try {
      await ref.read(quickActionsProvider.notifier).run(action);
      if (mounted) {
        context.goNamed(AppRoutes.home.name);
      }
    } catch (error, stack) {
      _recordQuickActionError("quick_actions.execute_home", error, stack);
    } finally {
      if (mounted) {
        setState(() => _runningId = null);
      }
    }
  }

  Future<void> _showGroupsSheet() async {
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (_) => const _GroupsSheet(),
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final status = ref.watch(nodeStatusProvider);
    final actions = ref.watch(quickActionsProvider);
    final outcome = ref.watch(quickActionOutcomeProvider);

    if (!status.controllerRole) {
      return AppPageScaffold(
        title: "Quick Actions",
        body: Center(
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(Icons.block_outlined, size: 36, color: scheme.onSurfaceVariant),
                const SizedBox(height: 12),
                Text(
                  "Quick Actions require Controller mode.",
                  textAlign: TextAlign.center,
                  style: theme.textTheme.bodyMedium?.copyWith(color: scheme.onSurfaceVariant),
                ),
              ],
            ),
          ),
        ),
      );
    }

    return AppPageScaffold(
      title: "Quick Actions",
      actions: [
        IconButton(
          key: const Key("quick_action_groups_button"),
          tooltip: "Groups",
          onPressed: _showGroupsSheet,
          icon: const Icon(Icons.group_outlined),
        ),
        IconButton(
          key: const Key("quick_action_add_button"),
          tooltip: "Create",
          onPressed: _showPinSheet,
          icon: const Icon(Icons.add_rounded),
        ),
      ],
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 32),
        children: [
          if (outcome != null) ...[
            _OutcomeBanner(
              outcome: outcome,
              onConfirm: outcome.challengeId == null
                  ? null
                  : () => _replyConfirmation(outcome.challengeId!, true),
              onCancel: outcome.challengeId == null
                  ? null
                  : () => _replyConfirmation(outcome.challengeId!, false),
              onDismiss: () => ref.read(quickActionOutcomeProvider.notifier).clear(),
            ),
            const SizedBox(height: 12),
          ],
          if (actions.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 48, horizontal: 16),
              child: Column(
                children: [
                  Icon(Icons.bolt_outlined, size: 36, color: scheme.onSurfaceVariant),
                  const SizedBox(height: 12),
                  Text(
                    "Created Quick Actions appear here.",
                    textAlign: TextAlign.center,
                    style: theme.textTheme.bodyMedium?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                ],
              ),
            )
          else
            ...actions.map(
              (action) => Padding(
                padding: const EdgeInsets.only(bottom: 10),
                child: _QuickActionTile(
                  action: action,
                  running: _runningId == action.id,
                  onRun: () => _runAction(action),
                  onExecuteAndHome: () => _executeAndGoHome(action),
                  onEdit: () => _showPinSheet(editing: action),
                  onUnpin: () => ref.read(quickActionsProvider.notifier).unpin(action.id),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _QuickActionTile extends StatelessWidget {
  final QuickAction action;
  final bool running;
  final VoidCallback onRun;
  final VoidCallback onExecuteAndHome;
  final VoidCallback onEdit;
  final VoidCallback onUnpin;

  const _QuickActionTile({
    required this.action,
    required this.running,
    required this.onRun,
    required this.onExecuteAndHome,
    required this.onEdit,
    required this.onUnpin,
  });

  IconData _kindIcon(QuickActionKind kind) {
    return switch (kind) {
      QuickActionKind.command => Icons.bolt_outlined,
      QuickActionKind.plan => Icons.format_list_numbered_outlined,
      QuickActionKind.batch => Icons.hub_outlined,
    };
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final badgeText = action.tier >= 2 ? "Tier ${action.tier} · Confirm" : action.kind.label;

    return Semantics(
      button: true,
      label: "${action.label}, ${action.kind.label}",
      child: Material(
        color: scheme.surface,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(14),
          side: BorderSide(color: scheme.outlineVariant),
        ),
        child: InkWell(
          key: Key("quick_action_tile_${action.id}"),
          borderRadius: BorderRadius.circular(14),
          onTap: running ? null : onRun,
          child: Padding(
            padding: const EdgeInsets.all(14),
            child: Row(
              children: [
                Icon(
                  _kindIcon(action.kind),
                  color: action.tier >= 2 ? scheme.secondary : scheme.primary,
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        action.label,
                        style: theme.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w600),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        action.targetLabel.isEmpty
                            ? badgeText
                            : "$badgeText · ${action.targetLabel}",
                        style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                      ),
                    ],
                  ),
                ),
                if (running)
                  const SizedBox(
                    width: 18,
                    height: 18,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                else
                  Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      IconButton(
                        key: Key("quick_action_exec_${action.id}"),
                        tooltip: "Execute and open Home",
                        icon: const Icon(Icons.play_arrow_outlined, size: 20),
                        onPressed: onExecuteAndHome,
                      ),
                      IconButton(
                        key: Key("quick_action_edit_${action.id}"),
                        tooltip: "Edit",
                        icon: const Icon(Icons.edit_outlined, size: 18),
                        onPressed: onEdit,
                      ),
                      IconButton(
                        key: Key("quick_action_unpin_${action.id}"),
                        tooltip: "Unpin",
                        icon: const Icon(Icons.close, size: 18),
                        onPressed: onUnpin,
                      ),
                    ],
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _OutcomeBanner extends StatelessWidget {
  final CommandOutcomeDto outcome;
  final VoidCallback? onConfirm;
  final VoidCallback? onCancel;
  final VoidCallback onDismiss;

  const _OutcomeBanner({
    required this.outcome,
    required this.onConfirm,
    required this.onCancel,
    required this.onDismiss,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final needsConfirm = outcome.status == "confirmation_required" && outcome.challengeId != null;

    return Container(
      key: const Key("quick_action_outcome_banner"),
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: scheme.surfaceContainerHigh,
        borderRadius: BorderRadius.circular(14),
        border: Border.all(color: needsConfirm ? scheme.secondary : scheme.outlineVariant),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(
                needsConfirm ? Icons.warning_amber_rounded : Icons.check_circle_outline,
                size: 18,
                color: needsConfirm ? scheme.secondary : scheme.primary,
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  outcome.message,
                  style: theme.textTheme.bodyMedium?.copyWith(color: scheme.onSurface),
                ),
              ),
              IconButton(
                tooltip: "Dismiss",
                icon: const Icon(Icons.close, size: 18),
                onPressed: onDismiss,
              ),
            ],
          ),
          if (needsConfirm) ...[
            const SizedBox(height: 10),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                TextButton(
                  key: const Key("quick_action_cancel_confirm"),
                  onPressed: onCancel,
                  child: const Text("Cancel"),
                ),
                const SizedBox(width: 8),
                FilledButton(
                  key: const Key("quick_action_approve_confirm"),
                  onPressed: onConfirm,
                  child: const Text("Confirm"),
                ),
              ],
            ),
          ],
        ],
      ),
    );
  }
}

class _GroupsSheet extends ConsumerWidget {
  const _GroupsSheet();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final groups = ref.watch(quickActionGroupsProvider);
    final peers = ref.watch(peersProvider);

    return SafeArea(
      child: Padding(
        padding: EdgeInsets.fromLTRB(20, 20, 20, MediaQuery.viewInsetsOf(context).bottom + 20),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Expanded(
                  child: Text(
                    "Target Groups",
                    style: theme.textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w600),
                  ),
                ),
                TextButton.icon(
                  key: const Key("groups_sheet_create_button"),
                  onPressed: () => _showCreateGroupDialog(context, ref),
                  icon: const Icon(Icons.group_add_outlined, size: 18),
                  label: const Text("New"),
                ),
              ],
            ),
            const SizedBox(height: 12),
            if (groups.isEmpty)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 24),
                child: Text(
                  "No groups created yet.",
                  textAlign: TextAlign.center,
                  style: theme.textTheme.bodyMedium?.copyWith(color: scheme.onSurfaceVariant),
                ),
              )
            else
              Flexible(
                child: ListView.separated(
                  shrinkWrap: true,
                  itemCount: groups.length,
                  separatorBuilder: (_, _) => const SizedBox(height: 8),
                  itemBuilder: (ctx, index) {
                    final group = groups[index];
                    final memberLabels = group.peerIds
                        .map(
                          (id) =>
                              peers.where((p) => p.nodeId == id).map((p) => p.name).firstOrNull ??
                              id,
                        )
                        .toList(growable: false);
                    return AppSurfaceCard(
                      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
                      borderRadius: BorderRadius.circular(12),
                      child: Row(
                        children: [
                          Icon(Icons.hub_outlined, color: scheme.primary, size: 20),
                          const SizedBox(width: 12),
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  group.name,
                                  style: theme.textTheme.titleSmall?.copyWith(
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                                const SizedBox(height: 2),
                                Text(
                                  memberLabels.isEmpty
                                      ? "No peers selected"
                                      : memberLabels.join(", "),
                                  style: theme.textTheme.bodySmall?.copyWith(
                                    color: scheme.onSurfaceVariant,
                                  ),
                                ),
                              ],
                            ),
                          ),
                          IconButton(
                            key: Key("group_edit_${group.id}"),
                            tooltip: "Edit group",
                            icon: const Icon(Icons.edit_outlined, size: 18),
                            onPressed: () => _showCreateGroupDialog(context, ref, existing: group),
                          ),
                          IconButton(
                            key: Key("group_delete_${group.id}"),
                            tooltip: "Delete group",
                            icon: const Icon(Icons.delete_outline, size: 18),
                            onPressed: () =>
                                ref.read(quickActionGroupsProvider.notifier).remove(group.id),
                          ),
                        ],
                      ),
                    );
                  },
                ),
              ),
          ],
        ),
      ),
    );
  }
}

Future<QuickActionGroup?> _showCreateGroupDialog(
  BuildContext context,
  WidgetRef ref, {
  QuickActionGroup? existing,
}) async {
  final peers = ref
      .read(peersProvider)
      .where((p) => p.status != NodeStatus.offline)
      .toList(growable: false);
  final created = await showDialog<QuickActionGroup>(
    context: context,
    builder: (_) => _QuickActionGroupDialog(existing: existing, peers: peers),
  );
  if (created != null) {
    ref.read(quickActionGroupsProvider.notifier).save(created);
  }
  return created;
}

class _QuickActionGroupDialog extends StatefulWidget {
  final QuickActionGroup? existing;
  final List<PeerNode> peers;

  const _QuickActionGroupDialog({required this.existing, required this.peers});

  @override
  State<_QuickActionGroupDialog> createState() => _QuickActionGroupDialogState();
}

class _QuickActionGroupDialogState extends State<_QuickActionGroupDialog> {
  late final TextEditingController _nameCtrl = TextEditingController(
    text: widget.existing?.name ?? "",
  );
  late final Set<String> _selected = <String>{...?widget.existing?.peerIds};

  @override
  void dispose() {
    _nameCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text(widget.existing == null ? "Create target group" : "Edit target group"),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            TextField(
              key: const Key("quick_action_group_name_field"),
              controller: _nameCtrl,
              decoration: const InputDecoration(
                labelText: "Group name",
                hintText: "Studio devices",
                border: OutlineInputBorder(),
              ),
            ),
            const SizedBox(height: 12),
            if (widget.peers.isEmpty)
              Text(
                "Pair a target peer first to add it to a group.",
                style: Theme.of(context).textTheme.bodySmall,
              )
            else
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  for (final p in widget.peers)
                    FilterChip(
                      label: Text(p.name),
                      selected: _selected.contains(p.nodeId),
                      onSelected: (on) {
                        setState(() {
                          if (on) {
                            _selected.add(p.nodeId);
                          } else {
                            _selected.remove(p.nodeId);
                          }
                        });
                      },
                    ),
                ],
              ),
          ],
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text("Cancel")),
        FilledButton(
          onPressed: () {
            final name = _nameCtrl.text.trim();
            if (name.isEmpty) return;
            Navigator.of(context).pop(
              QuickActionGroup(
                id: widget.existing?.id ?? "grp-${DateTime.now().microsecondsSinceEpoch}",
                name: name,
                peerIds: _selected.toList(growable: false),
              ),
            );
          },
          child: const Text("Save group"),
        ),
      ],
    );
  }
}

class _PinQuickActionSheet extends ConsumerStatefulWidget {
  final QuickAction? editing;

  const _PinQuickActionSheet({this.editing});

  @override
  ConsumerState<_PinQuickActionSheet> createState() => _PinQuickActionSheetState();
}

class _PinQuickActionSheetState extends ConsumerState<_PinQuickActionSheet> {
  late final TextEditingController _labelCtrl;
  late final TextEditingController _cmdCtrl;
  late final TextEditingController _targetCtrl;
  late QuickActionKind _kind;
  String? _selectedTarget;

  @override
  void initState() {
    super.initState();
    final e = widget.editing;
    _labelCtrl = TextEditingController(text: e?.label ?? "");
    _cmdCtrl = TextEditingController(text: e?.commandText ?? "");
    _targetCtrl = TextEditingController(text: e?.targetLabel ?? "");
    _kind = e?.kind ?? QuickActionKind.command;
    _selectedTarget = (e != null && e.targetLabel.isNotEmpty) ? e.targetLabel : null;
  }

  @override
  void dispose() {
    _labelCtrl.dispose();
    _cmdCtrl.dispose();
    _targetCtrl.dispose();
    super.dispose();
  }

  void _save() {
    final label = _labelCtrl.text.trim();
    final cmd = _cmdCtrl.text.trim();
    if (label.isEmpty || cmd.isEmpty) return;
    final target = (_selectedTarget ?? _targetCtrl.text).trim();
    context.pop(
      QuickAction(
        id: widget.editing?.id ?? "qa-${DateTime.now().microsecondsSinceEpoch}",
        label: label,
        commandText: cmd,
        kind: _kind,
        targetLabel: target,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final peers = ref.watch(peersProvider);
    final groups = ref.watch(quickActionGroupsProvider);
    final commandOptions = [for (final p in peers) p.name];
    final groupOptions = [for (final g in groups) g.name];
    final activeOptions = _kind == QuickActionKind.command ? commandOptions : groupOptions;
    final effectiveSelection = (_selectedTarget != null && activeOptions.contains(_selectedTarget))
        ? _selectedTarget
        : null;

    return SingleChildScrollView(
      padding: EdgeInsets.fromLTRB(20, 20, 20, MediaQuery.viewInsetsOf(context).bottom + 20),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            widget.editing == null ? "Create Quick Action" : "Edit Quick Action",
            style: theme.textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w600),
          ),
          const SizedBox(height: 8),
          Text(
            "Quick Actions run through full Target policy, confirmations, OTP checks, and the Audit Ledger. "
            "The Target decides whether a command string executes as a single command or a plan.",
            style: theme.textTheme.bodySmall?.copyWith(color: theme.colorScheme.onSurfaceVariant),
          ),
          const SizedBox(height: 16),
          TextField(
            key: const Key("quick_action_label_field"),
            controller: _labelCtrl,
            decoration: const InputDecoration(
              labelText: "Label",
              hintText: "Mute office-laptop",
              border: OutlineInputBorder(),
            ),
          ),
          const SizedBox(height: 12),
          TextField(
            key: const Key("quick_action_command_field"),
            controller: _cmdCtrl,
            decoration: const InputDecoration(
              labelText: "Command",
              hintText: "mute office-laptop",
              border: OutlineInputBorder(),
            ),
          ),
          const SizedBox(height: 12),
          SegmentedButton<QuickActionKind>(
            segments: const [
              ButtonSegment(
                value: QuickActionKind.command,
                icon: Icon(Icons.bolt_outlined),
                label: Text("Command"),
              ),
              ButtonSegment(
                value: QuickActionKind.batch,
                icon: Icon(Icons.hub_outlined),
                label: Text("Batch"),
              ),
            ],
            selected: {_kind},
            onSelectionChanged: (sel) => setState(() {
              _kind = sel.first;
              _selectedTarget = null;
            }),
          ),
          const SizedBox(height: 12),
          if (_kind == QuickActionKind.command)
            if (commandOptions.isEmpty)
              Text(
                "No paired peers yet. Pair a Target or Dual device first.",
                style: theme.textTheme.bodySmall?.copyWith(color: theme.colorScheme.onSurfaceVariant),
              )
            else
              DropdownButtonFormField<String>(
                key: const Key("quick_action_target_dropdown"),
                initialValue: effectiveSelection,
                isExpanded: true,
                decoration: const InputDecoration(
                  labelText: "Target peer",
                  border: OutlineInputBorder(),
                ),
                items: [
                  for (final name in commandOptions)
                    DropdownMenuItem(
                      value: name,
                      child: Text(name, overflow: TextOverflow.ellipsis),
                    ),
                ],
                onChanged: (v) => setState(() => _selectedTarget = v),
              )
          else if (_kind == QuickActionKind.batch) ...[
            if (groupOptions.isNotEmpty)
              DropdownButtonFormField<String>(
                key: const Key("quick_action_group_dropdown"),
                initialValue: effectiveSelection,
                decoration: const InputDecoration(
                  labelText: "Target group",
                  border: OutlineInputBorder(),
                ),
                items: [
                  for (final name in groupOptions) DropdownMenuItem(value: name, child: Text(name)),
                ],
                onChanged: (v) => setState(() => _selectedTarget = v),
              ),
            const SizedBox(height: 8),
            OutlinedButton.icon(
              key: const Key("quick_action_create_group_button"),
              icon: const Icon(Icons.group_add_outlined, size: 18),
              label: const Text("Create new group"),
              onPressed: () async {
                final created = await _showCreateGroupDialog(context, ref);
                if (created != null && mounted) {
                  setState(() => _selectedTarget = created.name);
                }
              },
            ),
          ] else
            TextField(
              key: const Key("quick_action_target_field"),
              controller: _targetCtrl,
              decoration: const InputDecoration(
                labelText: "Target peer (optional)",
                hintText: "office-laptop",
                border: OutlineInputBorder(),
              ),
            ),
          const SizedBox(height: 16),
          Align(
            alignment: Alignment.centerRight,
            child: FilledButton.icon(
              key: const Key("quick_action_save_button"),
              onPressed: _save,
              icon: Icon(widget.editing == null ? Icons.add_rounded : Icons.check_rounded),
              label: Text(widget.editing == null ? "Create" : "Save"),
            ),
          ),
        ],
      ),
    );
  }
}
