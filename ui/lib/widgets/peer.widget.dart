import "dart:async";

import "package:flutter/material.dart";
import "package:flutter/services.dart";
import "package:go_router/go_router.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/platform/local_auth.dart";
import "package:ofo_ozi/platform/local_notifications.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/peer.provider.dart";
import "package:ofo_ozi/routes.dart";
import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/utilities/sound_cues.dart";
import "package:ofo_ozi/utilities/app_feedback.dart";
import "package:ofo_ozi/widgets/add_grant_sheet.widget.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";
import "package:ofo_ozi/widgets/capabilities_browser.widget.dart";
import "package:ofo_ozi/widgets/high_stakes_sheets.dart";
import "package:ofo_ozi/widgets/node_identity.widget.dart";

enum PeerNodeSheetAction { setActive, clearActive, addPolicy, kill, unpair }

/// Opens [PeerNodeDetailSheet] for [peer] and handles the resulting action consistently across
/// routes (Peers list and Home active target card).
Future<void> openPeerDetailSheet(BuildContext context, WidgetRef ref, PeerNode peer) async {
  final action = await showOfoOziBottomSheet<PeerNodeSheetAction>(
    context: context,
    isScrollControlled: true,
    builder: (_) => PeerNodeDetailSheet(nodeId: peer.nodeId),
  );
  if (action == null || !context.mounted) return;

  final peersNotifier = ref.read(peersProvider.notifier);
  switch (action) {
    case PeerNodeSheetAction.setActive:
      try {
        await peersNotifier.setActiveTarget(peer.nodeId);
      } catch (err) {
        if (!context.mounted) return;
        ScaffoldMessenger.of(context)
          ..hideCurrentSnackBar()
          ..showSnackBar(SnackBar(content: Text("Could not set active target: $err")));
      }
    case PeerNodeSheetAction.clearActive:
      try {
        await peersNotifier.setActiveTarget("");
      } catch (err) {
        if (!context.mounted) return;
        ScaffoldMessenger.of(context)
          ..hideCurrentSnackBar()
          ..showSnackBar(SnackBar(content: Text("Could not clear active target: $err")));
      }
    case PeerNodeSheetAction.addPolicy:
      if (!context.mounted) return;
      context.pushNamed(AppRoutes.authority.name, queryParameters: {"peer": peer.nodeId});
    case PeerNodeSheetAction.kill:
      final confirmed = await showOfoConfirmationSheet(
        context: context,
        title: "Kill remote control?",
        summary: "Stop all remote work on ${peer.name}? Unlock this Device to finish the Kill.",
        confirmLabel: "Unlock and Kill",
        destructive: true,
      );
      if (confirmed == true && context.mounted) {
        final bridge = ref.read(ofoBridgeProvider);
        try {
          final outcome = await LocalAuthPlatform.runWithUnlock(
            bridge,
            () => bridge.triggerKill(targetNodeId: peer.nodeId),
          );
          SoundCues.playKillSwitch();
          unawaited(
            LocalNotificationsService.showKillSwitch(targetLabel: peer.name, cleared: false),
          );
          if (!context.mounted) return;
          ScaffoldMessenger.of(context)
            ..hideCurrentSnackBar()
            ..showSnackBar(SnackBar(content: Text(outcome.message)));
        } catch (err) {
          if (!context.mounted || LocalAuthPlatform.needsUnlock(err)) return;
          ScaffoldMessenger.of(context)
            ..hideCurrentSnackBar()
            ..showSnackBar(SnackBar(content: Text("Could not kill ${peer.name}: $err")));
        }
      }
    case PeerNodeSheetAction.unpair:
      final bridge = ref.read(ofoBridgeProvider);
      final confirmed = await showOfoConfirmationSheet(
        context: context,
        title: "Revoke this Peer?",
        summary: "Remove ${peer.name} and revoke every grant for this Peer.",
        confirmLabel: "Revoke Peer",
        destructive: true,
      );
      if (confirmed == true) {
        try {
          await LocalAuthPlatform.runWithUnlock(bridge, () => peersNotifier.unpair(peer.nodeId));
          if (!context.mounted) return;
          ScaffoldMessenger.of(context)
            ..hideCurrentSnackBar()
            ..showSnackBar(SnackBar(content: Text("Revoked ${peer.name}.")));
        } catch (err) {
          if (!context.mounted || LocalAuthPlatform.needsUnlock(err)) return;
          ScaffoldMessenger.of(context)
            ..hideCurrentSnackBar()
            ..showSnackBar(SnackBar(content: Text("Could not revoke ${peer.name}: $err")));
        }
      }
  }
}

IconData _peerPlatformIcon(String platform) {
  final normalized = platform.trim().toLowerCase();
  if (normalized.contains("android") || normalized.contains("ios")) {
    return Icons.smartphone_rounded;
  }
  if (normalized.contains("linux") ||
      normalized.contains("macos") ||
      normalized.contains("darwin") ||
      normalized.contains("windows")) {
    return Icons.laptop_rounded;
  }
  return Icons.hub_rounded;
}

class PeerNodeCard extends StatelessWidget {
  final PeerNode peer;
  final VoidCallback onTap;

  const PeerNodeCard({super.key, required this.peer, required this.onTap});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    final (statusTone, statusIcon) = switch (peer.status) {
      NodeStatus.online => (AppTone.green, Icons.radio_button_checked_rounded),
      NodeStatus.idle => (AppTone.neutral, Icons.radio_button_unchecked_rounded),
      NodeStatus.offline => (AppTone.amber, Icons.remove_circle_outline_rounded),
    };
    final statusColor = appToneColor(context, statusTone);

    return AppSurfaceCard(
      onTap: onTap,
      borderColor: peer.isActiveTarget ? scheme.primary : scheme.outlineVariant,
      padding: const EdgeInsets.all(AppThemeSpacing.md),
      semanticLabel: "${peer.name}. ${peer.status.label}. ${peer.platform}.",
      child: Row(
        children: [
          Container(
            width: 40,
            height: 40,
            decoration: BoxDecoration(
              color: scheme.surfaceContainerLow,
              borderRadius: const BorderRadius.all(Radius.circular(10)),
              border: Border.all(color: scheme.outlineVariant),
            ),
            child: Icon(
              _peerPlatformIcon(peer.platform),
              size: 20,
              color: peer.isActiveTarget ? scheme.primary : scheme.onSurface,
            ),
          ),
          const SizedBox(width: AppThemeSpacing.sm),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Expanded(
                      child: NodeIdentityWidget(
                        shortId: formatShortId(peer.nodeId),
                        codeName: peer.keyPrefix,
                        savedName: peer.name,
                        compact: true,
                      ),
                    ),
                    if (peer.isActiveTarget) ...[
                      const SizedBox(width: AppThemeSpacing.xs),
                      const AppStatusPill(label: "Active target", tone: AppTone.cool),
                    ],
                  ],
                ),
                const SizedBox(height: 4),
                Row(
                  children: [
                    Icon(statusIcon, size: 13, color: statusColor),
                    const SizedBox(width: 6),
                    Expanded(
                      child: Text(
                        "${peer.status.label} · ${peer.lastSeenLabel} · ${peer.platform}",
                        style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ),
          const SizedBox(width: AppThemeSpacing.xs),
          Icon(Icons.chevron_right_rounded, size: 20, color: scheme.onSurfaceVariant),
        ],
      ),
    );
  }
}

class EmptyPeersState extends StatelessWidget {
  final VoidCallback onPairTap;

  const EmptyPeersState({super.key, required this.onPairTap});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    return Center(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(Icons.devices_other_rounded, size: 36, color: scheme.onSurfaceVariant),
          const SizedBox(height: AppThemeSpacing.sm),
          Text(
            "No paired Peers",
            style: theme.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w600),
          ),
          const SizedBox(height: AppThemeSpacing.xxs),
          Text(
            "Open a 90-second pairing window to add a local Node.",
            style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
            textAlign: TextAlign.center,
          ),
          const SizedBox(height: AppThemeSpacing.lg),
          ElevatedButton.icon(
            onPressed: onPairTap,
            icon: const Icon(Icons.add_link_rounded, size: 20),
            label: const Text("Add peer"),
          ),
        ],
      ),
    );
  }
}

class PeerNodeDetailSheet extends ConsumerWidget {
  final String nodeId;

  const PeerNodeDetailSheet({super.key, required this.nodeId});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final peers = ref.watch(peersProvider);
    final peer = peers.where((p) => p.nodeId == nodeId).firstOrNull;
    if (peer == null) return const SizedBox.shrink();

    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    final shortId = formatShortId(peer.nodeId);

    final canViewCapabilities = peer.mode != NodeMode.controller;
    final canAddPolicy = peer.mode != NodeMode.target;

    return AppSheetFrame(
      title: peer.name,
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          IconButton(
            key: const Key("peer_detail_rename_button"),
            tooltip: "Rename peer",
            icon: const Icon(Icons.edit_outlined, size: 22),
            visualDensity: VisualDensity.compact,
            onPressed: () => _renamePeer(context, ref, peer),
          ),
          if (canViewCapabilities)
            IconButton(
              key: const Key("peer_detail_capabilities_button"),
              tooltip: "View capabilities",
              icon: const Icon(Icons.list_alt_rounded, size: 22),
              visualDensity: VisualDensity.compact,
              onPressed: () {
                final bridge = ref.read(ofoBridgeProvider);
                showOfoOziBottomSheet<void>(
                  context: context,
                  isScrollControlled: true,
                  builder: (_) => _PeerCapabilitiesSheet(
                    peerLabel: peer.name,
                    capabilitiesFuture: bridge.listCapabilities(),
                    policiesFuture: bridge.queryPeerGrants(nodeId: peer.nodeId),
                  ),
                );
              },
            ),
          if (canAddPolicy)
            IconButton(
              key: const Key("peer_detail_add_policy_button"),
              tooltip: "Add grant",
              icon: const Icon(Icons.policy_outlined, size: 22),
              visualDensity: VisualDensity.compact,
              onPressed: () async {
                final result = await openAddGrantSheet(
                  context,
                  ref,
                  initialControllerId: peer.nodeId,
                );
                if (result == null || !context.mounted) return;
                final count = result.entries.length;
                final msg = count == 1
                    ? "Grant added: ${result.entries.first.capability}"
                    : "Added $count grants${result.label.isNotEmpty ? " (${result.label})" : ""}";
                AppFeedback.showSuccess(context, msg);
              },
            ),
        ],
      ),
      child: SingleChildScrollView(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            // 1. Identity: short name, code name, and full ID (detail screen only)
            AppSurfaceCard(
              padding: const EdgeInsets.all(AppThemeSpacing.sm),
              color: scheme.surfaceContainerLow,
              child: Column(
                children: [
                  _DetailRow(label: "Short ID", value: shortId, mono: true, copyable: true),
                  const SizedBox(height: AppThemeSpacing.xs),
                  _DetailRow(label: "Code name", value: peer.keyPrefix, mono: true, copyable: true),
                  const SizedBox(height: AppThemeSpacing.xs),
                  _DetailRow(
                    label: "Peer ID",
                    value: peer.nodeId,
                    mono: true,
                    spacing: AppThemeSpacing.lg,
                    wrapMidpoint: true,
                    copyable: true,
                  ),
                ],
              ),
            ),
            const SizedBox(height: AppThemeSpacing.sm),
            // 2. Other fields
            AppSurfaceCard(
              padding: const EdgeInsets.all(AppThemeSpacing.sm),
              color: scheme.surfaceContainerLow,
              child: Column(
                children: [
                  _DetailRow(label: "Mode", value: peer.mode.label),
                  const SizedBox(height: AppThemeSpacing.xs),
                  _DetailRow(label: "Platform", value: peer.platform),
                  const SizedBox(height: AppThemeSpacing.xs),
                  if (peer.mode == NodeMode.dual) ...[
                    _DetailRow(
                      label: "Controller version",
                      value: peer.controllerVersion.isNotEmpty ? peer.controllerVersion : "Unknown",
                      mono: true,
                    ),
                    const SizedBox(height: AppThemeSpacing.xs),
                    _DetailRow(
                      label: "Target version",
                      value: peer.targetVersion.isNotEmpty ? peer.targetVersion : "Unknown",
                      mono: true,
                    ),
                    const SizedBox(height: AppThemeSpacing.xs),
                  ] else ...[
                    _DetailRow(
                      label: "Version",
                      value: peer.version.isNotEmpty ? peer.version : "Unknown",
                      mono: true,
                    ),
                    const SizedBox(height: AppThemeSpacing.xs),
                  ],
                  _DetailRow(label: "Status", value: peer.status.label),
                  const SizedBox(height: AppThemeSpacing.xs),
                  _DetailRow(label: "Last seen", value: peer.lastSeenLabel),
                ],
              ),
            ),
            const SizedBox(height: AppThemeSpacing.md),
            // 3. Actions
            if (peer.isActiveTarget) ...[
              OutlinedButton(
                onPressed: () => context.pop(PeerNodeSheetAction.clearActive),
                child: const Text("Clear active target"),
              ),
              const SizedBox(height: AppThemeSpacing.xs),
            ] else if (peer.mode != NodeMode.controller) ...[
              ElevatedButton(
                onPressed: () => context.pop(PeerNodeSheetAction.setActive),
                child: const Text("Set active target"),
              ),
              const SizedBox(height: AppThemeSpacing.xs),
            ],
            if (peer.mode != NodeMode.controller) ...[
              OutlinedButton.icon(
                onPressed: () => context.pop(PeerNodeSheetAction.kill),
                style: AppButtonStyles.destructive(context),
                icon: const Icon(Icons.stop_circle_outlined, size: 18),
                label: const Text("Kill remote control"),
              ),
              const SizedBox(height: AppThemeSpacing.xs),
            ],
            OutlinedButton.icon(
              onPressed: () => context.pop(PeerNodeSheetAction.unpair),
              style: AppButtonStyles.destructive(context),
              icon: const Icon(Icons.delete_outline_rounded, size: 18),
              label: const Text("Revoke Peer"),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _renamePeer(BuildContext context, WidgetRef ref, PeerNode peer) async {
    final newName = await showOfoTextPromptDialog(
      context: context,
      title: "Rename peer",
      labelText: "Peer name",
      hintText: "Enter a name for this peer",
      initialValue: peer.name,
    );

    if (newName == null || !context.mounted) return;
    final trimmed = newName.trim();
    if (trimmed.isEmpty) {
      ScaffoldMessenger.of(context)
        ..hideCurrentSnackBar()
        ..showSnackBar(const SnackBar(content: Text("Peer name cannot be empty.")));
      return;
    }
    if (trimmed == peer.name) return;

    final bridge = ref.read(ofoBridgeProvider);
    try {
      await LocalAuthPlatform.runWithUnlock(
        bridge,
        () => ref.read(peersProvider.notifier).rename(peer.nodeId, trimmed),
      );
      if (!context.mounted) return;
      ScaffoldMessenger.of(context)
        ..hideCurrentSnackBar()
        ..showSnackBar(SnackBar(content: Text("Renamed peer to $trimmed.")));
    } catch (err) {
      if (!context.mounted || LocalAuthPlatform.needsUnlock(err)) return;
      ScaffoldMessenger.of(context)
        ..hideCurrentSnackBar()
        ..showSnackBar(SnackBar(content: Text("Could not rename peer: $err")));
    }
  }
}

class _PeerCapabilitiesSheet extends StatelessWidget {
  final String peerLabel;
  final Future<List<CapabilityDto>> capabilitiesFuture;
  final Future<List<GrantEntryDto>> policiesFuture;

  const _PeerCapabilitiesSheet({
    required this.peerLabel,
    required this.capabilitiesFuture,
    required this.policiesFuture,
  });

  @override
  Widget build(BuildContext context) {
    final maxHeight = MediaQuery.sizeOf(context).height * 0.72;
    return AppSheetFrame(
      title: "$peerLabel capabilities",
      child: SizedBox(
        height: maxHeight,
        child: FutureBuilder<List<CapabilityDto>>(
          future: capabilitiesFuture,
          builder: (context, capsSnapshot) {
            final capsLoading = capsSnapshot.connectionState != ConnectionState.done;
            final caps = capsSnapshot.data ?? const <CapabilityDto>[];
            return FutureBuilder<List<GrantEntryDto>>(
              future: policiesFuture,
              builder: (context, polSnapshot) {
                Map<String, String>? granted;
                String note = "Loading your granted policies from $peerLabel…";
                if (polSnapshot.connectionState == ConnectionState.done) {
                  if (polSnapshot.hasError) {
                    note =
                        "Could not query live grants (${polSnapshot.error}). Showing built-in catalog.";
                  } else {
                    final list = polSnapshot.data ?? const <GrantEntryDto>[];
                    final isCached = list.any((p) => p.label == "cached");
                    granted = {for (final p in list) p.capability: p.grant};
                    if (list.isEmpty) {
                      note = "$peerLabel has not granted any capabilities to this node yet.";
                    } else if (isCached) {
                      note =
                          "$peerLabel is offline — showing ${list.length} cached granted rule(s).";
                    } else {
                      note = "Showing your ${list.length} granted rule(s) on $peerLabel.";
                    }
                  }
                }
                return CapabilitiesBrowser(
                  capabilities: caps,
                  loading: capsLoading,
                  grantedPolicies: granted,
                  note: note,
                );
              },
            );
          },
        ),
      ),
    );
  }
}

class _DetailRow extends StatelessWidget {
  final String label;
  final String value;
  final bool mono;
  final double spacing;
  final bool wrapMidpoint;
  final bool copyable;

  const _DetailRow({
    required this.label,
    required this.value,
    this.mono = false,
    this.spacing = AppThemeSpacing.sm,
    this.wrapMidpoint = false,
    this.copyable = false,
  });

  String get _displayValue {
    if (!wrapMidpoint || value.length < 16) return value;
    final mid = value.length ~/ 2;
    return "${value.substring(0, mid)}\n${value.substring(mid)}";
  }

  Future<void> _copy(BuildContext context) async {
    await Clipboard.setData(ClipboardData(text: value));
    HapticFeedback.selectionClick();
    if (!context.mounted) return;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text("$label copied")));
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    final valueWidget = mono
        ? AppPeerIdText(
            _displayValue,
            textAlign: TextAlign.end,
            crossAxisAlignment: CrossAxisAlignment.end,
            style: theme.textTheme.labelLarge?.copyWith(
              letterSpacing: 0.6,
              fontWeight: FontWeight.w600,
            ),
          )
        : Text(
            _displayValue,
            textAlign: TextAlign.end,
            style: theme.textTheme.bodySmall?.copyWith(
              color: scheme.onSurface,
              fontWeight: FontWeight.w500,
            ),
          );

    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(label, style: theme.textTheme.labelMedium?.copyWith(color: scheme.onSurfaceVariant)),
        SizedBox(width: spacing),
        Expanded(
          child: copyable
              ? InkWell(
                  borderRadius: BorderRadius.circular(6),
                  onTap: () => _copy(context),
                  child: Row(
                    mainAxisAlignment: MainAxisAlignment.end,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Flexible(child: valueWidget),
                      const SizedBox(width: 6),
                      Padding(
                        padding: const EdgeInsets.only(top: 2),
                        child: Icon(Icons.copy_rounded, size: 14, color: scheme.onSurfaceVariant),
                      ),
                    ],
                  ),
                )
              : valueWidget,
        ),
      ],
    );
  }
}
