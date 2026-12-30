import "package:freezed_annotation/freezed_annotation.dart";

part "node.model.freezed.dart";

enum NodeStatus {
  online("Online"),
  idle("Idle"),
  offline("Offline");

  final String label;

  const NodeStatus(this.label);
}

enum NodeMode {
  target("Target"),
  controller("Controller"),
  dual("Dual");

  final String label;

  const NodeMode(this.label);
}

@freezed
abstract class PeerNode with _$PeerNode {
  const factory PeerNode({
    required String nodeId,
    required String name,
    required String platform,
    required NodeMode mode,
    required NodeStatus status,
    required bool isActiveTarget,
    required String lastSeenLabel,
    required String keyPrefix,
    @Default("") String version,
    @Default("") String controllerVersion,
    @Default("") String targetVersion,
  }) = _PeerNode;
}
