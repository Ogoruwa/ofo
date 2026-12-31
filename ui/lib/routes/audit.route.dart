import "package:flutter/material.dart";
import "package:flutter/services.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:go_router/go_router.dart";

import "package:ofo_ozi/models/audit.model.dart";
import "package:ofo_ozi/providers/audit.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

class AuditRoute extends ConsumerStatefulWidget {
  const AuditRoute({super.key});

  @override
  ConsumerState<AuditRoute> createState() => _AuditRouteState();
}

class _AuditRouteState extends ConsumerState<AuditRoute> {
  final ScrollController _scrollController = ScrollController();

  @override
  void initState() {
    super.initState();
    _scrollController.addListener(_onScroll);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || ref.read(controllerOnlyProvider)) return;
      ref.read(auditProvider.notifier).loadFromBridge(reset: true);
    });
  }

  @override
  void dispose() {
    _scrollController
      ..removeListener(_onScroll)
      ..dispose();
    super.dispose();
  }

  void _onScroll() {
    if (!_scrollController.hasClients) return;
    final position = _scrollController.position;
    if (position.pixels >= position.maxScrollExtent - 240) {
      final chain = ref.read(auditProvider);
      if (chain.hasMore && !chain.isLoadingMore) {
        ref.read(auditProvider.notifier).loadFromBridge();
      }
    }
  }

  Future<void> _openEntrySheet(BuildContext context, AuditEntry entry) async {
    await showOfoOziBottomSheet<void>(
      context: context,
      builder: (_) => _AuditEntrySheet(entry: entry),
    );
  }

  Future<void> _confirmRotateAfterFailure(BuildContext context) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text("Start a new audit chain?"),
        content: const Text(
          "The failed audit database will be preserved as an archive file (not deleted). "
          "A new signed hash chain will record that the previous chain failed and that you "
          "acknowledged it. Fresh local authentication is required.",
        ),
        actions: [
          TextButton(onPressed: () => ctx.pop(false), child: const Text("Cancel")),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: Theme.of(ctx).colorScheme.error,
              foregroundColor: Theme.of(ctx).colorScheme.onError,
            ),
            onPressed: () => ctx.pop(true),
            child: const Text("Authenticate & rotate"),
          ),
        ],
      ),
    );
    if (confirmed != true || !context.mounted) return;
    try {
      final archivePath = await ref.read(auditProvider.notifier).rotateAfterFailure();
      if (!context.mounted) return;
      ScaffoldMessenger.of(context)
        ..hideCurrentSnackBar()
        ..showSnackBar(
          SnackBar(content: Text("Previous chain archived to $archivePath. New chain started.")),
        );
    } catch (error, stack) {
      AppLogger.error("audit.rotate_after_failure", error, stack);
      if (!context.mounted) return;
      ScaffoldMessenger.of(context)
        ..hideCurrentSnackBar()
        ..showSnackBar(SnackBar(content: Text("Could not start new chain: $error")));
    }
  }

  @override
  Widget build(BuildContext context) {
    final controllerOnly = ref.watch(controllerOnlyProvider);
    if (controllerOnly) {
      return const _AuditRoleGatedView();
    }

    final chain = ref.watch(
      auditProvider.select(
        (s) => (
          intact: s.intact,
          verifiedThroughSeq: s.verifiedThroughSeq,
          lastVerifiedLabel: s.lastVerifiedLabel,
          isLoadingMore: s.isLoadingMore,
          hasEntries: s.entries.isNotEmpty,
        ),
      ),
    );
    final filtered = ref.watch(filteredAuditEntriesProvider);
    final filters = ref.watch(auditFiltersProvider);
    final filter = filters.filter;
    final roleFilter = filters.roleFilter;
    final timeSort = filters.timeSort;
    final timeRange = filters.timeRange;
    final auditHealth = ref.watch(auditHealthProvider);
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    return AppPageScaffold(
      title: "Audit Ledger",
      actions: [
        IconButton(
          icon: const Icon(Icons.verified_outlined),
          tooltip: "Verify hash chain",
          onPressed: () async {
            HapticFeedback.selectionClick();
            await ref.read(auditProvider.notifier).verifyChain();
            if (!context.mounted) return;
            final updated = ref.read(auditProvider);
            ScaffoldMessenger.of(context)
              ..hideCurrentSnackBar()
              ..showSnackBar(
                SnackBar(
                  content: Text(
                    updated.intact
                        ? "Verified through ${updated.verifiedThroughSeq}."
                        : updated.lastVerifiedLabel,
                  ),
                ),
              );
          },
        ),
        IconButton(
          icon: const Icon(Icons.ios_share_rounded),
          tooltip: "Export ledger",
          onPressed: () async {
            final msg = await ref.read(auditProvider.notifier).exportLog();
            if (!context.mounted) return;
            ScaffoldMessenger.of(context)
              ..hideCurrentSnackBar()
              ..showSnackBar(SnackBar(content: Text(msg)));
          },
        ),
      ],
      body: CustomScrollView(
        controller: _scrollController,
        physics: const ClampingScrollPhysics(),
        slivers: [
          SliverToBoxAdapter(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (auditHealth == AuditHealthStatus.failed) ...[
                  const SizedBox(height: AppThemeSpacing.sm),
                  AppSurfaceCard(
                    padding: const EdgeInsets.all(14),
                    borderColor: scheme.error,
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          "Previous chain failed its integrity check",
                          style: theme.textTheme.titleSmall?.copyWith(color: scheme.error),
                        ),
                        const SizedBox(height: AppThemeSpacing.xs),
                        Text(
                          "Commands remain refused until you authenticate locally, preserve "
                          "the failed database as an archive, and start a new chain.",
                          style: theme.textTheme.bodySmall,
                        ),
                        const SizedBox(height: AppThemeSpacing.sm),
                        FilledButton.icon(
                          style: FilledButton.styleFrom(
                            backgroundColor: scheme.error,
                            foregroundColor: scheme.onError,
                          ),
                          icon: const Icon(Icons.history_edu_rounded, size: 18),
                          label: const Text("Start new chain"),
                          onPressed: () => _confirmRotateAfterFailure(context),
                        ),
                      ],
                    ),
                  ),
                ],
                AppSurfaceCard(
                  padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
                  borderColor: chain.intact ? scheme.outlineVariant : scheme.error,
                  child: Row(
                    children: [
                      Icon(
                        chain.intact ? Icons.link_rounded : Icons.link_off_rounded,
                        size: 18,
                        color: chain.intact ? scheme.primary : scheme.error,
                      ),
                      const SizedBox(width: AppThemeSpacing.sm),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              chain.intact ? "Hash chain intact" : "Hash chain mismatch detected",
                              style: theme.textTheme.labelLarge?.copyWith(
                                color: chain.intact ? scheme.primary : scheme.error,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                            Text(
                              "Verified through ${chain.verifiedThroughSeq} · ${chain.lastVerifiedLabel}",
                              style: theme.textTheme.bodySmall?.copyWith(
                                color: scheme.onSurfaceVariant,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(height: AppThemeSpacing.sm),
                SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: Row(
                    children: [
                      for (final f in const [
                        AuditFilter.all,
                        AuditFilter.denied,
                        AuditFilter.tier0,
                        AuditFilter.tier1,
                        AuditFilter.tier2,
                        AuditFilter.tier3,
                        AuditFilter.tier4,
                        AuditFilter.kill,
                      ]) ...[
                        ChoiceChip(
                          label: Text(f.label),
                          labelPadding: const EdgeInsets.symmetric(horizontal: 6),
                          selected: filter == f,
                          visualDensity: VisualDensity.compact,
                          onSelected: (_) {
                            ref.read(auditFiltersProvider.notifier).setFilter(f);
                          },
                        ),
                        const SizedBox(width: AppThemeSpacing.xs),
                      ],
                    ],
                  ),
                ),
                const SizedBox(height: AppThemeSpacing.xs),
                SegmentedButton<AuditRoleFilter>(
                  key: const Key("audit_role_filter"),
                  showSelectedIcon: false,
                  segments: [
                    for (final r in AuditRoleFilter.values)
                      ButtonSegment(value: r, label: Text(r.label)),
                  ],
                  selected: {roleFilter},
                  onSelectionChanged: (sel) {
                    ref.read(auditFiltersProvider.notifier).setRoleFilter(sel.first);
                  },
                ),
                const SizedBox(height: AppThemeSpacing.xs),
                Row(
                  children: [
                    Expanded(
                      child: SingleChildScrollView(
                        scrollDirection: Axis.horizontal,
                        child: Row(
                          children: [
                            for (var i = 0; i < AuditTimeRange.values.length; i++) ...[
                              if (i > 0) const SizedBox(width: AppThemeSpacing.xs),
                              ChoiceChip(
                                label: Text(AuditTimeRange.values[i].label),
                                labelPadding: const EdgeInsets.symmetric(horizontal: 6),
                                selected: timeRange == AuditTimeRange.values[i],
                                visualDensity: VisualDensity.compact,
                                onSelected: (_) {
                                  ref
                                      .read(auditFiltersProvider.notifier)
                                      .setTimeRange(AuditTimeRange.values[i]);
                                },
                              ),
                            ],
                          ],
                        ),
                      ),
                    ),
                    const SizedBox(width: AppThemeSpacing.xs),
                    ActionChip(
                      key: const Key("audit_time_sort_chip"),
                      visualDensity: VisualDensity.compact,
                      avatar: Icon(
                        timeSort == AuditTimeSort.newest
                            ? Icons.arrow_downward_rounded
                            : Icons.arrow_upward_rounded,
                        size: 16,
                      ),
                      label: Text(timeSort.label),
                      onPressed: () {
                        final next = timeSort == AuditTimeSort.newest
                            ? AuditTimeSort.oldest
                            : AuditTimeSort.newest;
                        ref.read(auditFiltersProvider.notifier).setTimeSort(next);
                      },
                    ),
                  ],
                ),
                const SizedBox(height: AppThemeSpacing.sm),
              ],
            ),
          ),
          if (filtered.isEmpty && !chain.isLoadingMore)
            SliverFillRemaining(
              hasScrollBody: false,
              child: Center(
                child: Text(
                  !chain.hasEntries
                      ? "No audit entries recorded yet."
                      : "No matching audit entries.",
                  style: theme.textTheme.bodyMedium?.copyWith(color: scheme.onSurfaceVariant),
                ),
              ),
            )
          else
            SliverList.builder(
              itemCount: filtered.length,
              itemBuilder: (context, index) {
                final entry = filtered[index];
                return Padding(
                  padding: const EdgeInsets.only(bottom: AppThemeSpacing.xs),
                  child: _AuditEntryCard(
                    entry: entry,
                    onTap: () => _openEntrySheet(context, entry),
                  ),
                );
              },
            ),
          if (chain.isLoadingMore)
            const SliverToBoxAdapter(
              child: Padding(
                padding: EdgeInsets.symmetric(vertical: AppThemeSpacing.md),
                child: Center(child: CircularProgressIndicator(strokeWidth: 2)),
              ),
            ),
        ],
      ),
    );
  }
}

class _AuditRoleGatedView extends StatelessWidget {
  const _AuditRoleGatedView();

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    return AppPageScaffold(
      title: "Audit Ledger",
      body: Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.lock_outline_rounded, size: 36, color: scheme.onSurfaceVariant),
            const SizedBox(height: AppThemeSpacing.sm),
            Text(
              "Not available on controller-only Nodes.",
              textAlign: TextAlign.center,
              style: theme.textTheme.bodyMedium?.copyWith(color: scheme.onSurfaceVariant),
            ),
          ],
        ),
      ),
    );
  }
}

class _AuditEntryCard extends StatelessWidget {
  final AuditEntry entry;
  final VoidCallback onTap;

  const _AuditEntryCard({required this.entry, required this.onTap});

  AppTone _outcomeTone() {
    return switch (entry.outcome) {
      AuditOutcome.killed => AppTone.crimson,
      AuditOutcome.denied => AppTone.amber,
      AuditOutcome.confirmed => AppTone.cool,
      AuditOutcome.executed => AppTone.green,
    };
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    return AppSurfaceCard(
      onTap: onTap,
      borderColor: entry.outcome == AuditOutcome.killed ? scheme.error : scheme.outlineVariant,
      padding: const EdgeInsets.all(14),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(
                child: AppTabularText(
                  "${entry.seq} · ${entry.timestampLabel}",
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.labelSmall?.copyWith(color: scheme.onSurfaceVariant),
                ),
              ),
              const SizedBox(width: AppThemeSpacing.xs),
              AppStatusPill(label: "T${entry.tier} · ${entry.outcome.label}", tone: _outcomeTone()),
            ],
          ),
          const SizedBox(height: 6),
          Text(
            entry.action,
            style: theme.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w600),
          ),
          const SizedBox(height: 4),
          Row(
            children: [
              Expanded(
                child: Text(
                  "${entry.peerName} · ${entry.actorRole}",
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                ),
              ),
              const SizedBox(width: AppThemeSpacing.xs),
              AppMonoText(
                entry.entryHashShort,
                style: theme.textTheme.labelSmall?.copyWith(color: scheme.onSurfaceVariant),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _AuditEntrySheet extends StatelessWidget {
  final AuditEntry entry;

  const _AuditEntrySheet({required this.entry});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    Widget kv(String label, String value, {bool mono = false, bool copyable = false}) {
      final valueStyle = theme.textTheme.labelMedium?.copyWith(
        fontWeight: FontWeight.w600,
        color: scheme.onSurface,
      );
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 5),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(label, style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant)),
            const SizedBox(width: AppThemeSpacing.sm),
            Expanded(
              child: mono
                  ? AppPeerIdText(
                      value,
                      textAlign: TextAlign.end,
                      crossAxisAlignment: CrossAxisAlignment.end,
                      style: valueStyle,
                    )
                  : AppTabularText(value, textAlign: TextAlign.end, style: valueStyle),
            ),
            if (copyable) ...[
              const SizedBox(width: 6),
              InkWell(
                borderRadius: const BorderRadius.all(Radius.circular(6)),
                onTap: () {
                  Clipboard.setData(ClipboardData(text: value));
                  ScaffoldMessenger.of(context)
                    ..hideCurrentSnackBar()
                    ..showSnackBar(SnackBar(content: Text("$label copied.")));
                },
                child: Padding(
                  padding: const EdgeInsets.all(2),
                  child: Icon(Icons.copy_rounded, size: 15, color: scheme.onSurfaceVariant),
                ),
              ),
            ],
          ],
        ),
      );
    }

    return AppSheetFrame(
      title: entry.action,
      description: entry.detail,
      child: SingleChildScrollView(
        child: Container(
          padding: const EdgeInsets.all(AppThemeSpacing.sm),
          decoration: BoxDecoration(
            color: scheme.surfaceContainerLow,
            borderRadius: const BorderRadius.all(Radius.circular(10)),
            border: Border.all(color: scheme.outlineVariant),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              kv("Sequence", entry.seq),
              kv("Timestamp", entry.timestampLabel),
              kv("Peer", entry.peerName, mono: true, copyable: true),
              kv("Actor", entry.actorRole),
              kv("Tier", "Tier ${entry.tier}"),
              kv("Outcome", entry.outcome.label),
              kv("Prev hash", entry.prevHashShort, mono: true),
              kv("Entry hash", entry.entryHashShort, mono: true),
            ],
          ),
        ),
      ),
    );
  }
}
