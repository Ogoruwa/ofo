import "dart:async";
import "dart:convert";
import "dart:io";

import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:flutter_zxing/scanner.dart";
import "package:go_router/go_router.dart";
import "package:qr_flutter/qr_flutter.dart";

import "package:ofo_ozi/models/notification_settings.model.dart";
import "package:ofo_ozi/platform/android_ble.dart";
import "package:ofo_ozi/platform/local_auth.dart";
import "package:ofo_ozi/platform/local_notifications.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/providers/peer.provider.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";
import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

enum _PairingTab { qr, nearby, manual }

class PairingWindowSheet extends ConsumerStatefulWidget {
  const PairingWindowSheet({super.key, this.initialAddr, this.initialPeerName});

  final String? initialAddr;
  final String? initialPeerName;

  @override
  ConsumerState<PairingWindowSheet> createState() => _PairingWindowSheetState();
}

class _PairingWindowSheetState extends ConsumerState<PairingWindowSheet> {
  Timer? _timer;
  final ValueNotifier<int> _remainingSeconds = ValueNotifier<int>(90);
  _PairingTab _tab = _PairingTab.qr;
  bool _scanningQr = false;
  bool _joining = false;
  bool _pendingSas = false;
  bool _confirming = false;
  bool _didConfirmSas = false;
  bool _discovering = false;
  bool _bleStarted = false;
  List<String> _rawEntries = const [];
  String? _bleNote;
  String? _peerDisplayId;
  String? _qrPayload;
  String? _sasCode;
  String? _error;
  String? _initialLastPeerId;
  bool _capturedInitialLastPeer = false;
  bool _closingOnSuccess = false;
  bool _polling = false;
  bool _pairingInitialized = false;

  final TextEditingController _qrInputCtrl = TextEditingController();
  final TextEditingController _manualAddrCtrl = TextEditingController();
  final TextEditingController _manualNameCtrl = TextEditingController();
  final ScannerController _scannerCtrl = ScannerController(formats: {BarcodeFormat.qrCode});

  @override
  void initState() {
    super.initState();
    final addr = widget.initialAddr?.trim();
    final initFuture = () async {
      // Capture `lastPeerDisplayId` before opening/joining pairing so a fast completion
      // cannot overwrite `_initialLastPeerId` on the first poll and suppress the notification.
      try {
        final baseline = await ref.read(ofoBridgeProvider).pairStatus();
        if (mounted && !_capturedInitialLastPeer) {
          _capturedInitialLastPeer = true;
          _initialLastPeerId = baseline.lastPeerDisplayId;
        }
      } catch (_) {}
      if (!mounted) return;
      if (addr != null && addr.isNotEmpty) {
        _tab = _PairingTab.manual;
        _manualAddrCtrl.text = addr;
        _manualNameCtrl.text = widget.initialPeerName?.trim() ?? "";
        await _joinManually();
      } else {
        await _startQrWindow();
      }
    }();
    initFuture.whenComplete(() {
      if (mounted) _pairingInitialized = true;
    });
    _timer = Timer.periodic(const Duration(seconds: 1), (timer) {
      if (!mounted) return;
      final current = _remainingSeconds.value;
      final next = current > 0 ? current - 1 : 0;
      if (next != current) {
        _remainingSeconds.value = next;
      }
      if (next == 0) {
        timer.cancel();
        if (_pairingInitialized) {
          unawaited(_pollPairingStatus());
        }
      } else if (_pairingInitialized && (_joining || next % 2 == 0)) {
        _pollPairingStatus();
      }
    });
  }

  Future<void> _pollPairingStatus() async {
    if (_polling) return;
    _polling = true;
    try {
      final status = await ref.read(ofoBridgeProvider).pairStatus();
      if (!mounted) return;
      if (!_capturedInitialLastPeer) {
        _capturedInitialLastPeer = true;
        _initialLastPeerId = status.lastPeerDisplayId;
      }
      if (status.lastError != null && status.lastError!.isNotEmpty) {
        if (status.lastError != _error) {
          AppLogger.error("pairing.status", status.lastError!);
        }
        setState(() {
          _joining = false;
          _pendingSas = false;
          _error = status.lastError;
        });
        return;
      }
      if (status.pendingSas) {
        if (status.pendingSas != _pendingSas || status.sasCode != _sasCode || _joining) {
          setState(() {
            _joining = false;
            _pendingSas = true;
            _peerDisplayId = status.peerDisplayId;
            if (status.sasCode != null && status.sasCode!.isNotEmpty) {
              _sasCode = status.sasCode;
            }
          });
        }
        return;
      }
      final newPeerId = status.lastPeerDisplayId;
      final completed =
          !status.active &&
          newPeerId != null &&
          newPeerId.isNotEmpty &&
          (_didConfirmSas ||
              newPeerId != _initialLastPeerId ||
              (_joining && _tab == _PairingTab.qr));
      if (completed && !_closingOnSuccess) {
        _closingOnSuccess = true;
        setState(() => _joining = false);
        await ref.read(peersProvider.notifier).refresh();
        final notifEnabled = ref
            .read(UserConfigProviders.notifications.notifier)
            .isEnabled(NotificationEventType.newPeer);
        if (notifEnabled) {
          final peers = ref.read(peersProvider);
          final matched = peers
              .where((p) => p.nodeId == newPeerId || p.nodeId == _peerDisplayId)
              .firstOrNull;
          final label =
              matched?.name ??
              ((_peerDisplayId != null && _peerDisplayId!.isNotEmpty)
                  ? _peerDisplayId!
                  : newPeerId);
          unawaited(LocalNotificationsService.showNewPeer(peerLabel: label, peerNodeId: newPeerId));
        }
        if (mounted) context.pop();
        return;
      }
      if (status.pendingSas != _pendingSas || status.sasCode != _sasCode) {
        setState(() {
          _pendingSas = status.pendingSas;
          _peerDisplayId = status.peerDisplayId;
          if (status.sasCode != null && status.sasCode!.isNotEmpty) {
            _sasCode = status.sasCode;
          }
        });
      }
    } catch (error, stack) {
      AppLogger.error("pairing.poll", error, stack);
    } finally {
      _polling = false;
    }
  }

  Future<void> _startQrWindow() async {
    setState(() {
      _tab = _PairingTab.qr;
      _scanningQr = false;
      _pendingSas = false;
      _peerDisplayId = null;
      _error = null;
    });
    try {
      final bridge = ref.read(ofoBridgeProvider);
      final result = await LocalAuthPlatform.runWithUnlock(
        bridge,
        () => bridge.pairStart(pattern: "qr", peerName: "", addr: "", qrPayload: ""),
      );
      if (!mounted) return;
      setState(() {
        _remainingSeconds.value = result.timeoutSecs;
        _qrPayload = result.qrPayload;
        _sasCode = result.sasCode;
        _pendingSas = result.pendingSas;
        _peerDisplayId = result.peerDisplayId;
      });
    } catch (e, stack) {
      AppLogger.error("pairing.start_qr", e, stack);
      if (!mounted) return;
      setState(() => _error = e.toString());
    }
  }

  Future<void> _ensureShortCodeWindow() async {
    if (!ref.read(nodeStatusProvider).targetRole) return;
    try {
      final bridge = ref.read(ofoBridgeProvider);
      final result = await LocalAuthPlatform.runWithUnlock(
        bridge,
        () => bridge.pairStart(pattern: "short_code", peerName: "", addr: "", qrPayload: ""),
      );
      if (!mounted) return;
      setState(() {
        _remainingSeconds.value = result.timeoutSecs;
        _sasCode = result.sasCode;
        _pendingSas = result.pendingSas;
        _peerDisplayId = result.peerDisplayId;
      });
    } catch (e, stack) {
      AppLogger.error("pairing.start_short_code", e, stack);
      if (!mounted) return;
      setState(() => _error = e.toString());
    }
  }

  Future<void> _openNearbyTab() async {
    setState(() {
      _tab = _PairingTab.nearby;
      _scanningQr = false;
      _error = null;
    });
    await _ensureShortCodeWindow();
    if (!mounted) return;
    if (!_bleStarted && AndroidBleDiscovery.isSupportedPlatform) {
      _bleStarted = true;
      try {
        final supported = await AndroidBleDiscovery.isSupported();
        if (!supported) {
          if (mounted) {
            setState(() => _bleNote = "Bluetooth off — using Wi-Fi only.");
          }
        } else {
          final bridge = ref.read(ofoBridgeProvider);
          final hasPerm =
              await AndroidBleDiscovery.hasScanPermission() ||
              await AndroidBleDiscovery.requestPermissions();
          if (hasPerm) {
            await AndroidBleDiscovery.startScan(bridge);
          } else {
            final needsLocation = await AndroidBleDiscovery.requiresLocationForScan();
            if (mounted) {
              setState(() {
                _bleNote = needsLocation
                    ? "Bluetooth off — using Wi-Fi only. Android 6–11 requires Location solely for BLE scanning."
                    : "Bluetooth off — using Wi-Fi only.";
              });
            }
          }
        }
      } catch (e, stack) {
        AppLogger.error("pairing.ble_init", e, stack);
      }
    }
    await _scanNearby();
  }

  Future<void> _scanNearby() async {
    setState(() {
      _discovering = true;
      _error = null;
    });
    try {
      final list = await ref.read(ofoBridgeProvider).listDiscoveredEndpoints();
      if (!mounted) return;
      setState(() {
        _rawEntries = list;
        _discovering = false;
      });
    } catch (err, stack) {
      AppLogger.error("pairing.scan", err, stack);
      if (!mounted) return;
      setState(() {
        _error = err.toString();
        _discovering = false;
      });
    }
  }

  Future<void> _joinWithQr(String payload) async {
    if (_joining) return;
    final trimmed = payload.trim();
    if (trimmed.isEmpty) return;
    setState(() => _error = null);
    try {
      final result = await ref
          .read(ofoBridgeProvider)
          .pairStart(pattern: "qr", peerName: "", addr: "", qrPayload: trimmed);
      if (!result.pendingSas && result.message.isNotEmpty) {
        AppLogger.info("pairing.join_qr", result.message);
      }
      if (!mounted) return;
      setState(() {
        _remainingSeconds.value = result.timeoutSecs;
        _scanningQr = false;
        _joining = !result.pendingSas;
        _pendingSas = result.pendingSas;
        _peerDisplayId = result.peerDisplayId;
        _sasCode = result.sasCode;
      });
      await _pollPairingStatus();
    } catch (e, stack) {
      AppLogger.error("pairing.join_qr", e, stack);
      if (!mounted) return;
      setState(() {
        _joining = false;
        _error = e.toString();
      });
    }
  }

  Future<void> _joinAddress(String addr, String name) async {
    _manualAddrCtrl.text = addr;
    _manualNameCtrl.text = name;
    await _joinManually();
  }

  static const int _defaultPeerPort = 15615;

  String _normalizePeerAddr(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) return "";
    if (trimmed.startsWith("[")) {
      return trimmed.contains("]:") ? trimmed : "$trimmed:$_defaultPeerPort";
    }
    final firstColon = trimmed.indexOf(":");
    if (firstColon == -1) {
      return "$trimmed:$_defaultPeerPort";
    }
    final lastColon = trimmed.lastIndexOf(":");
    if (firstColon != lastColon) {
      // Unbracketed IPv6 literal without port.
      return "[$trimmed]:$_defaultPeerPort";
    }
    return trimmed;
  }

  Future<void> _joinManually() async {
    final rawAddr = _manualAddrCtrl.text.trim();
    if (rawAddr.isEmpty) {
      setState(() => _error = "Enter a peer IP address.");
      return;
    }
    final addr = _normalizePeerAddr(rawAddr);
    setState(() => _error = null);
    try {
      final result = await ref
          .read(ofoBridgeProvider)
          .pairStart(
            pattern: "short_code",
            peerName: _manualNameCtrl.text.trim(),
            addr: addr,
            qrPayload: "",
          );
      if (!mounted) return;
      setState(() {
        _remainingSeconds.value = result.timeoutSecs;
        _scanningQr = false;
        _joining = !result.pendingSas;
        _pendingSas = result.pendingSas;
        _peerDisplayId = result.peerDisplayId;
        _sasCode = result.sasCode;
      });
      await _pollPairingStatus();
    } catch (e, stack) {
      AppLogger.error("pairing.join_manual", e, stack);
      if (!mounted) return;
      setState(() {
        _joining = false;
        _error = e.toString();
      });
    }
  }

  Future<void> _confirmPairing(bool accepted) async {
    if (_confirming) return;
    setState(() => _confirming = true);
    try {
      final bridge = ref.read(ofoBridgeProvider);
      final peersNotifier = ref.read(peersProvider.notifier);
      await LocalAuthPlatform.runWithUnlock(bridge, () => bridge.pairConfirm(accepted: accepted));
      if (!mounted) return;
      if (accepted) {
        // Keep the sheet open until `_pollPairingStatus` observes the final completed peer
        // so the initiator refreshes `peersProvider` after the peer is persisted, not before.
        setState(() {
          _didConfirmSas = true;
          _pendingSas = false;
          _joining = true;
          _confirming = false;
        });
        await _pollPairingStatus();
        return;
      }
      await peersNotifier.refresh();
      if (mounted) context.pop();
    } catch (e, stack) {
      AppLogger.error("pairing.confirm", e, stack);
      if (!mounted) return;
      setState(() {
        _confirming = false;
        _error = e.toString();
      });
    }
  }

  Future<void> _cancelPairing() async {
    try {
      await ref.read(ofoBridgeProvider).pairCancel();
    } catch (error, stack) {
      AppLogger.error("pairing.cancel", error, stack);
    }
    if (!mounted) return;
    _qrInputCtrl.clear();
    _manualAddrCtrl.clear();
    _manualNameCtrl.clear();
    setState(() {
      _scanningQr = false;
      _joining = false;
      _pendingSas = false;
      _confirming = false;
      _didConfirmSas = false;
      _closingOnSuccess = false;
      _peerDisplayId = null;
      _sasCode = null;
      _error = null;
    });
    context.pop();
  }

  List<String> _decodeQrLanAddrs(String? qrPayload) {
    final raw = qrPayload?.trim() ?? "";
    if (!raw.startsWith("ofo:1:")) return const [];
    try {
      final bytes = base64Url.decode(base64Url.normalize(raw.substring(6)));
      if (bytes.length < 65) return const [];
      final count = bytes[64].clamp(0, 16);
      var offset = 65;
      final addrs = <String>[];
      for (var i = 0; i < count; i++) {
        if (offset >= bytes.length) break;
        final family = bytes[offset++];
        if (family == 4) {
          if (offset + 6 > bytes.length) break;
          final ip = InternetAddress.fromRawAddress(bytes.sublist(offset, offset + 4));
          final port = (bytes[offset + 4] << 8) | bytes[offset + 5];
          offset += 6;
          addrs.add("${ip.address}:$port");
        } else if (family == 6) {
          if (offset + 18 > bytes.length) break;
          final ip = InternetAddress.fromRawAddress(bytes.sublist(offset, offset + 16));
          final port = (bytes[offset + 16] << 8) | bytes[offset + 17];
          offset += 18;
          addrs.add("[${ip.address}]:$port");
        } else {
          break;
        }
      }
      return addrs;
    } catch (_) {
      return const [];
    }
  }

  List<({String addr, String label, bool pairingOpen})> _dedupAndFilter(
    List<String> rawEntries, {
    required String? selfListenAddr,
    required String selfDisplayId,
    required String selfShortId,
    required String selfPhrase,
    String? selfMdnsLabel,
  }) {
    final selfPort = selfListenAddr?.split(":").last;
    final byAddr = <String, ({String addr, String label, bool pairingOpen})>{};
    for (final raw in rawEntries) {
      final parts = raw.split("|");
      final addr = (parts.isNotEmpty ? parts[0] : raw).trim();
      if (addr.isEmpty) continue;
      final label = parts.length > 1 ? parts[1].trim() : "";
      final pairingOpen = parts.length > 2 && parts[2].trim() == "open";

      final isSelfAddr =
          selfListenAddr != null &&
          selfListenAddr.isNotEmpty &&
          (addr == selfListenAddr ||
              ((selfListenAddr.startsWith("0.0.0.0:") || selfListenAddr.startsWith("[::]:")) &&
                  selfPort != null &&
                  addr.endsWith(":$selfPort") &&
                  (label == selfDisplayId || label == selfShortId)));
      final mdnsLabel = selfMdnsLabel?.trim() ?? "";
      final isSelfLabel =
          label.isNotEmpty &&
          (label == selfDisplayId ||
              label == selfShortId ||
              label == selfPhrase ||
              (mdnsLabel.isNotEmpty && label.toLowerCase() == mdnsLabel.toLowerCase()));
      if (isSelfAddr || isSelfLabel) continue;

      // Deduplicate by ephemeral mDNS label so a multi-interface peer appears once
      // (preferring routable IPv4/non-link-local addresses over fe80::).
      final isLinkLocal = addr.toLowerCase().startsWith("[fe80:");
      final key = label.isNotEmpty ? "label:${label.toLowerCase()}" : "addr:${addr.toLowerCase()}";
      final existing = byAddr[key];
      if (existing == null) {
        byAddr[key] = (addr: addr, label: label, pairingOpen: pairingOpen);
      } else {
        final existingIsLinkLocal = existing.addr.toLowerCase().startsWith("[fe80:");
        final preferNew = existingIsLinkLocal && !isLinkLocal;
        byAddr[key] = (
          addr: preferNew ? addr : existing.addr,
          label: existing.label.isNotEmpty ? existing.label : label,
          pairingOpen: existing.pairingOpen || pairingOpen,
        );
      }
    }
    return byAddr.values.toList(growable: false);
  }

  Future<void> _unlockAndRetry() async {
    try {
      final ok = await LocalAuthPlatform.unlockWithOsPrompt(ref.read(ofoBridgeProvider));
      if (!mounted) return;
      if (ok) {
        await ref.read(nodeStatusProvider.notifier).refresh();
        if (!mounted) return;
        setState(() => _error = null);
        if (_tab == _PairingTab.qr) {
          await _startQrWindow();
        }
      }
    } catch (e, stack) {
      AppLogger.error("pairing.unlock", e, stack);
      if (!mounted) return;
      setState(() => _error = e.toString());
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    if (_bleStarted) {
      AndroidBleDiscovery.stopScan();
    }
    _remainingSeconds.dispose();
    _qrInputCtrl.dispose();
    _manualAddrCtrl.dispose();
    _manualNameCtrl.dispose();
    _scannerCtrl.dispose();
    super.dispose();
  }

  String _formatCountdown(int remaining) {
    final minutes = (remaining ~/ 60).toString().padLeft(2, "0");
    final seconds = (remaining % 60).toString().padLeft(2, "0");
    return "$minutes:$seconds";
  }

  String get _formattedSas {
    final code = _sasCode;
    if (code == null || code.isEmpty) return "------";
    return code.length == 6 ? "${code.substring(0, 3)} ${code.substring(3)}" : code;
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final nodeStatus = ref.watch(nodeStatusProvider);
    final qrAddrs = _decodeQrLanAddrs(_qrPayload);
    final mdnsName = (nodeStatus.mdnsLabel?.trim().isNotEmpty ?? false)
        ? nodeStatus.mdnsLabel!.trim()
        : "Not advertising";
    final displayAddrs = qrAddrs.isNotEmpty
        ? qrAddrs
        : (nodeStatus.targetRole &&
                  nodeStatus.listenAddr != null &&
                  nodeStatus.listenAddr!.isNotEmpty &&
                  !nodeStatus.listenAddr!.startsWith("0.0.0.0:") &&
                  !nodeStatus.listenAddr!.startsWith("[::]:")
              ? [nodeStatus.listenAddr!]
              : const <String>[]);
    final discovered = _dedupAndFilter(
      _rawEntries,
      selfListenAddr: nodeStatus.listenAddr,
      selfDisplayId: nodeStatus.displayId,
      selfShortId: nodeStatus.shortNodeId,
      selfPhrase: nodeStatus.nodeIdPhrase,
      selfMdnsLabel: nodeStatus.mdnsLabel,
    );

    final sheetHeight = (MediaQuery.sizeOf(context).height * 0.62).clamp(380.0, 560.0);

    final modeSummary = switch ((nodeStatus.controllerRole, nodeStatus.targetRole)) {
      (true, true) => "Mode: Dual · can send and receive pairing",
      (true, false) => "Mode: Controller · can initiate pairing only",
      (false, true) => "Mode: Target · can accept pairing only",
      _ => "Mode: Not started",
    };

    return AppSheetFrame(
      title: "Add peer",
      description: "$modeSummary. Pairing grants zero permissions.",
      trailing: ValueListenableBuilder<int>(
        valueListenable: _remainingSeconds,
        builder: (context, remaining, _) => AppStatusPill(
          key: const Key("pairing_countdown"),
          label: _formatCountdown(remaining),
          tone: AppTone.amber,
          icon: Icons.timer_outlined,
        ),
      ),
      child: Padding(
        padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
        child: SizedBox(
          height: sheetHeight,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              SegmentedButton<_PairingTab>(
                showSelectedIcon: false,
                segments: const [
                  ButtonSegment(value: _PairingTab.qr, label: Text("QR")),
                  ButtonSegment(
                    value: _PairingTab.nearby,
                    label: Text("Nearby", key: Key("pairing_nearby_tab")),
                  ),
                  ButtonSegment(
                    value: _PairingTab.manual,
                    label: Text("Manual", key: Key("pairing_manual_tab")),
                  ),
                ],
                selected: {_tab},
                onSelectionChanged: (sel) {
                  switch (sel.first) {
                    case _PairingTab.qr:
                      _startQrWindow();
                    case _PairingTab.nearby:
                      _openNearbyTab();
                    case _PairingTab.manual:
                      setState(() {
                        _tab = _PairingTab.manual;
                        _scanningQr = false;
                        _error = null;
                      });
                      _ensureShortCodeWindow();
                  }
                },
              ),
              if (_error != null) ...[
                const SizedBox(height: AppThemeSpacing.xs),
                Text(
                  _error!,
                  textAlign: TextAlign.center,
                  style: theme.textTheme.bodySmall?.copyWith(color: scheme.error),
                ),
                if (_error!.toLowerCase().contains("unlock") && LocalAuthPlatform.isSupported) ...[
                  const SizedBox(height: AppThemeSpacing.xs),
                  Center(
                    child: FilledButton.icon(
                      key: const Key("pairing_unlock_button"),
                      onPressed: _unlockAndRetry,
                      icon: const Icon(Icons.fingerprint_rounded, size: 18),
                      label: const Text("Unlock device"),
                    ),
                  ),
                ],
              ],
              const SizedBox(height: AppThemeSpacing.md),
              Expanded(
                child: _joining
                    ? Center(
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            const CircularProgressIndicator(strokeWidth: 2),
                            const SizedBox(height: AppThemeSpacing.sm),
                            Text(
                              "Connecting to peer…",
                              style: theme.textTheme.bodySmall?.copyWith(
                                color: scheme.onSurfaceVariant,
                              ),
                            ),
                          ],
                        ),
                      )
                    : _pendingSas
                    ? Center(
                        child: AppSurfaceCard(
                          key: const Key("pairing_sas"),
                          padding: const EdgeInsets.all(AppThemeSpacing.md),
                          color: scheme.surfaceContainerLow,
                          child: Column(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              if (_peerDisplayId != null && _peerDisplayId!.isNotEmpty) ...[
                                Text(
                                  "Verify match with $_peerDisplayId",
                                  style: theme.textTheme.bodySmall?.copyWith(
                                    color: scheme.onSurfaceVariant,
                                  ),
                                ),
                                const SizedBox(height: AppThemeSpacing.xs),
                              ],
                              AppTabularText(
                                _formattedSas,
                                style: AppThemeTextStyles.mono(
                                  color: scheme.onSurface,
                                  fontSize: 32,
                                  fontWeight: FontWeight.w500,
                                  letterSpacing: 2.0,
                                ),
                              ),
                              const SizedBox(height: AppThemeSpacing.md),
                              Row(
                                children: [
                                  Expanded(
                                    child: OutlinedButton(
                                      key: const Key("pairing_reject"),
                                      onPressed: _confirming ? null : () => _confirmPairing(false),
                                      child: const Text("Reject"),
                                    ),
                                  ),
                                  const SizedBox(width: AppThemeSpacing.xs),
                                  Expanded(
                                    child: FilledButton(
                                      key: const Key("pairing_confirm"),
                                      onPressed: _confirming ? null : () => _confirmPairing(true),
                                      child: const Text("Confirm Match"),
                                    ),
                                  ),
                                ],
                              ),
                            ],
                          ),
                        ),
                      )
                    : _tab == _PairingTab.qr
                    ? SingleChildScrollView(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: _scanningQr
                              ? [
                                  if (Platform.isAndroid || Platform.isIOS)
                                    ClipRRect(
                                      borderRadius: const BorderRadius.all(Radius.circular(14)),
                                      child: SizedBox(
                                        height: 200,
                                        child: BarcodeScanner(
                                          controller: _scannerCtrl,
                                          template: const ScannerTemplate.minimal(),
                                          onDetect: (capture) {
                                            final value = capture.barcode.text;
                                            if (value.isNotEmpty) {
                                              _joinWithQr(value);
                                            }
                                          },
                                        ),
                                      ),
                                    ),
                                  const SizedBox(height: AppThemeSpacing.sm),
                                  OutlinedButton.icon(
                                    onPressed: () => setState(() => _scanningQr = false),
                                    icon: const Icon(Icons.qr_code_rounded, size: 18),
                                    label: const Text("Show my QR code"),
                                  ),
                                  const SizedBox(height: AppThemeSpacing.xs),
                                  Material(
                                    color: Colors.transparent,
                                    child: ExpansionTile(
                                      tilePadding: EdgeInsets.zero,
                                      childrenPadding: const EdgeInsets.only(
                                        bottom: AppThemeSpacing.xs,
                                      ),
                                      title: Text(
                                        "Paste QR payload",
                                        style: theme.textTheme.labelLarge?.copyWith(
                                          color: scheme.onSurfaceVariant,
                                        ),
                                      ),
                                      children: [
                                        TextField(
                                          key: const Key("pairing_qr_input"),
                                          controller: _qrInputCtrl,
                                          decoration: const InputDecoration(
                                            labelText: "Pairing QR payload",
                                            border: OutlineInputBorder(),
                                          ),
                                        ),
                                        const SizedBox(height: AppThemeSpacing.xs),
                                        SizedBox(
                                          width: double.infinity,
                                          child: FilledButton(
                                            key: const Key("pairing_qr_submit"),
                                            onPressed: () => _joinWithQr(_qrInputCtrl.text),
                                            child: const Text("Pair with payload"),
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                ]
                              : [
                                  const SizedBox(height: AppThemeSpacing.sm),
                                  Center(
                                    child: Container(
                                      padding: const EdgeInsets.all(AppThemeSpacing.sm),
                                      decoration: const BoxDecoration(
                                        color: Colors.white,
                                        borderRadius: BorderRadius.all(Radius.circular(14)),
                                      ),
                                      child: _qrPayload == null || _qrPayload!.isEmpty
                                          ? const SizedBox(
                                              width: 196,
                                              height: 196,
                                              child: Center(
                                                child: CircularProgressIndicator(strokeWidth: 2),
                                              ),
                                            )
                                          : QrImageView(
                                              data: _qrPayload!,
                                              size: 196,
                                              padding: EdgeInsets.zero,
                                              backgroundColor: Colors.white,
                                              semanticsLabel: "Ọfọ pairing QR code",
                                              eyeStyle: const QrEyeStyle(
                                                eyeShape: QrEyeShape.square,
                                                color: Colors.black,
                                              ),
                                              dataModuleStyle: const QrDataModuleStyle(
                                                dataModuleShape: QrDataModuleShape.square,
                                                color: Colors.black,
                                              ),
                                            ),
                                    ),
                                  ),
                                  const SizedBox(height: AppThemeSpacing.lg),
                                  FilledButton.icon(
                                    key: const Key("pairing_scan_qr_button"),
                                    onPressed: () => setState(() => _scanningQr = true),
                                    icon: const Icon(Icons.qr_code_scanner_rounded, size: 18),
                                    label: const Text("Scan a QR code"),
                                  ),
                                ],
                        ),
                      )
                    : _tab == _PairingTab.nearby
                    ? Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          AppSurfaceCard(
                            key: const Key("peers_scan_self_card"),
                            padding: const EdgeInsets.all(AppThemeSpacing.sm),
                            color: scheme.surfaceContainerLow,
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  "This device",
                                  style: theme.textTheme.labelSmall?.copyWith(
                                    color: scheme.onSurfaceVariant,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                                const SizedBox(height: 2),
                                AppMonoText(
                                  mdnsName,
                                  style: theme.textTheme.labelMedium?.copyWith(
                                    color: scheme.onSurface,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                                const SizedBox(height: 2),
                                AppMonoText(
                                  displayAddrs.isNotEmpty
                                      ? displayAddrs.join("\n")
                                      : "No LAN addresses",
                                  style: theme.textTheme.labelSmall?.copyWith(
                                    color: scheme.onSurfaceVariant,
                                  ),
                                ),
                              ],
                            ),
                          ),
                          const SizedBox(height: AppThemeSpacing.sm),
                          if (_bleNote != null) ...[
                            AppSurfaceCard(
                              key: const Key("peers_scan_ble_note"),
                              padding: const EdgeInsets.all(AppThemeSpacing.sm),
                              color: scheme.surfaceContainerLow,
                              child: Row(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Icon(
                                    Icons.bluetooth_disabled_rounded,
                                    size: 18,
                                    color: scheme.onSurfaceVariant,
                                  ),
                                  const SizedBox(width: AppThemeSpacing.xs),
                                  Expanded(
                                    child: Text(
                                      _bleNote!,
                                      style: theme.textTheme.bodySmall?.copyWith(
                                        color: scheme.onSurfaceVariant,
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                            ),
                            const SizedBox(height: AppThemeSpacing.sm),
                          ],
                          Expanded(
                            child: _discovering
                                ? const Center(child: CircularProgressIndicator(strokeWidth: 2))
                                : discovered.isEmpty
                                ? Center(
                                    child: Text(
                                      "No peers found yet.",
                                      textAlign: TextAlign.center,
                                      style: theme.textTheme.bodyMedium?.copyWith(
                                        color: scheme.onSurfaceVariant,
                                      ),
                                    ),
                                  )
                                : ListView.separated(
                                    padding: EdgeInsets.zero,
                                    itemCount: discovered.length,
                                    separatorBuilder: (_, _) =>
                                        const SizedBox(height: AppThemeSpacing.xxs),
                                    itemBuilder: (context, index) {
                                      final entry = discovered[index];
                                      return Material(
                                        color: Colors.transparent,
                                        child: ListTile(
                                          contentPadding: EdgeInsets.zero,
                                          leading: Icon(
                                            entry.label.isEmpty
                                                ? Icons.bluetooth_rounded
                                                : (entry.pairingOpen
                                                      ? Icons.wifi_rounded
                                                      : Icons.lan_rounded),
                                            color: entry.pairingOpen
                                                ? scheme.secondary
                                                : scheme.onSurfaceVariant,
                                          ),
                                          title: Text(
                                            entry.label.isNotEmpty ? entry.label : entry.addr,
                                          ),
                                          subtitle: Text(
                                            entry.pairingOpen
                                                ? "${entry.addr} · Pairing open"
                                                : entry.addr,
                                          ),
                                          trailing: FilledButton(
                                            onPressed: () => _joinAddress(entry.addr, ""),
                                            child: const Text("Pair"),
                                          ),
                                        ),
                                      );
                                    },
                                  ),
                          ),
                          const SizedBox(height: AppThemeSpacing.xs),
                          OutlinedButton.icon(
                            onPressed: _discovering ? null : _scanNearby,
                            icon: const Icon(Icons.refresh_rounded, size: 18),
                            label: const Text("Scan again"),
                          ),
                        ],
                      )
                    : SingleChildScrollView(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            TextField(
                              key: const Key("pairing_manual_addr_input"),
                              controller: _manualAddrCtrl,
                              decoration: const InputDecoration(
                                labelText: "Peer address (port optional)",
                                hintText: "192.168.1.42 or 192.168.1.42:15615",
                                border: OutlineInputBorder(),
                              ),
                            ),
                            const SizedBox(height: AppThemeSpacing.xs),
                            TextField(
                              key: const Key("pairing_manual_name_input"),
                              controller: _manualNameCtrl,
                              decoration: const InputDecoration(
                                labelText: "Peer name (optional)",
                                hintText: "office-laptop",
                                border: OutlineInputBorder(),
                              ),
                            ),
                            const SizedBox(height: AppThemeSpacing.sm),
                            FilledButton(
                              key: const Key("pairing_manual_submit"),
                              onPressed: _joinManually,
                              child: const Text("Pair"),
                            ),
                          ],
                        ),
                      ),
              ),
              const SizedBox(height: AppThemeSpacing.sm),
              OutlinedButton(
                key: const Key("pairing_cancel"),
                onPressed: _cancelPairing,
                child: const Text("Cancel"),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
