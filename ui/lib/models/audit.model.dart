import "dart:collection";

enum AuditOutcome {
  executed("Executed"),
  confirmed("Confirmed"),
  denied("Denied"),
  killed("Killed");

  final String label;
  const AuditOutcome(this.label);
}

enum AuditFilter {
  all("All"),
  denied("Denied"),
  kill("T9"),
  tierRange("Tier"),
  tier0("T0"),
  tier1("T1"),
  tier2("T2"),
  tier3("T3"),
  tier4("T4");

  final String label;
  const AuditFilter(this.label);
}

enum AuditRoleFilter {
  all("All roles"),
  controller("Controller"),
  target("Target");

  final String label;
  const AuditRoleFilter(this.label);
}

enum AuditTimeSort {
  newest("Newest"),
  oldest("Oldest");

  final String label;
  const AuditTimeSort(this.label);
}

enum AuditTimeRange {
  any("All time", null),
  last1h("1h", Duration(hours: 1)),
  last6h("6h", Duration(hours: 6)),
  last1d("1d", Duration(days: 1)),
  last7d("7d", Duration(days: 7));

  final String label;
  final Duration? window;
  const AuditTimeRange(this.label, this.window);
}

class AuditEntry {
  final BigInt seqNum;
  final String seq;
  final String timestampLabel;
  final BigInt recordedAtUnixMs;
  final String peerName;
  final String actorRole;
  final String action;
  final int tier;
  final AuditOutcome outcome;
  final String entryHashShort;
  final String prevHashShort;
  final String detail;

  const AuditEntry({
    required this.seqNum,
    required this.seq,
    required this.timestampLabel,
    required this.recordedAtUnixMs,
    required this.peerName,
    required this.actorRole,
    required this.action,
    required this.tier,
    required this.outcome,
    required this.entryHashShort,
    required this.prevHashShort,
    required this.detail,
  });
}

/// Immutable audit-chain snapshot optimized for arbitrarily long paginated logs.
///
/// Entries are stored in a descending [SplayTreeMap] keyed by sequence number (`BigInt`) for
/// O(log n) deduplicated inserts across cursor fetches and deterministic newest-first order.
/// A cached unmodifiable [entries] list provides O(1) indexed access for `SliverList.builder`.
class AuditChainState {
  final bool intact;
  final String verifiedThroughSeq;
  final String lastVerifiedLabel;
  final SplayTreeMap<BigInt, AuditEntry> entriesBySeq;
  final List<AuditEntry> entries;
  final BigInt nextCursor;
  final bool hasMore;
  final bool isLoadingMore;

  AuditChainState({
    required this.intact,
    required this.verifiedThroughSeq,
    required this.lastVerifiedLabel,
    required SplayTreeMap<BigInt, AuditEntry> entriesBySeq,
    required this.nextCursor,
    required this.hasMore,
    this.isLoadingMore = false,
  }) : entriesBySeq = entriesBySeq,
       entries = List<AuditEntry>.unmodifiable(entriesBySeq.values);

  factory AuditChainState.empty() {
    return AuditChainState(
      intact: true,
      verifiedThroughSeq: "—",
      lastVerifiedLabel: "Not verified yet",
      entriesBySeq: SplayTreeMap<BigInt, AuditEntry>(_descendingSeq),
      nextCursor: BigInt.zero,
      hasMore: false,
      isLoadingMore: false,
    );
  }

  static int _descendingSeq(BigInt a, BigInt b) => b.compareTo(a);

  /// Creates a new descending map with [incoming] merged in without mutating existing state.
  /// When [maxEntries] is set, oldest entries beyond the cap are evicted from memory.
  SplayTreeMap<BigInt, AuditEntry> mergeEntries(
    Iterable<AuditEntry> incoming, {
    bool replace = false,
    int? maxEntries,
  }) {
    final map = SplayTreeMap<BigInt, AuditEntry>(_descendingSeq);
    if (!replace) {
      map.addAll(entriesBySeq);
    }
    for (final entry in incoming) {
      map[entry.seqNum] = entry;
    }
    if (maxEntries != null && maxEntries > 0) {
      while (map.length > maxEntries) {
        final oldest = map.lastKey();
        if (oldest == null) break;
        map.remove(oldest);
      }
    }
    return map;
  }

  AuditChainState copyWith({
    bool? intact,
    String? verifiedThroughSeq,
    String? lastVerifiedLabel,
    SplayTreeMap<BigInt, AuditEntry>? entriesBySeq,
    BigInt? nextCursor,
    bool? hasMore,
    bool? isLoadingMore,
  }) {
    return AuditChainState(
      intact: intact ?? this.intact,
      verifiedThroughSeq: verifiedThroughSeq ?? this.verifiedThroughSeq,
      lastVerifiedLabel: lastVerifiedLabel ?? this.lastVerifiedLabel,
      entriesBySeq: entriesBySeq ?? this.entriesBySeq,
      nextCursor: nextCursor ?? this.nextCursor,
      hasMore: hasMore ?? this.hasMore,
      isLoadingMore: isLoadingMore ?? this.isLoadingMore,
    );
  }
}
