import "package:freezed_annotation/freezed_annotation.dart";

part "home_summary.model.freezed.dart";

@freezed
abstract class HomeSummary with _$HomeSummary {
  const factory HomeSummary({
    required String activeTargetLabel,
    required int onlineNodes,
    required int totalNodes,
    required String lastAuditSummary,
    required bool auditChainIntact,
    required String triggerModeLabel,
    required String tierCeilingLabel,
    required int quickActionsCount,
  }) = _HomeSummary;
}
