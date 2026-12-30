import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/models/home_summary.model.dart";
import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/providers/peer.provider.dart";

class HomeSummaryNotifier extends Notifier<HomeSummary> {
  @override
  HomeSummary build() {
    final peers = ref.watch(peersProvider);
    final online = peers.where((peer) => peer.status == NodeStatus.online).length;
    final active = peers.where((peer) => peer.isActiveTarget).firstOrNull;

    return HomeSummary(
      totalNodes: peers.length,
      onlineNodes: online,
      quickActionsCount: 0,
      activeTargetLabel: active?.name ?? "No active target",
      lastAuditSummary: "",
      auditChainIntact: false,
      triggerModeLabel: "Tap to speak",
      tierCeilingLabel: "Standard",
    );
  }
}

final homeSummaryProvider = NotifierProvider<HomeSummaryNotifier, HomeSummary>(
  HomeSummaryNotifier.new,
);
