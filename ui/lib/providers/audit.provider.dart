import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/models/audit.model.dart";
import "package:ofo_ozi/platform/local_auth.dart";
import "package:ofo_ozi/platform/local_notifications.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/utilities/app_logger.dart";

/// Distinct restricted-mode audit states kept separate for UI banners and notifications.
enum AuditHealthStatus { ok, unavailable, failed }

class AuditHealthNotifier extends Notifier<AuditHealthStatus> {
  @override
  AuditHealthStatus build() => AuditHealthStatus.ok;

  void updateFromVerification(String status, {required bool verified}) {
    final next = switch (status) {
      "Unavailable" => AuditHealthStatus.unavailable,
      "IntegrityAlert" => AuditHealthStatus.failed,
      _ => verified ? AuditHealthStatus.ok : AuditHealthStatus.failed,
    };
    if (next == state) return;
    state = next;
    switch (next) {
      case AuditHealthStatus.ok:
        LocalNotificationsService.clearAuditAlert();
      case AuditHealthStatus.unavailable:
        LocalNotificationsService.showAuditAlert(unavailable: true);
      case AuditHealthStatus.failed:
        LocalNotificationsService.showAuditAlert(unavailable: false);
    }
  }
}

final auditHealthProvider = NotifierProvider<AuditHealthNotifier, AuditHealthStatus>(
  AuditHealthNotifier.new,
);

class AuditFilterNotifier extends Notifier<AuditFilter> {
  @override
  AuditFilter build() => AuditFilter.all;

  void set(AuditFilter value) {
    state = value;
  }
}

final auditFilterProvider = NotifierProvider<AuditFilterNotifier, AuditFilter>(
  AuditFilterNotifier.new,
);

/// Selected inclusive tier range `(minTier, maxTier)` for the Audit Ledger filter (`0..=4`).
class AuditTierRangeNotifier extends Notifier<(int, int)> {
  @override
  (int, int) build() => (0, 4);

  void set(int minTier, int maxTier) {
    final lo = minTier.clamp(0, 4);
    final hi = maxTier.clamp(lo, 4);
    state = (lo, hi);
  }
}

final auditTierRangeProvider = NotifierProvider<AuditTierRangeNotifier, (int, int)>(
  AuditTierRangeNotifier.new,
);

class AuditRoleFilterNotifier extends Notifier<AuditRoleFilter> {
  @override
  AuditRoleFilter build() => AuditRoleFilter.all;

  void set(AuditRoleFilter value) {
    state = value;
  }
}

final auditRoleFilterProvider = NotifierProvider<AuditRoleFilterNotifier, AuditRoleFilter>(
  AuditRoleFilterNotifier.new,
);

class AuditTimeSortNotifier extends Notifier<AuditTimeSort> {
  @override
  AuditTimeSort build() => AuditTimeSort.newest;

  void set(AuditTimeSort value) {
    state = value;
  }
}

final auditTimeSortProvider = NotifierProvider<AuditTimeSortNotifier, AuditTimeSort>(
  AuditTimeSortNotifier.new,
);

class AuditTimeRangeNotifier extends Notifier<AuditTimeRange> {
  @override
  AuditTimeRange build() => AuditTimeRange.any;

  void set(AuditTimeRange value) {
    state = value;
  }
}

final auditTimeRangeProvider = NotifierProvider<AuditTimeRangeNotifier, AuditTimeRange>(
  AuditTimeRangeNotifier.new,
);

class AuditNotifier extends Notifier<AuditChainState> {
  static const int defaultPageSize = 50;
  static const int maxRetainedEntries = 500;

  @override
  AuditChainState build() => AuditChainState.empty();

  Future<void> verifyChain() async {
    final result = await ref.read(ofoBridgeProvider).verifyAuditChain();
    if (!ref.mounted) return;
    ref
        .read(auditHealthProvider.notifier)
        .updateFromVerification(result.status, verified: result.verified);
    state = state.copyWith(
      intact: result.verified,
      verifiedThroughSeq: result.tipSeq != null ? "#${result.tipSeq}" : state.verifiedThroughSeq,
      lastVerifiedLabel: result.verified
          ? "Verified just now"
          : (result.message ??
                (result.status == "Unavailable" ? "Audit log unavailable" : "Integrity error")),
    );
  }

  /// Archives the failed `audit.db` (never deletes evidence), starts a fresh signed hash
  /// chain, and records `audit.chain_rotated`. Requires fresh local authentication.
  Future<String> rotateAfterFailure() async {
    final bridge = ref.read(ofoBridgeProvider);
    final archivePath = await LocalAuthPlatform.runWithUnlock(
      bridge,
      bridge.rotateAuditAfterFailure,
    );
    if (!ref.mounted) return archivePath;
    await verifyChain();
    await loadFromBridge(reset: true);
    return archivePath;
  }

  Future<void> loadFromBridge({bool reset = false, int limit = defaultPageSize}) async {
    if (state.isLoadingMore) return;
    if (!reset && state.entries.isNotEmpty && !state.hasMore) return;

    final cursor = reset ? BigInt.zero : state.nextCursor;
    state = state.copyWith(isLoadingMore: true);

    try {
      final bridge = ref.read(ofoBridgeProvider);
      final page = await bridge.listAudit(cursor: cursor, limit: limit);
      if (!ref.mounted) return;
      if (page.entries.isEmpty) {
        state = state.copyWith(
          intact: page.integrityOk,
          hasMore: page.hasMore,
          nextCursor: page.nextCursor,
          isLoadingMore: false,
          lastVerifiedLabel: page.integrityMessage ?? state.lastVerifiedLabel,
        );
        return;
      }

      Map<String, int> tierByCap = const {};
      try {
        final caps = await bridge.listCapabilities();
        tierByCap = {for (final c in caps) c.id: c.tier};
      } catch (_) {
        // Fallback to 0 if catalog metadata is unavailable.
      }
      if (!ref.mounted) return;

      final localNodeIdHex = ref.read(nodeStatusProvider).nodeIdHex.toLowerCase();
      final mapped = page.entries.map((e) {
        final mode = e.actorMode.toLowerCase();
        final actorLabel = switch (mode) {
          "controller" => "Controller",
          "target" => "Target",
          _ =>
            (localNodeIdHex.isNotEmpty && e.actorNodeId.toLowerCase() == localNodeIdHex)
                ? "Target"
                : "Controller",
        };
        final unixMs = e.recordedAtUnixMs.toInt();
        final tsLabel = unixMs > 0 ? _formatWallTime(unixMs) : "${e.recordedAtBoottimeMs} ms";
        return AuditEntry(
          seqNum: e.seq,
          seq: "#${e.seq}",
          timestampLabel: tsLabel,
          recordedAtUnixMs: e.recordedAtUnixMs,
          peerName: e.actorNodeId,
          actorRole: actorLabel,
          action: e.capability,
          tier: tierByCap[e.capability] ?? 0,
          outcome: switch (e.statusCode) {
            // STATUS_UNSPECIFIED (0, used by internal records) and STATUS_OK (1)
            0 || 1 => AuditOutcome.executed,
            // STATUS_KILLED (6) and STATUS_KILL_PENDING_NON_INTERRUPTIBLE (7)
            6 || 7 => AuditOutcome.killed,
            // STATUS_FAILED (2), DENIED (3), CANCELLED (4), TIMED_OUT (5)
            _ => AuditOutcome.denied,
          },
          entryHashShort: _shortenHash(e.entryHash),
          prevHashShort: _shortenHash(e.prevHash),
          detail: "Payload digest: ${e.payloadDigest}",
        );
      });

      final merged = state.mergeEntries(mapped, replace: reset, maxEntries: maxRetainedEntries);
      final latestKey = merged.firstKey();
      state = state.copyWith(
        intact: page.integrityOk,
        entriesBySeq: merged,
        verifiedThroughSeq: latestKey != null ? merged[latestKey]!.seq : "—",
        nextCursor: page.nextCursor,
        hasMore: page.hasMore,
        isLoadingMore: false,
        lastVerifiedLabel: page.integrityMessage ?? "Just now",
      );
    } catch (error, stack) {
      AppLogger.error("audit.load", error, stack);
      if (ref.mounted) {
        state = state.copyWith(isLoadingMore: false);
      }
      rethrow;
    }
  }

  Future<String> exportLog() async {
    final result = await ref.read(ofoBridgeProvider).exportAuditLog();
    if (!result.verified) {
      return result.message ?? "Audit export refused: integrity check failed.";
    }
    return "Exported ${result.entryCount} audit entries.";
  }

  static String _formatWallTime(int unixMs) {
    final dt = DateTime.fromMillisecondsSinceEpoch(unixMs).toLocal();
    const months = [
      "January",
      "February",
      "March",
      "April",
      "May",
      "June",
      "July",
      "August",
      "September",
      "October",
      "November",
      "December",
    ];
    final hour12 = dt.hour % 12 == 0 ? 12 : dt.hour % 12;
    final period = dt.hour < 12 ? "AM" : "PM";
    final m = dt.minute.toString().padLeft(2, "0");
    final s = dt.second.toString().padLeft(2, "0");
    final day = dt.day;
    final suffix = (day >= 11 && day <= 13)
        ? "th"
        : switch (day % 10) {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
          };
    return "$hour12:$m:$s\u{00A0}$period · $day$suffix\u{00A0}${months[dt.month - 1]},\u{00A0}${dt.year}";
  }

  static String _shortenHash(String hash) {
    if (hash.length <= 9) return hash;
    return "${hash.substring(0, 4)}\u2026${hash.substring(hash.length - 4)}";
  }
}

final auditProvider = NotifierProvider<AuditNotifier, AuditChainState>(AuditNotifier.new);

final filteredAuditEntriesProvider = Provider<List<AuditEntry>>((ref) {
  final entries = ref.watch(auditProvider.select((s) => s.entries));
  final filter = ref.watch(auditFilterProvider);
  final tierRange = ref.watch(auditTierRangeProvider);
  final roleFilter = ref.watch(auditRoleFilterProvider);
  final timeSort = ref.watch(auditTimeSortProvider);
  final timeRange = ref.watch(auditTimeRangeProvider);

  final filtered = switch (filter) {
    AuditFilter.all => entries.toList(),
    AuditFilter.denied => entries.where((e) => e.outcome == AuditOutcome.denied).toList(),
    AuditFilter.kill =>
      entries.where((e) => e.tier == 9 || e.outcome == AuditOutcome.killed).toList(),
    AuditFilter.tierRange =>
      entries.where((e) => e.tier >= tierRange.$1 && e.tier <= tierRange.$2).toList(),
    AuditFilter.tier0 => entries.where((e) => e.tier == 0).toList(),
    AuditFilter.tier1 => entries.where((e) => e.tier == 1).toList(),
    AuditFilter.tier2 => entries.where((e) => e.tier == 2).toList(),
    AuditFilter.tier3 => entries.where((e) => e.tier == 3).toList(),
    AuditFilter.tier4 => entries.where((e) => e.tier == 4).toList(),
  };
  if (roleFilter == AuditRoleFilter.controller) {
    filtered.removeWhere((e) => e.actorRole.toLowerCase() != "controller");
  } else if (roleFilter == AuditRoleFilter.target) {
    filtered.removeWhere((e) => e.actorRole.toLowerCase() != "target");
  }
  final rangeWindow = timeRange.window;
  if (rangeWindow != null) {
    final cutoffMs = DateTime.now().subtract(rangeWindow).millisecondsSinceEpoch;
    filtered.removeWhere((e) => e.recordedAtUnixMs.toInt() < cutoffMs);
  }
  if (timeSort == AuditTimeSort.oldest) {
    filtered.sort((a, b) => a.seqNum.compareTo(b.seqNum));
  }
  return filtered;
});
