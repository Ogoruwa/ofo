import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:go_router/go_router.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/platform/local_auth.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/peer.provider.dart";
import "package:ofo_ozi/utilities/app_feedback.dart";
import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

typedef AddGrantResult = ({List<GrantEntryDto> entries, String label, OtpEnrollmentDto? otp});

/// Opens the standalone Add Grant bottom sheet directly over the current route/sheet.
///
/// When [capabilities] or [existingGrants] is omitted, loads them via `OfoBridge` in parallel.
Future<AddGrantResult?> openAddGrantSheet(
  BuildContext context,
  WidgetRef ref, {
  List<CapabilityDto>? capabilities,
  List<GrantEntryDto>? existingGrants,
  String? initialCapability,
  String? initialControllerId,
}) async {
  final bridge = ref.read(ofoBridgeProvider);
  List<CapabilityDto> resolvedCaps;
  List<GrantEntryDto> resolvedGrants;
  try {
    final capsFuture = capabilities != null ? Future.value(capabilities) : bridge.listCapabilities();
    final grantsFuture = existingGrants != null ? Future.value(existingGrants) : bridge.listGrants();
    final results = await Future.wait<Object>([capsFuture, grantsFuture]);
    resolvedCaps = results[0] as List<CapabilityDto>;
    resolvedGrants = results[1] as List<GrantEntryDto>;
  } catch (error, stack) {
    AppLogger.error("add_grant.load", error, stack);
    if (context.mounted) {
      AppFeedback.showError(context, "Could not load capabilities.");
    }
    return null;
  }
  if (!context.mounted) return null;
  return showOfoOziBottomSheet<AddGrantResult>(
    context: context,
    isScrollControlled: true,
    builder: (_) => AddGrantSheet(
      capabilities: resolvedCaps,
      existingGrants: resolvedGrants,
      initialCapability: initialCapability,
      initialControllerId: initialControllerId,
    ),
  );
}

class AddGrantSheet extends ConsumerStatefulWidget {
  final List<CapabilityDto> capabilities;
  final List<GrantEntryDto> existingGrants;
  final String? initialCapability;
  final String? initialControllerId;

  const AddGrantSheet({
    super.key,
    required this.capabilities,
    this.existingGrants = const [],
    this.initialCapability,
    this.initialControllerId,
  });

  @override
  ConsumerState<AddGrantSheet> createState() => _AddGrantSheetState();
}

class _AddGrantSheetState extends ConsumerState<AddGrantSheet> {
  final _controllerIdCtrl = TextEditingController();
  final _labelCtrl = TextEditingController();
  final Set<String> _selectedCaps = {};

  // Precomputed indexes so tier/scope/chip toggles never re-filter or re-sort on every rebuild.
  late List<int> _tiers;
  late List<String> _scopes;
  late Map<int, List<String>> _capIdsByTier;
  late Map<String, List<String>> _capIdsByScope;
  late Map<String, CapabilityDto> _capById;
  late Map<String, Map<String, GrantEntryDto>> _existingByController;

  bool _prefilledInitialController = false;
  bool _busy = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    _rebuildCapabilityIndexes();
    _rebuildExistingGrantIndex();
    if (widget.initialControllerId != null && widget.initialControllerId!.trim().isNotEmpty) {
      _controllerIdCtrl.text = widget.initialControllerId!.trim();
      _applyPrefillForController(_controllerIdCtrl.text);
      _prefilledInitialController = true;
    }
    if (widget.initialCapability != null && widget.initialCapability!.trim().isNotEmpty) {
      _selectedCaps.add(widget.initialCapability!.trim());
    }
  }

  @override
  void didUpdateWidget(covariant AddGrantSheet oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!identical(oldWidget.capabilities, widget.capabilities)) {
      _rebuildCapabilityIndexes();
    }
    if (!identical(oldWidget.existingGrants, widget.existingGrants)) {
      _rebuildExistingGrantIndex();
    }
  }

  void _rebuildCapabilityIndexes() {
    final byId = <String, CapabilityDto>{};
    final byTier = <int, List<String>>{};
    final byScope = <String, List<String>>{};
    for (final cap in widget.capabilities) {
      byId[cap.id] = cap;
      (byTier[cap.tier] ??= []).add(cap.id);
      final scope = cap.id.split(".").first;
      (byScope[scope] ??= []).add(cap.id);
    }
    _capById = byId;
    _capIdsByTier = byTier;
    _capIdsByScope = byScope;
    _tiers = byTier.keys.toList()..sort();
    _scopes = byScope.keys.toList()..sort();
  }

  void _rebuildExistingGrantIndex() {
    final indexed = <String, Map<String, GrantEntryDto>>{};
    for (final entry in widget.existingGrants) {
      (indexed[entry.controllerNodeId] ??= {})[entry.capability] = entry;
    }
    _existingByController = indexed;
  }

  void _applyPrefillForController(String controllerId) {
    _selectedCaps.clear();
    final existing = _existingByController[controllerId];
    if (existing != null && existing.isNotEmpty) {
      _selectedCaps.addAll(existing.keys);
      final existingLabel = existing.values
          .map((e) => e.label.trim())
          .where((l) => l.isNotEmpty)
          .firstOrNull;
      _labelCtrl.text = existingLabel ?? "";
    } else {
      _labelCtrl.text = "";
    }
  }

  @override
  void dispose() {
    _controllerIdCtrl.dispose();
    _labelCtrl.dispose();
    super.dispose();
  }

  void _toggleGroup(List<String> ids) {
    if (ids.isEmpty) return;
    final allSelected = ids.every(_selectedCaps.contains);
    setState(() {
      if (allSelected) {
        _selectedCaps.removeAll(ids);
      } else {
        _selectedCaps.addAll(ids);
      }
    });
  }

  Future<void> _submit() async {
    final controllerId = _controllerIdCtrl.text.trim();
    final rawLabel = _labelCtrl.text.trim();
    final controllerPeer = ref
        .read(peersProvider)
        .where((p) => p.nodeId == controllerId)
        .firstOrNull;
    final defaultName = controllerPeer?.name.trim();
    final label = rawLabel.isNotEmpty
        ? rawLabel
        : (defaultName != null && defaultName.isNotEmpty)
        ? defaultName
        : formatShortId(controllerId);
    if (controllerId.isEmpty || _selectedCaps.isEmpty) {
      setState(() => _error = "Select a paired Controller and at least one capability.");
      return;
    }
    final bridge = ref.read(ofoBridgeProvider);
    final existingForPeer = _existingByController[controllerId] ?? const {};
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final entries = <GrantEntryDto>[];
      var needsOtp = false;
      final selectedSorted = _selectedCaps.toList()..sort();
      for (final capId in selectedSorted) {
        final meta = _capById[capId];
        final desiredGrant = meta?.minimumGrant ?? "confirm";
        final existing = existingForPeer[capId];
        // Skip unchanged existing grants to avoid redundant IPC calls / local auth prompts.
        // Changed labels update the existing row in place (PRIMARY KEY is controller_node_id + capability).
        if (existing != null &&
            existing.grant == desiredGrant &&
            existing.label.trim() == label) {
          entries.add(existing);
          continue;
        }
        final entry = await LocalAuthPlatform.runWithUnlock(
          bridge,
          () => bridge.setGrant(
            controllerId: controllerId,
            capability: capId,
            grant: desiredGrant,
            label: label,
          ),
        );
        entries.add(entry);
        if (existing == null && (meta?.minimumGrant ?? entry.grant) == "verify") {
          needsOtp = true;
        }
      }
      OtpEnrollmentDto? otp;
      if (needsOtp) {
        otp = await LocalAuthPlatform.runWithUnlock(
          bridge,
          () => bridge.enrollOtp(controllerNodeId: controllerId),
        );
      }
      if (!mounted) return;
      context.pop((entries: entries, label: label, otp: otp));
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = e.toString();
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final controllers = ref
        .watch(peersProvider)
        .where((p) => p.mode == NodeMode.controller || p.mode == NodeMode.dual)
        .toList(growable: false);
    final anyVerify = _selectedCaps.any((id) => _capById[id]?.minimumGrant == "verify");

    if (controllers.isNotEmpty && _controllerIdCtrl.text.trim().isEmpty) {
      _controllerIdCtrl.text = controllers.first.nodeId;
      if (!_prefilledInitialController) {
        _applyPrefillForController(controllers.first.nodeId);
        if (widget.initialCapability != null && widget.initialCapability!.trim().isNotEmpty) {
          _selectedCaps.add(widget.initialCapability!.trim());
        }
        _prefilledInitialController = true;
      }
    }

    final selectedControllerId = controllers.any((p) => p.nodeId == _controllerIdCtrl.text.trim())
        ? _controllerIdCtrl.text.trim()
        : (controllers.isNotEmpty ? controllers.first.nodeId : "");
    final selectedController = controllers
        .where((p) => p.nodeId == selectedControllerId)
        .firstOrNull;
    final defaultLabelHint = selectedController?.name.trim().isNotEmpty == true
        ? selectedController!.name
        : "Group label";
    final hasExistingForPeer = (_existingByController[selectedControllerId]?.isNotEmpty ?? false);

    return Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
      child: AppSheetFrame(
        title: hasExistingForPeer ? "Edit grants" : "Add grant",
        description:
            "Grant one or more capabilities to a paired Controller. Target enforcement still applies tiers, OTPs, and Kill.",
        footer: FilledButton.icon(
          key: const Key("authority_save_policy_button"),
          onPressed: (_busy || controllers.isEmpty || _selectedCaps.isEmpty) ? null : _submit,
          icon: Icon(
            hasExistingForPeer ? Icons.save_outlined : Icons.add_moderator_outlined,
            size: 18,
          ),
          label: Text(
            _busy
                ? "Saving…"
                : hasExistingForPeer
                ? (_selectedCaps.length <= 1 ? "Save Grant" : "Save ${_selectedCaps.length} Grants")
                : (_selectedCaps.length <= 1 ? "Add Grant" : "Add ${_selectedCaps.length} Grants"),
          ),
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (controllers.isEmpty)
              Text(
                "No paired Controllers yet. Pair a Controller or Dual device first.",
                style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
              )
            else
              DropdownButtonFormField<String>(
                key: const Key("authority_controller_dropdown"),
                initialValue: selectedControllerId,
                isExpanded: true,
                decoration: const InputDecoration(
                  labelText: "Paired Controller",
                  border: OutlineInputBorder(),
                ),
                items: controllers
                    .map((peer) {
                      return DropdownMenuItem<String>(
                        value: peer.nodeId,
                        child: Text(peer.name, overflow: TextOverflow.ellipsis),
                      );
                    })
                    .toList(growable: false),
                onChanged: _busy
                    ? null
                    : (value) {
                        if (value != null) {
                          setState(() {
                            _controllerIdCtrl.text = value;
                            _applyPrefillForController(value);
                          });
                        }
                      },
              ),
            const SizedBox(height: 12),
            Text(
              "Quick select by tier",
              style: theme.textTheme.labelSmall?.copyWith(color: scheme.onSurfaceVariant),
            ),
            const SizedBox(height: 6),
            SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: [
                  for (final tier in _tiers) ...[
                    FilterChip(
                      label: Text("T$tier"),
                      visualDensity: VisualDensity.compact,
                      selected: (_capIdsByTier[tier] ?? const []).isNotEmpty &&
                          (_capIdsByTier[tier] ?? const []).every(_selectedCaps.contains),
                      onSelected: _busy
                          ? null
                          : (_) => _toggleGroup(_capIdsByTier[tier] ?? const []),
                    ),
                    const SizedBox(width: 6),
                  ],
                ],
              ),
            ),
            const SizedBox(height: 10),
            Text(
              "Quick select by scope",
              style: theme.textTheme.labelSmall?.copyWith(color: scheme.onSurfaceVariant),
            ),
            const SizedBox(height: 6),
            SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: [
                  for (final scope in _scopes) ...[
                    FilterChip(
                      label: Text(scope),
                      visualDensity: VisualDensity.compact,
                      selected: (_capIdsByScope[scope] ?? const []).isNotEmpty &&
                          (_capIdsByScope[scope] ?? const []).every(_selectedCaps.contains),
                      onSelected: _busy
                          ? null
                          : (_) => _toggleGroup(_capIdsByScope[scope] ?? const []),
                    ),
                    const SizedBox(width: 6),
                  ],
                ],
              ),
            ),
            const SizedBox(height: 10),
            Row(
              children: [
                Expanded(
                  child: Text(
                    "Capabilities (${_selectedCaps.length} selected)",
                    style: theme.textTheme.labelSmall?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                ),
                if (_selectedCaps.isNotEmpty)
                  TextButton(
                    style: TextButton.styleFrom(
                      visualDensity: VisualDensity.compact,
                      padding: const EdgeInsets.symmetric(horizontal: 8),
                      minimumSize: Size.zero,
                    ),
                    onPressed: _busy ? null : () => setState(() => _selectedCaps.clear()),
                    child: const Text("Clear"),
                  ),
              ],
            ),
            const SizedBox(height: 6),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final cap in widget.capabilities)
                  FilterChip(
                    key: Key("authority_cap_chip_${cap.id}"),
                    label: Text(cap.id),
                    visualDensity: VisualDensity.compact,
                    selected: _selectedCaps.contains(cap.id),
                    onSelected: _busy
                        ? null
                        : (val) => setState(() {
                            if (val) {
                              _selectedCaps.add(cap.id);
                            } else {
                              _selectedCaps.remove(cap.id);
                            }
                          }),
                  ),
              ],
            ),
            const SizedBox(height: 12),
            TextField(
              key: const Key("authority_policy_label_field"),
              controller: _labelCtrl,
              decoration: InputDecoration(
                labelText: "Group label",
                hintText: defaultLabelHint,
                helperText: "Defaults to the controller's name.",
                border: const OutlineInputBorder(),
              ),
            ),
            if (anyVerify) ...[
              const SizedBox(height: 8),
              Text(
                "One or more selected capabilities require OTP verification (secret will be generated).",
                style: theme.textTheme.bodySmall?.copyWith(color: scheme.secondary),
              ),
            ],
            if (_error != null) ...[
              const SizedBox(height: 8),
              Text(_error!, style: theme.textTheme.bodySmall?.copyWith(color: scheme.error)),
            ],
          ],
        ),
      ),
    );
  }
}
