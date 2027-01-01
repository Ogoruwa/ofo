import "package:flutter/material.dart";
import "package:go_router/go_router.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/providers/peer.provider.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";
import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";
import "package:ofo_ozi/widgets/peer.widget.dart";
import "package:ofo_ozi/widgets/peers.widget.dart";

class PeersRoute extends ConsumerStatefulWidget {
  const PeersRoute({super.key, this.initialPeerId});

  final String? initialPeerId;

  @override
  ConsumerState<PeersRoute> createState() => _PeersRouteState();
}

class _PeersRouteState extends ConsumerState<PeersRoute> {
  bool _openedInitialPeer = false;

  @override
  void initState() {
    super.initState();
    final targetId = widget.initialPeerId?.trim();
    if (targetId != null && targetId.isNotEmpty) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _openInitialPeer(targetId));
    }
  }

  Future<void> _openInitialPeer(String targetId) async {
    if (_openedInitialPeer || !mounted) return;
    _openedInitialPeer = true;
    await ref.read(peersProvider.notifier).refresh();
    if (!mounted) return;
    final peers = ref.read(peersProvider);
    final peer = peers.where((p) => p.nodeId == targetId).firstOrNull;
    if (peer != null) {
      await _openPeerDetails(context, ref, peer);
    }
  }

  Future<void> _openPairingSheet(BuildContext context, WidgetRef ref) async {
    final metrics = ref.read(UserConfigProviders.metrics).value;
    if (!(metrics?.hasSeenPairingNotice ?? false)) {
      final proceed = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: const Text("Before you pair"),
          content: const SingleChildScrollView(
            child: Text(
              "• Both devices must be on the same local Wi-Fi network (no cloud relay).\n"
              "• Local authentication is required to begin pairing on the receiving device.\n"
              "• Keep the Add peer sheet open on the receiving device (in Target or Dual mode) to accept pairing requests.\n"
              "• Nearby and Manual pairing require confirming a matching 6-digit code on both devices while unlocked (QR verifies directly).\n"
              "• Pairing verifies identity only and grants zero permissions.",
              style: TextStyle(fontSize: 15, height: 1.55),
            ),
          ),
          actions: [
            TextButton(onPressed: () => ctx.pop(false), child: const Text("Cancel")),
            FilledButton(onPressed: () => ctx.pop(true), child: const Text("Got it")),
          ],
        ),
      );
      if (proceed != true || !context.mounted) return;
      await ref.read(UserConfigProviders.metrics.notifier).markPairingNoticeSeen();
    }
    if (!context.mounted) return;
    final peersNotifier = ref.read(peersProvider.notifier);
    await showOfoOziBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (_) => const PairingWindowSheet(),
    );
    await peersNotifier.refresh();
  }

  Future<void> _openPeerDetails(BuildContext context, WidgetRef ref, PeerNode peer) {
    return openPeerDetailSheet(context, ref, peer);
  }

  @override
  Widget build(BuildContext context) {
    final peers = ref.watch(peersProvider);
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final onlineCount = peers.where((p) => p.status == NodeStatus.online).length;

    return AppPageScaffold(
      title: "Peers",
      actions: [
        Padding(
          padding: const EdgeInsets.only(right: AppThemeSpacing.sm),
          child: IconButton(
            key: const Key("peers_add_button"),
            tooltip: "Add peer",
            icon: const Icon(Icons.add_link_rounded, size: 30),
            constraints: const BoxConstraints.tightFor(width: 52, height: 52),
            onPressed: () => _openPairingSheet(context, ref),
          ),
        ),
      ],
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppThemeSpacing.xxs),
            child: Text(
              "$onlineCount of ${peers.length} reachable",
              style: theme.textTheme.labelLarge?.copyWith(color: scheme.onSurfaceVariant),
            ),
          ),
          const SizedBox(height: AppThemeSpacing.sm),
          Expanded(
            child: RefreshIndicator(
              onRefresh: () => ref.read(peersProvider.notifier).refresh(probe: true),
              child: peers.isEmpty
                  ? ListView(
                      physics: const AlwaysScrollableScrollPhysics(),
                      children: [
                        SizedBox(
                          height: MediaQuery.sizeOf(context).height * 0.55,
                          child: EmptyPeersState(onPairTap: () => _openPairingSheet(context, ref)),
                        ),
                      ],
                    )
                  : ListView.separated(
                      physics: const AlwaysScrollableScrollPhysics(),
                      itemCount: peers.length,
                      separatorBuilder: (_, _) => const SizedBox(height: AppThemeSpacing.sm),
                      itemBuilder: (context, index) {
                        final peer = peers[index];
                        return PeerNodeCard(
                          peer: peer,
                          onTap: () => _openPeerDetails(context, ref, peer),
                        );
                      },
                    ),
            ),
          ),
        ],
      ),
    );
  }
}
