import "dart:async";

import "package:flutter/widgets.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/models/home_summary.model.dart";
import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/utilities/app_logger.dart";

const int _defaultProbeIntervalSecs = 10;

NodeMode _parsePeerMode(String raw) {
  return switch (raw.toLowerCase()) {
    "controller" => NodeMode.controller,
    "target" => NodeMode.target,
    _ => NodeMode.dual,
  };
}

String _formatLastSeen(BigInt unixMs, bool revoked) {
  if (revoked) return "Revoked";
  final ms = unixMs.toInt();
  if (ms <= 0) return "Unknown";
  final diff = DateTime.now().difference(DateTime.fromMillisecondsSinceEpoch(ms));
  if (diff.inSeconds < 60) return "Just now";
  if (diff.inMinutes < 60) return "${diff.inMinutes}m ago";
  if (diff.inHours < 24) return "${diff.inHours}h ago";
  return "${diff.inDays}d ago";
}

NodeStatus _resolvePeerStatus({
  required bool revoked,
  required BigInt lastSeenUnixMs,
  required bool? lastProbeReachable,
  required int probeIntervalSecs,
}) {
  if (revoked) return NodeStatus.offline;
  if (lastProbeReachable == false) return NodeStatus.offline;
  if (lastProbeReachable == true) return NodeStatus.online;
  final ms = lastSeenUnixMs.toInt();
  if (ms <= 0) return NodeStatus.idle;
  final ageSecs = DateTime.now().difference(DateTime.fromMillisecondsSinceEpoch(ms)).inSeconds;
  final onlineWindowSecs = (probeIntervalSecs * 2).clamp(15, 120);
  return ageSecs <= onlineWindowSecs ? NodeStatus.online : NodeStatus.idle;
}

PeerNode _peerFromDto(
  PeerDto dto, {
  bool? lastProbeReachable,
  BigInt? overrideLastSeenUnixMs,
  int probeIntervalSecs = _defaultProbeIntervalSecs,
}) {
  final idPreview = dto.nodeId.length > 8 ? dto.nodeId.substring(0, 8) : dto.nodeId;
  final effectiveLastSeen =
      (overrideLastSeenUnixMs != null && overrideLastSeenUnixMs > dto.lastSeenUnixMs)
      ? overrideLastSeenUnixMs
      : dto.lastSeenUnixMs;
  return PeerNode(
    nodeId: dto.nodeId,
    name: dto.name,
    platform: dto.platform.isNotEmpty ? dto.platform : "Unknown",
    mode: _parsePeerMode(dto.role),
    status: _resolvePeerStatus(
      revoked: dto.revoked,
      lastSeenUnixMs: effectiveLastSeen,
      lastProbeReachable: lastProbeReachable,
      probeIntervalSecs: probeIntervalSecs,
    ),
    isActiveTarget: dto.activeTarget,
    lastSeenLabel: _formatLastSeen(effectiveLastSeen, dto.revoked),
    keyPrefix: dto.phrase.isNotEmpty ? dto.phrase : idPreview,
    version: dto.version,
    controllerVersion: dto.controllerVersion,
    targetVersion: dto.targetVersion,
  );
}

class PeerNodesNotifier extends Notifier<List<PeerNode>> {
  final Map<String, bool> _probeReachable = {};
  final Map<String, BigInt> _lastSeenByPeer = {};
  Timer? _probeTimer;
  AppLifecycleListener? _lifecycle;
  bool _probing = false;
  bool _foreground = true;
  int _probeIntervalSecs = _defaultProbeIntervalSecs;

  @override
  List<PeerNode> build() {
    ref.onDispose(_disposeProbing);
    final (running, isController) = ref.watch(
      nodeStatusProvider.select((s) => (s.running, s.controllerRole)),
    );
    _disposeProbing();
    if (running) {
      Future.microtask(() => refresh(probe: isController));
      if (isController) {
        _setupProbing();
      }
    }
    return const [];
  }

  void _disposeProbing() {
    _probeTimer?.cancel();
    _probeTimer = null;
    _lifecycle?.dispose();
    _lifecycle = null;
  }

  void _setupProbing() {
    _lifecycle = AppLifecycleListener(
      onStateChange: (lifecycleState) {
        final isResumed = lifecycleState == AppLifecycleState.resumed;
        if (isResumed == _foreground) return;
        _foreground = isResumed;
        if (isResumed) {
          _scheduleProbeTimer();
          unawaited(probePeers());
        } else {
          _probeTimer?.cancel();
          _probeTimer = null;
        }
      },
    );
    _scheduleProbeTimer();
    unawaited(_syncProbeIntervalFromSettings());
  }

  Future<void> _syncProbeIntervalFromSettings() async {
    if (!ref.read(nodeStatusProvider).running) return;
    try {
      final settings = await ref.read(ofoBridgeProvider).getSettings();
      if (!ref.mounted) return;
      final match = settings.where((s) => s.name == "peer_probe_interval_secs").firstOrNull;
      if (match != null) {
        final clamped = match.value.clamp(1, 60);
        if (clamped != _probeIntervalSecs) {
          _probeIntervalSecs = clamped;
          if (_foreground) {
            _scheduleProbeTimer();
          }
        }
      }
    } catch (_) {
      // Keep default interval when settings cannot be read.
    }
  }

  void _scheduleProbeTimer() {
    _probeTimer?.cancel();
    if (!_foreground) return;
    _probeTimer = Timer.periodic(Duration(seconds: _probeIntervalSecs), (_) {
      if (!_foreground) return;
      unawaited(probePeers());
    });
  }

  Future<void> refresh({bool probe = false}) async {
    final status = ref.read(nodeStatusProvider);
    if (!status.running) return;
    try {
      final dtos = await ref.read(ofoBridgeProvider).listPeers();
      if (!ref.mounted) return;
      state = dtos
          .map(
            (dto) => _peerFromDto(
              dto,
              lastProbeReachable: _probeReachable[dto.nodeId],
              overrideLastSeenUnixMs: _lastSeenByPeer[dto.nodeId],
              probeIntervalSecs: _probeIntervalSecs,
            ),
          )
          .toList(growable: false);
    } catch (error, stack) {
      AppLogger.error("peers.refresh", error, stack);
      // Keep current list if the node is not yet started or unreachable.
    }
    if (probe && status.controllerRole) {
      await _syncProbeIntervalFromSettings();
      await probePeers();
    }
  }

  /// Sends authenticated 1-RTT `Noise_IK` `Ping`/`Pong` probes to all paired Peers
  /// (single-flight; Controller/Dual nodes only) and updates status + `lastSeenLabel`.
  Future<void> probePeers() async {
    final status = ref.read(nodeStatusProvider);
    if (!status.running || !status.controllerRole || _probing || state.isEmpty) return;
    _probing = true;
    try {
      final results = await ref.read(ofoBridgeProvider).probePeers();
      if (!ref.mounted) return;
      final byId = {for (final r in results) r.nodeId: r};
      for (final r in results) {
        _probeReachable[r.nodeId] = r.reachable;
        if (r.lastSeenUnixMs > BigInt.zero) {
          _lastSeenByPeer[r.nodeId] = r.lastSeenUnixMs;
        }
      }
      state = [
        for (final p in state)
          if (byId.containsKey(p.nodeId))
            p.copyWith(
              status: byId[p.nodeId]!.reachable ? NodeStatus.online : NodeStatus.offline,
              lastSeenLabel: _formatLastSeen(byId[p.nodeId]!.lastSeenUnixMs, false),
            )
          else
            p,
      ];
    } catch (error, stack) {
      AppLogger.error("peers.probe", error, stack);
    } finally {
      _probing = false;
    }
  }

  Future<void> setActiveTarget(String nodeId) async {
    final updated = await ref.read(ofoBridgeProvider).setActiveTarget(nodeId: nodeId);
    ref.read(nodeStatusProvider.notifier).set(updated);
    state = [for (final p in state) p.copyWith(isActiveTarget: p.nodeId == nodeId)];
  }

  Future<void> unpair(String nodeId) async {
    await ref.read(ofoBridgeProvider).revokePeer(nodeId: nodeId);
    _probeReachable.remove(nodeId);
    _lastSeenByPeer.remove(nodeId);
    state = state.where((p) => p.nodeId != nodeId).toList(growable: false);
  }

  Future<void> rename(String nodeId, String name) async {
    final trimmed = name.trim();
    await ref.read(ofoBridgeProvider).renamePeer(nodeId: nodeId, name: trimmed);
    state = [for (final p in state) p.nodeId == nodeId ? p.copyWith(name: trimmed) : p];
  }
}

final peersProvider = NotifierProvider<PeerNodesNotifier, List<PeerNode>>(PeerNodesNotifier.new);

final homeSummaryProvider = Provider<HomeSummary>((ref) {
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
});
