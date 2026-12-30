import "package:flutter/material.dart";
import "package:go_router/go_router.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/models/authority.model.dart";
import "package:ofo_ozi/routes.dart";
import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

/// Reusable searchable, sortable, and paginated browser for [CapabilityDto] entries.
class CapabilitiesBrowser extends StatefulWidget {
  final List<CapabilityDto> capabilities;
  final bool loading;
  final int pageSize;
  final bool showAddPolicy;
  final ValueChanged<CapabilityDto>? onAddPolicy;
  final String? note;

  /// Optional map of `capabilityId -> grant` returned by a remote Target.
  final Map<String, String>? grantedPolicies;

  const CapabilitiesBrowser({
    super.key,
    required this.capabilities,
    this.loading = false,
    this.pageSize = 8,
    this.showAddPolicy = false,
    this.onAddPolicy,
    this.note,
    this.grantedPolicies,
  });

  @override
  State<CapabilitiesBrowser> createState() => _CapabilitiesBrowserState();
}

class _CapabilitiesBrowserState extends State<CapabilitiesBrowser> {
  final _searchCtrl = TextEditingController();
  CapabilitySort _sort = CapabilitySort.tier;
  int _page = 0;
  List<CapabilityDto> _filteredCaps = const [];

  @override
  void initState() {
    super.initState();
    _recomputeFiltered();
  }

  @override
  void didUpdateWidget(covariant CapabilitiesBrowser oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!identical(oldWidget.capabilities, widget.capabilities)) {
      _recomputeFiltered();
    }
  }

  @override
  void dispose() {
    _searchCtrl.dispose();
    super.dispose();
  }

  void _recomputeFiltered() {
    final query = _searchCtrl.text.trim().toLowerCase();
    final filtered = widget.capabilities.where((cap) {
      if (query.isEmpty) return true;
      return cap.id.toLowerCase().contains(query) ||
          cap.summary.toLowerCase().contains(query) ||
          cap.tierLabel.toLowerCase().contains(query) ||
          cap.utteranceTemplates.any((t) => t.toLowerCase().contains(query));
    }).toList();
    filtered.sort((a, b) {
      if (_sort == CapabilitySort.tier) {
        final t = a.tier.compareTo(b.tier);
        if (t != 0) return t;
      }
      return a.id.compareTo(b.id);
    });
    _filteredCaps = filtered;
  }

  Future<void> _openDetail(CapabilityDto cap) async {
    final action = await showOfoOziBottomSheet<CapabilityDetailAction>(
      context: context,
      isScrollControlled: true,
      builder: (_) => CapabilityDetailSheet(cap: cap, showAddPolicy: widget.showAddPolicy),
    );
    if (!mounted || action == null) return;
    switch (action) {
      case CapabilityDetailAddPolicy():
        widget.onAddPolicy?.call(cap);
      case CapabilityDetailTryCommand(:final command):
        context.goNamed(AppRoutes.home.name, queryParameters: {"cmd": command});
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    final caps = _filteredCaps;
    final pageCount = (caps.length / widget.pageSize).ceil().clamp(1, 999);
    final safePage = _page.clamp(0, pageCount - 1);
    final start = safePage * widget.pageSize;
    final end = (start + widget.pageSize).clamp(0, caps.length);
    final pageItems = caps.sublist(start, end);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (widget.note != null) ...[
          Text(
            widget.note!,
            style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
          ),
          const SizedBox(height: AppThemeSpacing.xs),
        ],
        Row(
          children: [
            Expanded(
              child: TextField(
                key: const Key("authority_capability_search"),
                controller: _searchCtrl,
                onChanged: (_) => setState(() {
                  _page = 0;
                  _recomputeFiltered();
                }),
                decoration: InputDecoration(
                  isDense: true,
                  prefixIcon: const Icon(Icons.search_rounded, size: 18),
                  hintText: "Search capabilities",
                  border: const OutlineInputBorder(),
                  suffixIcon: _searchCtrl.text.isEmpty
                      ? null
                      : IconButton(
                          icon: const Icon(Icons.close, size: 16),
                          onPressed: () => setState(() {
                            _searchCtrl.clear();
                            _page = 0;
                            _recomputeFiltered();
                          }),
                        ),
                ),
              ),
            ),
            const SizedBox(width: AppThemeSpacing.xs),
            SegmentedButton<CapabilitySort>(
              showSelectedIcon: false,
              segments: const [
                ButtonSegment(value: CapabilitySort.tier, label: Text("Tier")),
                ButtonSegment(value: CapabilitySort.alpha, label: Text("A–Z")),
              ],
              selected: {_sort},
              onSelectionChanged: (sel) => setState(() {
                _sort = sel.first;
                _page = 0;
                _recomputeFiltered();
              }),
            ),
          ],
        ),
        const SizedBox(height: AppThemeSpacing.xs),
        Expanded(
          child: widget.loading
              ? const Center(child: CircularProgressIndicator(strokeWidth: 2))
              : pageItems.isEmpty
              ? Center(
                  child: Text(
                    "No matching capabilities.",
                    style: theme.textTheme.bodyMedium?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                )
              : ListView.separated(
                  itemCount: pageItems.length,
                  separatorBuilder: (_, _) => const SizedBox(height: AppThemeSpacing.xs),
                  itemBuilder: (context, index) {
                    final cap = pageItems[index];
                    final grant = widget.grantedPolicies?[cap.id];
                    return AppSurfaceCard(
                      onTap: () => _openDetail(cap),
                      padding: const EdgeInsets.all(12),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Row(
                            children: [
                              Expanded(
                                child: AppMonoText(
                                  cap.id,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: theme.textTheme.labelLarge?.copyWith(
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                              ),
                              const SizedBox(width: AppThemeSpacing.xs),
                              AppStatusPill(
                                label: "T${cap.tier} · ${cap.tierLabel}",
                                tone: authorityTierTone(cap.tier),
                              ),
                            ],
                          ),
                          if (widget.grantedPolicies != null) ...[
                            const SizedBox(height: 4),
                            AppStatusPill(
                              label: grant ?? "Not granted",
                              tone: grant == null ? AppTone.neutral : authorityGrantTone(grant),
                            ),
                          ],
                          const SizedBox(height: 4),
                          Text(
                            cap.summary,
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.bodySmall?.copyWith(
                              color: scheme.onSurfaceVariant,
                            ),
                          ),
                        ],
                      ),
                    );
                  },
                ),
        ),
        if (pageCount > 1) ...[
          const SizedBox(height: AppThemeSpacing.xs),
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: [
              TextButton.icon(
                onPressed: safePage > 0 ? () => setState(() => _page = safePage - 1) : null,
                icon: const Icon(Icons.chevron_left_rounded, size: 18),
                label: const Text("Prev"),
              ),
              Text(
                "Page ${safePage + 1} of $pageCount",
                style: theme.textTheme.labelSmall?.copyWith(color: scheme.onSurfaceVariant),
              ),
              TextButton.icon(
                onPressed: safePage < pageCount - 1
                    ? () => setState(() => _page = safePage + 1)
                    : null,
                icon: const Icon(Icons.chevron_right_rounded, size: 18),
                label: const Text("Next"),
              ),
            ],
          ),
        ],
      ],
    );
  }
}

sealed class CapabilityDetailAction {
  const CapabilityDetailAction();
}

class CapabilityDetailAddPolicy extends CapabilityDetailAction {
  const CapabilityDetailAddPolicy();
}

class CapabilityDetailTryCommand extends CapabilityDetailAction {
  final String command;
  const CapabilityDetailTryCommand(this.command);
}

class CapabilityDetailSheet extends StatelessWidget {
  final CapabilityDto cap;
  final bool showAddPolicy;

  const CapabilityDetailSheet({super.key, required this.cap, this.showAddPolicy = false});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final requiresOtp = cap.minimumGrant == "verify";
    final defaultCommand = cap.utteranceTemplates.isNotEmpty
        ? cap.utteranceTemplates.first
        : cap.id;

    return AppSheetFrame(
      title: cap.id,
      description: cap.summary,
      child: SingleChildScrollView(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            AppSurfaceCard(
              padding: const EdgeInsets.all(AppThemeSpacing.sm),
              color: scheme.surfaceContainerLow,
              child: Column(
                children: [
                  _CapDetailRow(label: "Tier", value: "T${cap.tier} · ${cap.tierLabel}"),
                  const SizedBox(height: AppThemeSpacing.xs),
                  _CapDetailRow(label: "Minimum grant", value: cap.minimumGrant, mono: true),
                  const SizedBox(height: AppThemeSpacing.xs),
                  _CapDetailRow(label: "OTP required", value: requiresOtp ? "Yes" : "No"),
                ],
              ),
            ),
            if (cap.consequence != null && cap.consequence!.trim().isNotEmpty) ...[
              const SizedBox(height: AppThemeSpacing.sm),
              Text(
                cap.consequence!,
                style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
              ),
            ],
            if (cap.utteranceTemplates.isNotEmpty) ...[
              const SizedBox(height: AppThemeSpacing.sm),
              Text(
                "Command templates (tap to use on Home)",
                style: theme.textTheme.labelMedium?.copyWith(
                  color: scheme.onSurfaceVariant,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(height: 6),
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: cap.utteranceTemplates
                    .map(
                      (tpl) => ActionChip(
                        visualDensity: VisualDensity.compact,
                        label: AppMonoText(tpl, style: theme.textTheme.labelSmall),
                        onPressed: () => context.pop(CapabilityDetailTryCommand(tpl)),
                      ),
                    )
                    .toList(growable: false),
              ),
            ],
            const SizedBox(height: AppThemeSpacing.md),
            OutlinedButton.icon(
              key: const Key("capability_try_on_home_button"),
              onPressed: () => context.pop(CapabilityDetailTryCommand(defaultCommand)),
              icon: const Icon(Icons.keyboard_rounded, size: 18),
              label: const Text("Copy to Home keyboard"),
            ),
            if (showAddPolicy) ...[
              const SizedBox(height: AppThemeSpacing.xs),
              FilledButton.icon(
                onPressed: () => context.pop(const CapabilityDetailAddPolicy()),
                icon: const Icon(Icons.add_moderator_outlined, size: 18),
                label: const Text("Add grant for this capability"),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

class _CapDetailRow extends StatelessWidget {
  final String label;
  final String value;
  final bool mono;

  const _CapDetailRow({required this.label, required this.value, this.mono = false});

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
              ? AppMonoText(
                  value,
                  textAlign: TextAlign.end,
                  style: theme.textTheme.labelLarge?.copyWith(fontWeight: FontWeight.w600),
                )
              : Text(
                  value,
                  textAlign: TextAlign.end,
                  style: theme.textTheme.bodySmall?.copyWith(
                    color: scheme.onSurface,
                    fontWeight: FontWeight.w500,
                  ),
                ),
        ),
      ],
    );
  }
}
