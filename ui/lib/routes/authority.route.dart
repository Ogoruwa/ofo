import "dart:async";

import "package:flutter/material.dart";
import "package:go_router/go_router.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/models/authority.model.dart";
import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/platform/local_auth.dart";
import "package:ofo_ozi/platform/local_notifications.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/providers/peer.provider.dart";
import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/utilities/app_feedback.dart";
import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/utilities/sound_cues.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";
import "package:ofo_ozi/widgets/capabilities_browser.widget.dart";

class AuthorityRoute extends ConsumerStatefulWidget {
  final String? initialControllerId;

  const AuthorityRoute({super.key, this.initialControllerId});

  @override
  ConsumerState<AuthorityRoute> createState() => _AuthorityRouteState();
}

class _AuthorityRouteState extends ConsumerState<AuthorityRoute> {
  final List<PolicyItem> _appliedPolicies = [];
  List<CapabilityDto> _capabilities = const [];
  bool _loadingCapabilities = true;
  bool _didOpenInitialPeer = false;
  AuthorityTab _tab = AuthorityTab.policies;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    _loadCapabilities();
  }

  Future<void> _loadCapabilities() async {
    final bridge = ref.read(ofoBridgeProvider);
    try {
      final list = await bridge.listCapabilities();
      final persisted = await bridge.listGrants();
      if (!mounted) return;
      setState(() {
        _capabilities = list;
        _appliedPolicies
          ..clear()
          ..addAll(
            persisted.where((e) => e.grant != "off").map((e) {
              final cap = list.where((c) => c.id == e.capability).firstOrNull;
              return PolicyItem(
                entry: e,
                label: e.label,
                requiresOtp: (cap?.minimumGrant ?? e.grant) == "verify",
              );
            }),
          );
        _loadingCapabilities = false;
      });
    } catch (error, stack) {
      AppLogger.error("authority.capabilities", error, stack);
      if (!mounted) return;
      setState(() => _loadingCapabilities = false);
    }
    final initialPeer = widget.initialControllerId;
    if (mounted && !_didOpenInitialPeer && initialPeer != null && initialPeer.isNotEmpty) {
      _didOpenInitialPeer = true;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _openAddPolicySheet(initialControllerId: initialPeer);
      });
    }
  }

  CapabilityDto? _capabilityById(String id) {
    for (final cap in _capabilities) {
      if (cap.id == id) return cap;
    }
    return null;
  }

  Future<bool> _ensureLocalUnlock() async {
    return LocalAuthPlatform.unlockWithOsPrompt(ref.read(ofoBridgeProvider));
  }

  Future<void> _triggerLocalHalt() async {
    final bridge = ref.read(ofoBridgeProvider);
    final nodeStatusNotifier = ref.read(nodeStatusProvider.notifier);
    setState(() => _busy = true);
    try {
      await bridge.setLocalKill(killed: true);
      await nodeStatusNotifier.refresh();
      if (mounted) AppFeedback.showSuccess(context, "Remote control halted (Tier 9 Kill active).");
    } catch (e) {
      if (mounted) AppFeedback.showError(context, "Could not engage Kill switch: $e");
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _clearKill() async {
    final bridge = ref.read(ofoBridgeProvider);
    final nodeStatusNotifier = ref.read(nodeStatusProvider.notifier);
    setState(() => _busy = true);
    try {
      final status = await LocalAuthPlatform.runWithUnlock(
        bridge,
        () => bridge.setLocalKill(killed: false),
      );
      if (!mounted) return;
      nodeStatusNotifier.set(status);
      SoundCues.playKillSwitch();
      unawaited(
        LocalNotificationsService.showKillSwitch(
          targetLabel: status.displayId.isNotEmpty ? status.displayId : "this device",
          cleared: true,
        ),
      );
      AppFeedback.showSuccess(context, "Kill state cleared.");
    } catch (e) {
      if (mounted && !LocalAuthPlatform.needsUnlock(e)) {
        AppFeedback.showError(context, "Could not clear Kill state: $e");
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _openAddPolicySheet({String? initialCapability, String? initialControllerId}) async {
    final result =
        await showOfoOziBottomSheet<
          ({List<GrantEntryDto> entries, String label, OtpEnrollmentDto? otp})
        >(
          context: context,
          isScrollControlled: true,
          builder: (_) => _AddPolicySheet(
            capabilities: _capabilities,
            initialCapability: initialCapability,
            initialControllerId: initialControllerId,
          ),
        );
    if (result == null || !mounted) return;
    setState(() {
      for (final entry in result.entries) {
        final meta = _capabilityById(entry.capability);
        final requiresOtp = (meta?.minimumGrant ?? entry.grant) == "verify";
        _appliedPolicies.removeWhere(
          (p) =>
              p.entry.controllerNodeId == entry.controllerNodeId &&
              p.entry.capability == entry.capability,
        );
        _appliedPolicies.insert(
          0,
          PolicyItem(entry: entry, label: result.label, requiresOtp: requiresOtp),
        );
      }
      _tab = AuthorityTab.policies;
    });
    if (result.otp != null) {
      await _showOtpSetupSheet(result.otp!);
    } else {
      final count = result.entries.length;
      final msg = count == 1
          ? "Grant added: ${result.entries.first.capability}"
          : "Added $count grants${result.label.isNotEmpty ? " (${result.label})" : ""}";
      AppFeedback.showSuccess(context, msg);
    }
  }

  List<({String key, String label, String controllerId, List<PolicyItem> items})> _groupPolicies(
    List<PolicyItem> all,
  ) {
    final groups =
        <String, ({String key, String label, String controllerId, List<PolicyItem> items})>{};
    final ordered = <({String key, String label, String controllerId, List<PolicyItem> items})>[];
    for (final item in all) {
      final lbl = item.label.trim();
      final key = lbl.isNotEmpty
          ? "group:${item.entry.controllerNodeId}:$lbl"
          : "single:${item.entry.controllerNodeId}:${item.entry.capability}";
      final existing = groups[key];
      if (existing != null) {
        existing.items.add(item);
      } else {
        final created = (
          key: key,
          label: lbl,
          controllerId: item.entry.controllerNodeId,
          items: [item],
        );
        groups[key] = created;
        ordered.add(created);
      }
    }
    return ordered;
  }

  Widget _buildGroupedPoliciesList(ThemeData theme, ColorScheme scheme) {
    final groups = _groupPolicies(_appliedPolicies);
    return ListView.separated(
      itemCount: groups.length,
      separatorBuilder: (_, _) => const SizedBox(height: AppThemeSpacing.xs),
      itemBuilder: (context, index) {
        final group = groups[index];
        if (group.items.length == 1) {
          final item = group.items.first;
          return AppSurfaceCard(
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 6),
            child: Material(
              color: Colors.transparent,
              child: ListTile(
                contentPadding: EdgeInsets.zero,
                onTap: () => _openPolicyDetail(item),
                title: Text(
                  item.label.isNotEmpty ? item.label : item.entry.capability,
                  style: theme.textTheme.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                ),
                subtitle: Text(
                  item.label.isNotEmpty
                      ? "${item.entry.capability} · ${shortAuthorityId(item.entry.controllerNodeId)}"
                      : shortAuthorityId(item.entry.controllerNodeId),
                  style: theme.textTheme.labelSmall?.copyWith(color: scheme.onSurfaceVariant),
                ),
                trailing: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    AppStatusPill(
                      label: item.entry.grant,
                      tone: authorityGrantTone(item.entry.grant),
                    ),
                    const SizedBox(width: 4),
                    Icon(Icons.chevron_right_rounded, color: scheme.onSurfaceVariant),
                  ],
                ),
              ),
            ),
          );
        }
        return AppSurfaceCard(
          padding: const EdgeInsets.all(14),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      group.label,
                      style: theme.textTheme.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                    ),
                  ),
                  Text(
                    "${group.items.length} grants",
                    style: theme.textTheme.labelSmall?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                  IconButton(
                    tooltip: "Rename group",
                    visualDensity: VisualDensity.compact,
                    icon: const Icon(Icons.edit_outlined, size: 18),
                    onPressed: () => _renameGroup(group),
                  ),
                  IconButton(
                    tooltip: "Delete group",
                    visualDensity: VisualDensity.compact,
                    icon: Icon(Icons.delete_outline_rounded, size: 18, color: scheme.error),
                    onPressed: () => _deleteGroup(group),
                  ),
                ],
              ),
              const SizedBox(height: 2),
              Text(
                shortAuthorityId(group.controllerId),
                style: theme.textTheme.labelSmall?.copyWith(color: scheme.onSurfaceVariant),
              ),
              const SizedBox(height: AppThemeSpacing.xs),
              Wrap(
                spacing: AppThemeSpacing.xs,
                runSpacing: AppThemeSpacing.xs,
                children: [
                  for (final item in group.items)
                    ActionChip(
                      label: Text("${item.entry.capability} · ${item.entry.grant}"),
                      onPressed: () => _openPolicyDetail(item),
                    ),
                ],
              ),
            ],
          ),
        );
      },
    );
  }

  Future<void> _renameGroup(
    ({String key, String label, String controllerId, List<PolicyItem> items}) group,
  ) async {
    final updated = await showOfoTextPromptDialog(
      context: context,
      title: "Rename grant group",
      labelText: "Group label",
      initialValue: group.label,
    );
    if (updated == null || updated.isEmpty || updated == group.label || !mounted) return;
    final bridge = ref.read(ofoBridgeProvider);
    try {
      final updatedItems = <PolicyItem>[];
      for (final item in group.items) {
        final entry = await LocalAuthPlatform.runWithUnlock(
          bridge,
          () => bridge.setGrant(
            controllerId: item.entry.controllerNodeId,
            capability: item.entry.capability,
            grant: item.entry.grant,
            label: updated,
          ),
        );
        updatedItems.add(PolicyItem(entry: entry, label: updated, requiresOtp: item.requiresOtp));
      }
      if (!mounted) return;
      setState(() {
        for (final next in updatedItems) {
          final idx = _appliedPolicies.indexWhere(
            (p) =>
                p.entry.controllerNodeId == next.entry.controllerNodeId &&
                p.entry.capability == next.entry.capability,
          );
          if (idx >= 0) {
            _appliedPolicies[idx] = next;
          }
        }
      });
      AppFeedback.showSuccess(context, "Renamed group to $updated.");
    } catch (err) {
      if (mounted) AppFeedback.showError(context, "Could not rename group: $err");
    }
  }

  Future<void> _deleteGroup(
    ({String key, String label, String controllerId, List<PolicyItem> items}) group,
  ) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text("Delete \"${group.label}\"?"),
        content: Text(
          "This removes all ${group.items.length} grant(s) under this label for this controller.",
        ),
        actions: [
          TextButton(onPressed: () => ctx.pop(false), child: const Text("Cancel")),
          FilledButton(onPressed: () => ctx.pop(true), child: const Text("Delete")),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;
    final bridge = ref.read(ofoBridgeProvider);
    try {
      final removedKeys = <(String, String)>{};
      for (final item in group.items) {
        await LocalAuthPlatform.runWithUnlock(
          bridge,
          () => bridge.setGrant(
            controllerId: item.entry.controllerNodeId,
            capability: item.entry.capability,
            grant: "off",
            label: group.label,
          ),
        );
        removedKeys.add((item.entry.controllerNodeId, item.entry.capability));
      }
      if (!mounted) return;
      setState(() {
        _appliedPolicies.removeWhere(
          (p) => removedKeys.contains((p.entry.controllerNodeId, p.entry.capability)),
        );
      });
      AppFeedback.showSuccess(context, "Removed grants under ${group.label}.");
    } catch (err) {
      if (mounted) AppFeedback.showError(context, "Could not delete group: $err");
    }
  }

  Future<void> _showOtpSetupSheet(OtpEnrollmentDto otp) async {
    await showOfoOziBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (_) => AppSheetFrame(
        title: "Authenticator setup",
        description: "Shown once. Add this URI to your authenticator app for Tier 3+ OTP checks.",
        child: Container(
          width: double.infinity,
          padding: const EdgeInsets.all(12),
          decoration: BoxDecoration(
            color: Theme.of(context).colorScheme.surfaceContainerHigh,
            borderRadius: BorderRadius.circular(10),
            border: Border.all(color: Theme.of(context).colorScheme.secondary),
          ),
          child: SelectableText(otp.otpauthUri, style: Theme.of(context).textTheme.bodySmall),
        ),
      ),
    );
  }

  Future<void> _deletePolicy(PolicyItem item) async {
    final bridge = ref.read(ofoBridgeProvider);
    await LocalAuthPlatform.runWithUnlock(
      bridge,
      () => bridge.setGrant(
        controllerId: item.entry.controllerNodeId,
        capability: item.entry.capability,
        grant: "off",
      ),
    );
    if (!mounted) return;
    setState(() {
      _appliedPolicies.removeWhere(
        (p) =>
            p.entry.controllerNodeId == item.entry.controllerNodeId &&
            p.entry.capability == item.entry.capability,
      );
    });
    AppFeedback.showSuccess(context, "Grant deleted: ${item.entry.capability}");
  }

  Future<void> _openPolicyDetail(PolicyItem item) async {
    final bridge = ref.read(ofoBridgeProvider);
    await showOfoOziBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (_) => _PolicyDetailSheet(
        item: item,
        onRegenerateOtp: () async {
          final unlocked = await _ensureLocalUnlock();
          if (!unlocked) return null;
          return bridge.enrollOtp(controllerNodeId: item.entry.controllerNodeId);
        },
        onDelete: () => _deletePolicy(item),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final status = ref.watch(nodeStatusProvider);
    final isTarget = status.targetRole;

    return AppPageScaffold(
      title: "Authority",
      actions: [
        if (isTarget)
          IconButton(
            key: const Key("authority_add_policy_button"),
            tooltip: "Add grant",
            icon: const Icon(Icons.add_moderator_outlined),
            onPressed: _busy ? null : () => _openAddPolicySheet(),
          ),
      ],
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          AppSurfaceCard(
            key: const Key("authority_kill_switch_card"),
            borderColor: status.killed ? scheme.error : scheme.outlineVariant,
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
            child: Row(
              children: [
                Icon(
                  Icons.stop_circle_outlined,
                  color: status.killed ? scheme.error : scheme.onSurfaceVariant,
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Text(
                    status.killed ? "Remote control halted" : "Kill switch",
                    style: theme.textTheme.titleSmall?.copyWith(
                      fontWeight: FontWeight.w600,
                      color: status.killed ? scheme.error : scheme.onSurface,
                    ),
                  ),
                ),
                const SizedBox(width: 10),
                if (status.killed)
                  FilledButton(
                    key: const Key("authority_clear_kill_button"),
                    onPressed: _busy ? null : _clearKill,
                    child: const Text("Clear Kill"),
                  )
                else
                  FilledButton(
                    key: const Key("authority_halt_button"),
                    style: AppButtonStyles.destructiveFilled(context),
                    onPressed: _busy ? null : _triggerLocalHalt,
                    child: const Text("Halt"),
                  ),
              ],
            ),
          ),
          const SizedBox(height: AppThemeSpacing.sm),
          if (!isTarget)
            AppSurfaceCard(
              child: Row(
                children: [
                  Icon(Icons.lock_outline, color: scheme.onSurfaceVariant),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Text(
                      "Policies and capabilities require Target or Dual node mode.",
                      style: theme.textTheme.bodyMedium?.copyWith(color: scheme.onSurfaceVariant),
                    ),
                  ),
                ],
              ),
            )
          else ...[
            SegmentedButton<AuthorityTab>(
              key: const Key("authority_tab_selector"),
              showSelectedIcon: false,
              segments: [
                ButtonSegment(
                  value: AuthorityTab.policies,
                  label: Text("Grants (${_appliedPolicies.length})"),
                ),
                ButtonSegment(
                  value: AuthorityTab.capabilities,
                  label: Text("Capabilities (${_capabilities.length})"),
                ),
              ],
              selected: {_tab},
              onSelectionChanged: (sel) => setState(() => _tab = sel.first),
            ),
            const SizedBox(height: AppThemeSpacing.sm),
            Expanded(
              child: _tab == AuthorityTab.policies
                  ? _appliedPolicies.isEmpty
                        ? Center(
                            child: Column(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                Icon(
                                  Icons.verified_user_outlined,
                                  size: 36,
                                  color: scheme.onSurfaceVariant,
                                ),
                                const SizedBox(height: AppThemeSpacing.sm),
                                Text(
                                  "No policies added in this session.",
                                  style: theme.textTheme.titleSmall?.copyWith(
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                                const SizedBox(height: 4),
                                Text(
                                  "Existing grants stay enforced by this Target.",
                                  style: theme.textTheme.bodySmall?.copyWith(
                                    color: scheme.onSurfaceVariant,
                                  ),
                                  textAlign: TextAlign.center,
                                ),
                                const SizedBox(height: AppThemeSpacing.md),
                                FilledButton.icon(
                                  onPressed: _busy ? null : () => _openAddPolicySheet(),
                                  icon: const Icon(Icons.add_moderator_outlined, size: 18),
                                  label: const Text("Add grant"),
                                ),
                              ],
                            ),
                          )
                        : _buildGroupedPoliciesList(theme, scheme)
                  : CapabilitiesBrowser(
                      capabilities: _capabilities,
                      loading: _loadingCapabilities,
                      showAddPolicy: true,
                      onAddPolicy: (cap) => _openAddPolicySheet(initialCapability: cap.id),
                    ),
            ),
          ],
        ],
      ),
    );
  }
}

class _AddPolicySheet extends ConsumerStatefulWidget {
  final List<CapabilityDto> capabilities;
  final String? initialCapability;
  final String? initialControllerId;

  const _AddPolicySheet({
    required this.capabilities,
    required this.initialCapability,
    this.initialControllerId,
  });

  @override
  ConsumerState<_AddPolicySheet> createState() => _AddPolicySheetState();
}

class _AddPolicySheetState extends ConsumerState<_AddPolicySheet> {
  final _controllerIdCtrl = TextEditingController();
  final _labelCtrl = TextEditingController();
  final Set<String> _selectedCaps = {};
  bool _busy = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    if (widget.initialControllerId != null) {
      _controllerIdCtrl.text = widget.initialControllerId!;
    }
    if (widget.initialCapability != null && widget.initialCapability!.trim().isNotEmpty) {
      _selectedCaps.add(widget.initialCapability!.trim());
    }
  }

  @override
  void dispose() {
    _controllerIdCtrl.dispose();
    _labelCtrl.dispose();
    super.dispose();
  }

  void _toggleGroup(Iterable<CapabilityDto> caps) {
    final ids = caps.map((c) => c.id).toList(growable: false);
    if (ids.isEmpty) return;
    final allSelected = ids.every(_selectedCaps.contains);
    setState(() {
      if (allSelected) {
        _selectedCaps.removeAll(ids);
      } else {
        _selectedCaps.addAll(ids);
      }
    });
  }

  Future<void> _submit() async {
    final controllerId = _controllerIdCtrl.text.trim();
    final rawLabel = _labelCtrl.text.trim();
    final controllerPeer = ref
        .read(peersProvider)
        .where((p) => p.nodeId == controllerId)
        .firstOrNull;
    final defaultCodeName = controllerPeer?.keyPrefix.trim();
    final label = rawLabel.isNotEmpty
        ? rawLabel
        : (defaultCodeName != null && defaultCodeName.isNotEmpty)
        ? defaultCodeName
        : formatShortId(controllerId);
    if (controllerId.isEmpty || _selectedCaps.isEmpty) {
      setState(() => _error = "Select a paired Controller and at least one capability.");
      return;
    }
    final bridge = ref.read(ofoBridgeProvider);
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final entries = <GrantEntryDto>[];
      var needsOtp = false;
      final selectedSorted = _selectedCaps.toList()..sort();
      for (final capId in selectedSorted) {
        final meta = widget.capabilities.where((c) => c.id == capId).firstOrNull;
        final desiredGrant = meta?.minimumGrant ?? "confirm";
        final entry = await LocalAuthPlatform.runWithUnlock(
          bridge,
          () => bridge.setGrant(
            controllerId: controllerId,
            capability: capId,
            grant: desiredGrant,
            label: label,
          ),
        );
        entries.add(entry);
        if ((meta?.minimumGrant ?? entry.grant) == "verify") {
          needsOtp = true;
        }
      }
      OtpEnrollmentDto? otp;
      if (needsOtp) {
        otp = await LocalAuthPlatform.runWithUnlock(
          bridge,
          () => bridge.enrollOtp(controllerNodeId: controllerId),
        );
      }
      if (!mounted) return;
      context.pop((entries: entries, label: label, otp: otp));
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = e.toString();
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final controllers = ref
        .watch(peersProvider)
        .where(
          (p) =>
              p.status != NodeStatus.offline &&
              (p.mode == NodeMode.controller || p.mode == NodeMode.dual),
        )
        .toList(growable: false);
    final selectedCaps = widget.capabilities
        .where((c) => _selectedCaps.contains(c.id))
        .toList(growable: false);
    final anyVerify = selectedCaps.any((c) => c.minimumGrant == "verify");
    final tiers = widget.capabilities.map((c) => c.tier).toSet().toList()..sort();
    final scopes = widget.capabilities.map((c) => c.id.split(".").first).toSet().toList()..sort();

    if (controllers.isNotEmpty && _controllerIdCtrl.text.trim().isEmpty) {
      _controllerIdCtrl.text = controllers.first.nodeId;
    }

    final selectedControllerId = controllers.any((p) => p.nodeId == _controllerIdCtrl.text.trim())
        ? _controllerIdCtrl.text.trim()
        : (controllers.isNotEmpty ? controllers.first.nodeId : "");
    final selectedController = controllers
        .where((p) => p.nodeId == selectedControllerId)
        .firstOrNull;
    final defaultLabelHint = selectedController?.keyPrefix.trim().isNotEmpty == true
        ? selectedController!.keyPrefix
        : (selectedControllerId.isNotEmpty ? formatShortId(selectedControllerId) : "Code name");

    return Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
      child: AppSheetFrame(
        title: "Add grant",
        description: "Grant one or more capabilities to a paired Controller. Target enforcement still applies tiers, OTPs, and Kill.",
        footer: FilledButton.icon(
          key: const Key("authority_save_policy_button"),
          onPressed: (_busy || controllers.isEmpty || _selectedCaps.isEmpty) ? null : _submit,
          icon: const Icon(Icons.add_moderator_outlined, size: 18),
          label: Text(
            _busy
                ? "Saving…"
                : _selectedCaps.length <= 1
                ? "Add Grant"
                : "Add ${_selectedCaps.length} Grants",
          ),
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (controllers.isEmpty)
              Text(
                "No paired Controllers yet. Pair a Controller or Dual device first.",
                style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
              )
            else
              DropdownButtonFormField<String>(
                key: const Key("authority_controller_dropdown"),
                initialValue: selectedControllerId,
                isExpanded: true,
                decoration: const InputDecoration(
                  labelText: "Paired Controller",
                  border: OutlineInputBorder(),
                ),
                items: controllers
                    .map((peer) {
                      return DropdownMenuItem<String>(
                        value: peer.nodeId,
                        child: Text(peer.name, overflow: TextOverflow.ellipsis),
                      );
                    })
                    .toList(growable: false),
                onChanged: _busy
                    ? null
                    : (value) {
                        if (value != null) {
                          setState(() => _controllerIdCtrl.text = value);
                        }
                      },
              ),
            const SizedBox(height: 12),
            Text(
              "Quick select by tier",
              style: theme.textTheme.labelSmall?.copyWith(color: scheme.onSurfaceVariant),
            ),
            const SizedBox(height: 6),
            SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: [
                  for (final tier in tiers) ...[
                    Builder(
                      builder: (_) {
                        final tierCaps = widget.capabilities.where((c) => c.tier == tier);
                        final selected =
                            tierCaps.isNotEmpty &&
                            tierCaps.every((c) => _selectedCaps.contains(c.id));
                        return FilterChip(
                          label: Text("T$tier"),
                          visualDensity: VisualDensity.compact,
                          selected: selected,
                          onSelected: _busy ? null : (_) => _toggleGroup(tierCaps),
                        );
                      },
                    ),
                    const SizedBox(width: 6),
                  ],
                ],
              ),
            ),
            const SizedBox(height: 10),
            Text(
              "Quick select by scope",
              style: theme.textTheme.labelSmall?.copyWith(color: scheme.onSurfaceVariant),
            ),
            const SizedBox(height: 6),
            SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: [
                  for (final scope in scopes) ...[
                    Builder(
                      builder: (_) {
                        final scopeCaps = widget.capabilities.where(
                          (c) => c.id.startsWith("$scope."),
                        );
                        final selected =
                            scopeCaps.isNotEmpty &&
                            scopeCaps.every((c) => _selectedCaps.contains(c.id));
                        return FilterChip(
                          label: Text(scope),
                          visualDensity: VisualDensity.compact,
                          selected: selected,
                          onSelected: _busy ? null : (_) => _toggleGroup(scopeCaps),
                        );
                      },
                    ),
                    const SizedBox(width: 6),
                  ],
                ],
              ),
            ),
            const SizedBox(height: 10),
            Row(
              children: [
                Expanded(
                  child: Text(
                    "Capabilities (${_selectedCaps.length} selected)",
                    style: theme.textTheme.labelSmall?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                ),
                if (_selectedCaps.isNotEmpty)
                  TextButton(
                    style: TextButton.styleFrom(
                      visualDensity: VisualDensity.compact,
                      padding: const EdgeInsets.symmetric(horizontal: 8),
                      minimumSize: Size.zero,
                    ),
                    onPressed: _busy ? null : () => setState(() => _selectedCaps.clear()),
                    child: const Text("Clear"),
                  ),
              ],
            ),
            const SizedBox(height: 6),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final cap in widget.capabilities)
                  FilterChip(
                    key: Key("authority_cap_chip_${cap.id}"),
                    label: Text(cap.id),
                    visualDensity: VisualDensity.compact,
                    selected: _selectedCaps.contains(cap.id),
                    onSelected: _busy
                        ? null
                        : (val) => setState(() {
                            if (val) {
                              _selectedCaps.add(cap.id);
                            } else {
                              _selectedCaps.remove(cap.id);
                            }
                          }),
                  ),
              ],
            ),
            const SizedBox(height: 12),
            TextField(
              key: const Key("authority_policy_label_field"),
              controller: _labelCtrl,
              decoration: InputDecoration(
                labelText: "Group label",
                hintText: defaultLabelHint,
                helperText: "Defaults to the controller's code name.",
                border: const OutlineInputBorder(),
              ),
            ),
            if (anyVerify) ...[
              const SizedBox(height: 8),
              Text(
                "One or more selected capabilities require OTP verification (secret will be generated).",
                style: theme.textTheme.bodySmall?.copyWith(color: scheme.secondary),
              ),
            ],
            if (_error != null) ...[
              const SizedBox(height: 8),
              Text(_error!, style: theme.textTheme.bodySmall?.copyWith(color: scheme.error)),
            ],
          ],
        ),
      ),
    );
  }
}

class _PolicyDetailSheet extends StatefulWidget {
  final PolicyItem item;
  final Future<OtpEnrollmentDto?> Function() onRegenerateOtp;
  final Future<void> Function() onDelete;

  const _PolicyDetailSheet({
    required this.item,
    required this.onRegenerateOtp,
    required this.onDelete,
  });

  @override
  State<_PolicyDetailSheet> createState() => _PolicyDetailSheetState();
}

class _PolicyDetailSheetState extends State<_PolicyDetailSheet> {
  bool _busy = false;
  OtpEnrollmentDto? _newOtp;
  String? _error;

  Future<void> _regenerate() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final result = await widget.onRegenerateOtp();
      if (!mounted) return;
      if (result == null) {
        setState(() => _error = "Local unlock is required to regenerate the OTP secret.");
        return;
      }
      setState(() => _newOtp = result);
    } catch (e) {
      if (!mounted) return;
      setState(() => _error = "Could not regenerate OTP: $e");
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _delete() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.onDelete();
      if (mounted) context.pop();
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = "Could not delete grant: $e";
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final entry = widget.item.entry;

    return AppSheetFrame(
      title: widget.item.label.isNotEmpty ? widget.item.label : entry.capability,
      child: SingleChildScrollView(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            AppSurfaceCard(
              padding: const EdgeInsets.all(AppThemeSpacing.sm),
              color: scheme.surfaceContainerLow,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  _PolicyRow(label: "Capability", value: entry.capability, mono: true),
                  const SizedBox(height: AppThemeSpacing.xs),
                  _PolicyRow(label: "Grant", value: entry.grant, mono: true),
                  const SizedBox(height: AppThemeSpacing.xs),
                  _PolicyRow(
                    label: "Controller",
                    value: shortAuthorityId(entry.controllerNodeId),
                    mono: true,
                  ),
                  if (widget.item.label.isNotEmpty) ...[
                    const SizedBox(height: AppThemeSpacing.xs),
                    _PolicyRow(label: "Label", value: widget.item.label),
                  ],
                ],
              ),
            ),
            if (_error != null) ...[
              const SizedBox(height: AppThemeSpacing.sm),
              Text(_error!, style: theme.textTheme.bodySmall?.copyWith(color: scheme.error)),
            ],
            if (_newOtp != null) ...[
              const SizedBox(height: AppThemeSpacing.sm),
              Container(
                padding: const EdgeInsets.all(12),
                decoration: BoxDecoration(
                  color: scheme.surfaceContainerHigh,
                  borderRadius: BorderRadius.circular(10),
                  border: Border.all(color: scheme.secondary),
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      "New authenticator setup (shown once)",
                      style: theme.textTheme.labelMedium?.copyWith(
                        color: scheme.secondary,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    const SizedBox(height: 4),
                    SelectableText(_newOtp!.otpauthUri, style: theme.textTheme.bodySmall),
                  ],
                ),
              ),
            ],
            const SizedBox(height: AppThemeSpacing.md),
            if (widget.item.requiresOtp) ...[
              FilledButton.icon(
                key: const Key("policy_detail_regenerate_otp_button"),
                onPressed: _busy ? null : _regenerate,
                icon: const Icon(Icons.fingerprint_rounded, size: 18),
                label: Text(_busy ? "Regenerating…" : "Unlock & Regenerate OTP"),
              ),
              const SizedBox(height: AppThemeSpacing.xs),
            ],
            OutlinedButton.icon(
              key: const Key("policy_detail_delete_button"),
              style: AppButtonStyles.destructive(context),
              onPressed: _busy ? null : _delete,
              icon: const Icon(Icons.delete_outline, size: 18),
              label: const Text("Delete Grant"),
            ),
          ],
        ),
      ),
    );
  }
}

class _PolicyRow extends StatelessWidget {
  final String label;
  final String value;
  final bool mono;

  const _PolicyRow({required this.label, required this.value, this.mono = false});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    return Row(
      children: [
        Text(label, style: theme.textTheme.labelMedium?.copyWith(color: scheme.onSurfaceVariant)),
        const SizedBox(width: AppThemeSpacing.sm),
        Expanded(
          child: mono
              ? AppPeerIdText(
                  value,
                  textAlign: TextAlign.end,
                  crossAxisAlignment: CrossAxisAlignment.end,
                )
              : Text(value, textAlign: TextAlign.end, style: theme.textTheme.bodySmall),
        ),
      ],
    );
  }
}
