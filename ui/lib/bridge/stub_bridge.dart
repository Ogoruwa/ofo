import "dart:async";

import "package:ofo_ozi/bridge/ofo_bridge.dart";
import "package:ofo_ozi/generated/bridge/api.dart";

/// Matches `crates/ofo-ffi/src/auth.rs` `LOCAL_UNLOCK_WINDOW_MS`.
final BigInt _localUnlockWindowMs = BigInt.from(120000);

class StubOfoBridge implements OfoBridge {
  StubOfoBridge({
    NodeStatusDto? nodeStatus,
    bool controllerOnly = false,
    bool targetOnly = false,
    bool killed = false,
    int peerCount = 3,
    String shortNodeId = "7C4E-91A2",
    String nodeIdPhrase = "Ada Nne Ofo Udo",
    String? mode,
    String? visibility,
    String? activeTargetNodeId,
  }) : _nodeStatus =
           nodeStatus ??
           stubNodeStatus(
             controllerOnly: controllerOnly,
             targetOnly: targetOnly,
             killed: killed,
             peerCount: peerCount,
             shortNodeId: shortNodeId,
             nodeIdPhrase: nodeIdPhrase,
             mode: mode,
             visibility: visibility,
             activeTargetNodeId: activeTargetNodeId,
           );

  factory StubOfoBridge.controllerOnly({
    int peerCount = 2,
    String shortNodeId = "7C4E-91A2",
    String nodeIdPhrase = "Ada Nne Ofo Udo",
  }) {
    return StubOfoBridge(
      controllerOnly: true,
      peerCount: peerCount,
      shortNodeId: shortNodeId,
      nodeIdPhrase: nodeIdPhrase,
    );
  }

  factory StubOfoBridge.targetOnly({
    int peerCount = 1,
    String shortNodeId = "2B81-E704",
    String nodeIdPhrase = "Chidi Oha Nwoke Udo",
  }) {
    return StubOfoBridge(
      targetOnly: true,
      peerCount: peerCount,
      shortNodeId: shortNodeId,
      nodeIdPhrase: nodeIdPhrase,
    );
  }

  factory StubOfoBridge.dual({
    int peerCount = 3,
    String shortNodeId = "7C4E-91A2",
    String nodeIdPhrase = "Ada Nne Ofo Udo",
    String? activeTargetNodeId = "node-workstation-01",
  }) {
    return StubOfoBridge(
      peerCount: peerCount,
      shortNodeId: shortNodeId,
      nodeIdPhrase: nodeIdPhrase,
      activeTargetNodeId: activeTargetNodeId,
    );
  }

  NodeStatusDto _nodeStatus;
  final StreamController<VoicePublicEventDto> _publicEvents =
      StreamController<VoicePublicEventDto>.broadcast(sync: true);
  final StreamController<VoicePreviewDto> _previewEvents =
      StreamController<VoicePreviewDto>.broadcast(sync: true);

  int haltCount = 0;
  int killCount = 0;
  int voiceStartCount = 0;
  int voiceStopCount = 0;
  int voiceCancelCount = 0;
  int _authChallengeCounter = 0;
  String? lastTextCommand;
  String? lastTextSurfaceId;
  bool started = false;

  @override
  NodeStatusDto get currentStatus => _nodeStatus;

  void setNodeStatus(NodeStatusDto status) {
    _nodeStatus = status;
  }

  NodeStatusDto _copyStatus({
    bool? running,
    bool? killed,
    int? peerCount,
    String? visibility,
    String? activeProfileId,
    String? activeProfileName,
    bool? localUnlocked,
    BigInt? localUnlockRemainingMs,
    bool? voiceEnrolled,
    bool? modelsConfigured,
    String? version,
    String? platform,
  }) {
    return NodeStatusDto(
      running: running ?? _nodeStatus.running,
      mode: _nodeStatus.mode,
      nodeId: _nodeStatus.nodeId,
      displayId: _nodeStatus.displayId,
      nodeIdHex: _nodeStatus.nodeIdHex,
      shortNodeId: _nodeStatus.shortNodeId,
      nodeIdPhrase: _nodeStatus.nodeIdPhrase,
      visibility: visibility ?? _nodeStatus.visibility,
      killed: killed ?? _nodeStatus.killed,
      peerCount: peerCount ?? _nodeStatus.peerCount,
      controllerRole: _nodeStatus.controllerRole,
      targetRole: _nodeStatus.targetRole,
      listenAddr: _nodeStatus.listenAddr,
      activeProfileId: activeProfileId ?? _nodeStatus.activeProfileId,
      activeProfileName: activeProfileName ?? _nodeStatus.activeProfileName,
      activeTargetNodeId: _nodeStatus.activeTargetNodeId,
      localUnlocked: localUnlocked ?? _nodeStatus.localUnlocked,
      localUnlockRemainingMs: localUnlockRemainingMs ?? _nodeStatus.localUnlockRemainingMs,
      voiceEnrolled: voiceEnrolled ?? _nodeStatus.voiceEnrolled,
      modelsConfigured: modelsConfigured ?? _nodeStatus.modelsConfigured,
      version: version ?? _nodeStatus.version,
      platform: platform ?? _nodeStatus.platform,
    );
  }

  void emitVoiceEvent(VoicePublicEventDto event) {
    if (!_publicEvents.isClosed) {
      _publicEvents.add(event);
    }
  }

  void emitPreview(VoicePreviewDto preview) {
    if (!_previewEvents.isClosed) {
      _previewEvents.add(preview);
    }
  }

  Future<void> dispose() async {
    await _publicEvents.close();
    await _previewEvents.close();
  }

  @override
  Future<NodeStatusDto> startNode({required String dataDir, required String mode}) async {
    started = true;
    _nodeStatus = stubNodeStatus(
      controllerOnly: mode == "controller",
      targetOnly: mode == "target",
      mode: mode,
      shortNodeId: _nodeStatus.shortNodeId,
      nodeIdPhrase: _nodeStatus.nodeIdPhrase,
      peerCount: _nodeStatus.peerCount,
    );
    return _nodeStatus;
  }

  @override
  Future<void> stopNode() async {
    started = false;
    _nodeStatus = defaultNodeStatus();
  }

  @override
  Future<NodeStatusDto> getNodeStatus() async => _nodeStatus;

  @override
  Future<CommandOutcomeDto> submitCommandText({
    required String surfaceId,
    required String text,
  }) async {
    lastTextCommand = text;
    lastTextSurfaceId = surfaceId;
    final target = _nodeStatus.activeTargetNodeId ?? _nodeStatus.displayId;
    return CommandOutcomeDto(
      status: "ok",
      message: "Done: $text on $target.",
      surfaceId: surfaceId,
      requestId: "00000000000000000000000000000001",
      capability: "stub.command",
      targetLabel: target,
      tier: 0,
      dispatchAttempted: true,
      freshUnlockRequired: false,
      otpRequired: false,
      resultStatus: "ok",
      pendingRequestIds: const [],
    );
  }

  @override
  Future<CommandOutcomeDto> replyConfirmation({
    required String challengeId,
    required bool approved,
  }) async {
    return CommandOutcomeDto(
      status: approved ? "ok" : "cancelled",
      message: approved ? "Done." : "Cancelled.",
      surfaceId: "home",
      challengeId: challengeId,
      challengeKind: "confirm",
      dispatchAttempted: approved,
      freshUnlockRequired: false,
      otpRequired: false,
      resultStatus: approved ? "ok" : "cancelled",
      pendingRequestIds: const [],
    );
  }

  @override
  Future<CommandOutcomeDto> submitOtp({
    required String challengeId,
    required List<int> codeBytes,
  }) async {
    return CommandOutcomeDto(
      status: "ok",
      message: "Done.",
      surfaceId: "home",
      challengeId: challengeId,
      challengeKind: "otp_standard",
      freshUnlockRequired: false,
      otpRequired: false,
      dispatchAttempted: true,
      resultStatus: "ok",
      pendingRequestIds: const [],
    );
  }

  @override
  Future<CommandOutcomeDto> cancelActive({required String requestId}) async {
    return CommandOutcomeDto(
      status: "cancelled",
      message: "Cancelled.",
      surfaceId: "home",
      requestId: requestId,
      dispatchAttempted: false,
      freshUnlockRequired: false,
      otpRequired: false,
      pendingRequestIds: const [],
      resultStatus: "cancelled",
    );
  }

  @override
  Future<CommandOutcomeDto> triggerKill({required String targetNodeId}) async {
    killCount += 1;
    return CommandOutcomeDto(
      status: "needs_unlock",
      message: "Unlock this device to stop remote control on $targetNodeId.",
      surfaceId: "home",
      capability: "control.kill",
      targetLabel: targetNodeId,
      tier: 9,
      prompt: "Fresh local unlock is required; no authenticator code is requested.",
      dispatchAttempted: false,
      freshUnlockRequired: true,
      otpRequired: false,
      pendingRequestIds: const [],
    );
  }

  @override
  Future<NodeStatusDto> setLocalKill({required bool killed}) async {
    if (killed) {
      haltCount += 1;
      _nodeStatus = _copyStatus(
        killed: _nodeStatus.targetRole ? true : _nodeStatus.killed,
        localUnlocked: false,
        localUnlockRemainingMs: BigInt.zero,
      );
    } else {
      _nodeStatus = _copyStatus(killed: false);
    }
    return _nodeStatus;
  }

  @override
  Future<VoiceSessionDto> voiceStart({required String surfaceId}) async {
    voiceStartCount += 1;
    return VoiceSessionDto(surfaceId: surfaceId, micActive: true, processing: false);
  }

  @override
  Future<VoiceSessionDto> voiceStop() async {
    voiceStopCount += 1;
    return const VoiceSessionDto(surfaceId: "home", micActive: false, processing: true);
  }

  @override
  Future<VoiceSessionDto> voiceCancel() async {
    voiceCancelCount += 1;
    return const VoiceSessionDto(surfaceId: "home", micActive: false, processing: false);
  }

  @override
  Stream<VoicePublicEventDto> voiceSubscribePublic() => _publicEvents.stream;

  bool paused = false;
  bool wakeWordEnabled = false;

  @override
  Future<bool> voiceSetPaused({required bool paused}) async {
    this.paused = paused;
    emitVoiceEvent(VoicePublicEventDto(kind: "standby", active: paused));
    return paused;
  }

  @override
  Future<bool> voiceSetWakeWord({required bool enabled, String wakePhrase = ""}) async {
    wakeWordEnabled = enabled;
    return enabled;
  }

  @override
  Stream<VoicePreviewDto> voiceSubscribePreview({required String surfaceId}) {
    return _previewEvents.stream.where((preview) => preview.surfaceId == surfaceId);
  }

  @override
  Future<void> voiceUnsubscribePreview({required String surfaceId}) async {}

  @override
  Future<String> configureVoiceModels({required String modelsRoot}) async {
    final trimmed = modelsRoot.trim();
    if (trimmed.isEmpty) {
      throw ArgumentError("Voice models directory was not found.");
    }
    _nodeStatus = _copyStatus(modelsConfigured: true);
    return "Voice models verified and loaded.";
  }

  @override
  Future<CommandOutcomeDto> replyConfirmationVoice({
    required String challengeId,
    required bool approved,
    required bool wakeWordTriggered,
    required bool pushToTalk,
  }) async {
    if ((wakeWordTriggered || !_nodeStatus.voiceEnrolled) && !pushToTalk) {
      return CommandOutcomeDto(
        status: "refused",
        message: wakeWordTriggered ? "Tap or type to confirm a command started by the wake word." : "Tap, type, or hold push-to-talk to confirm; hands-free voice confirmation is unavailable.",
        surfaceId: "home",
        tier: 2,
        challengeId: challengeId,
        challengeKind: "confirm",
        dispatchAttempted: false,
        freshUnlockRequired: false,
        otpRequired: false,
        pendingRequestIds: const [],
        errorCode: "non_voice_confirm_required",
      );
    }
    return replyConfirmation(challengeId: challengeId, approved: approved);
  }

  final List<ProfileDto> _profiles = [
    ProfileDto(
      id: "local-default",
      name: "Default",
      role: "owner",
      createdAtUnixMs: BigInt.zero,
      active: true,
    ),
  ];
  final List<PeerDto> _peers = [];
  PairingStatusDto _pairingStatus = PairingStatusDto(
    active: false,
    remainingMs: BigInt.zero,
    pendingSas: false,
    message: "Pairing mode closed.",
  );

  @override
  Future<List<ProfileDto>> listProfiles() async => List.unmodifiable(_profiles);

  @override
  Future<ProfileDto> upsertProfile({
    required String id,
    required String name,
    required String role,
  }) async {
    final idx = _profiles.indexWhere((p) => p.id == id);
    final profile = ProfileDto(
      id: id,
      name: name,
      role: role,
      createdAtUnixMs: BigInt.from(DateTime.now().millisecondsSinceEpoch),
      active: idx >= 0 ? _profiles[idx].active : _profiles.isEmpty,
    );
    if (idx >= 0) {
      _profiles[idx] = profile;
    } else {
      _profiles.add(profile);
    }
    if (profile.active) {
      _nodeStatus = _copyStatus(activeProfileId: profile.id, activeProfileName: profile.name);
    }
    return profile;
  }

  @override
  Future<ProfileDto> selectProfile({required String id}) async {
    ProfileDto? selected;
    for (var i = 0; i < _profiles.length; i++) {
      final p = _profiles[i];
      final updated = ProfileDto(
        id: p.id,
        name: p.name,
        role: p.role,
        createdAtUnixMs: p.createdAtUnixMs,
        active: p.id == id,
      );
      _profiles[i] = updated;
      if (p.id == id) selected = updated;
    }
    if (selected == null) {
      throw ArgumentError("Profile not found: $id");
    }
    _nodeStatus = _copyStatus(activeProfileId: selected.id, activeProfileName: selected.name);
    return selected;
  }

  @override
  Future<List<ProfileDto>> deleteProfile({required String id}) async {
    _profiles.removeWhere((p) => p.id == id);
    final active = _profiles.where((p) => p.active).firstOrNull;
    _nodeStatus = _copyStatus(
      activeProfileId: active?.id ?? "",
      activeProfileName: active?.name ?? "",
    );
    return List.unmodifiable(_profiles);
  }

  @override
  Future<List<PeerDto>> listPeers() async => List.unmodifiable(_peers);

  @override
  Future<PairingStartDto> pairStart({
    required String pattern,
    required String peerName,
    required String addr,
    required String qrPayload,
  }) async {
    final role = addr.isEmpty && qrPayload.isEmpty ? "target" : "controller";
    _pairingStatus = PairingStatusDto(
      active: true,
      role: role,
      pattern: pattern,
      remainingMs: BigInt.from(90000),
      pendingSas: pattern == "short_code",
      peerDisplayId: peerName.isEmpty ? null : peerName,
      sasCode: pattern == "short_code" ? "042718" : null,
      message: "Pairing mode open for 90 seconds.",
    );
    return PairingStartDto(
      role: role,
      pattern: pattern,
      timeoutSecs: 90,
      remainingMs: BigInt.from(90000),
      listenAddrs: const ["127.0.0.1:47650"],
      qrPayload: pattern == "qr" ? "ofo://pair?pattern=qr" : null,
      pendingSas: pattern == "short_code",
      peerDisplayId: peerName.isEmpty ? null : peerName,
      sasCode: pattern == "short_code" ? "042718" : null,
      message: "Pairing mode open for 90 seconds.",
    );
  }

  @override
  Future<PairingStatusDto> pairStatus() async => _pairingStatus;

  @override
  Future<PairingStatusDto> pairConfirm({required bool accepted}) async {
    _pairingStatus = PairingStatusDto(
      active: false,
      remainingMs: BigInt.zero,
      pendingSas: false,
      message: accepted ? "Pairing code confirmed." : "Pairing code rejected.",
    );
    return _pairingStatus;
  }

  @override
  Future<PairingStatusDto> pairCancel() async {
    _pairingStatus = PairingStatusDto(
      active: false,
      remainingMs: BigInt.zero,
      pendingSas: false,
      message: "Pairing mode closed.",
    );
    return _pairingStatus;
  }

  @override
  Future<List<PeerProbeResultDto>> probePeers() async {
    final now = BigInt.from(DateTime.now().millisecondsSinceEpoch);
    return _peers
        .where((p) => !p.revoked)
        .map((p) => PeerProbeResultDto(nodeId: p.nodeId, reachable: true, lastSeenUnixMs: now))
        .toList(growable: false);
  }

  @override
  Future<List<PeerDto>> revokePeer({required String nodeId}) async {
    _peers.removeWhere((p) => p.nodeId == nodeId);
    _nodeStatus = _copyStatus(peerCount: _peers.length);
    return List.unmodifiable(_peers);
  }

  @override
  Future<List<PeerDto>> renamePeer({required String nodeId, required String name}) async {
    final trimmed = name.trim();
    if (trimmed.isEmpty) {
      throw ArgumentError("Peer name cannot be empty.");
    }
    for (var i = 0; i < _peers.length; i++) {
      final p = _peers[i];
      if (p.nodeId == nodeId) {
        _peers[i] = PeerDto(
          nodeId: p.nodeId,
          nodeIdHex: p.nodeIdHex,
          name: trimmed,
          phrase: p.phrase,
          role: p.role,
          revoked: p.revoked,
          activeTarget: p.activeTarget,
          otpEnrolled: p.otpEnrolled,
          lastSeenUnixMs: p.lastSeenUnixMs,
          platform: p.platform,
          version: p.version,
          controllerVersion: p.controllerVersion,
          targetVersion: p.targetVersion,
        );
      }
    }
    return List.unmodifiable(_peers);
  }

  @override
  Future<NodeStatusDto> setActiveTarget({required String nodeId}) async {
    final trimmed = nodeId.trim();
    _nodeStatus = NodeStatusDto(
      running: _nodeStatus.running,
      mode: _nodeStatus.mode,
      nodeId: _nodeStatus.nodeId,
      displayId: _nodeStatus.displayId,
      nodeIdHex: _nodeStatus.nodeIdHex,
      shortNodeId: _nodeStatus.shortNodeId,
      nodeIdPhrase: _nodeStatus.nodeIdPhrase,
      visibility: _nodeStatus.visibility,
      killed: _nodeStatus.killed,
      peerCount: _nodeStatus.peerCount,
      controllerRole: _nodeStatus.controllerRole,
      targetRole: _nodeStatus.targetRole,
      listenAddr: _nodeStatus.listenAddr,
      activeProfileId: _nodeStatus.activeProfileId,
      activeProfileName: _nodeStatus.activeProfileName,
      activeTargetNodeId: trimmed.isEmpty ? null : trimmed,
      localUnlocked: _nodeStatus.localUnlocked,
      localUnlockRemainingMs: _nodeStatus.localUnlockRemainingMs,
      voiceEnrolled: _nodeStatus.voiceEnrolled,
      modelsConfigured: _nodeStatus.modelsConfigured,
      version: _nodeStatus.version,
      platform: _nodeStatus.platform,
    );
    return _nodeStatus;
  }

  @override
  Future<NodeStatusDto> setVisibility({required String visibility}) async {
    _nodeStatus = _copyStatus(visibility: visibility);
    return _nodeStatus;
  }

  @override
  Future<List<CapabilityDto>> listCapabilities() async => const [];

  @override
  Future<List<GrantEntryDto>> queryPeerGrants({required String nodeId}) async => const [];

  @override
  Future<List<GrantEntryDto>> listGrants() async => const [];

  @override
  Future<GrantEntryDto> setGrant({
    required String controllerId,
    required String capability,
    required String grant,
    String? label,
  }) async {
    return GrantEntryDto(
      controllerNodeId: controllerId,
      controllerNodeIdHex: "",
      capability: capability,
      grant: grant,
      label: label ?? "",
    );
  }

  @override
  Future<OtpEnrollmentDto> enrollOtp({required String controllerNodeId}) async {
    return OtpEnrollmentDto(
      controllerNodeId: controllerNodeId,
      controllerNodeIdHex: "",
      secretBase32: "JBSWY3DPEHPK3PXP",
      otpauthUri: "otpauth://totp/Ofo:$controllerNodeId?secret=JBSWY3DPEHPK3PXP&issuer=Ofo",
      digits: 6,
      periodSecs: BigInt.from(30),
      algorithm: "SHA1",
      tier: "standard",
    );
  }

  @override
  Future<AuditPageDto> listAudit({required BigInt cursor, required int limit}) async {
    if (!_nodeStatus.targetRole) {
      return AuditPageDto(
        status: "NotAvailableOnControllerOnly",
        entries: const [],
        nextCursor: BigInt.zero,
        hasMore: false,
        integrityOk: false,
        integrityMessage: "Audit log listing is available on target or dual Nodes.",
      );
    }
    return AuditPageDto(
      status: "Ok",
      entries: const [],
      nextCursor: cursor,
      hasMore: false,
      integrityOk: true,
    );
  }

  @override
  Future<AuditIntegrityDto> verifyAuditChain() async {
    if (!_nodeStatus.targetRole) {
      return AuditIntegrityDto(
        status: "NotAvailableOnControllerOnly",
        verified: false,
        anchorSeq: BigInt.zero,
        entryCount: BigInt.zero,
        message: "Audit chain verification is available on target or dual Nodes.",
      );
    }
    return AuditIntegrityDto(
      status: "Ok",
      verified: true,
      anchorSeq: BigInt.zero,
      entryCount: BigInt.zero,
    );
  }

  @override
  Future<String> rotateAuditAfterFailure() async => "audit.failed.stub.db";

  @override
  Future<AuditExportDto> exportAuditLog() async {
    if (!_nodeStatus.targetRole) {
      return AuditExportDto(
        status: "NotAvailableOnControllerOnly",
        exportedJson: null,
        entryCount: BigInt.zero,
        verified: false,
        message: "Audit log export is available on target or dual Nodes.",
      );
    }
    return AuditExportDto(
      status: "Ok",
      exportedJson: "[]",
      entryCount: BigInt.zero,
      verified: true,
    );
  }

  @override
  Future<String> localAuthBegin() async {
    _authChallengeCounter += 1;
    final suffix = _authChallengeCounter.toRadixString(16).padLeft(16, "0");
    return "${"0" * 48}$suffix";
  }

  @override
  Future<LocalAuthStatusDto> localAuthStatus() async {
    return LocalAuthStatusDto(
      unlocked: _nodeStatus.localUnlocked,
      remainingMs: _nodeStatus.localUnlockRemainingMs,
      windowMs: _localUnlockWindowMs,
    );
  }

  @override
  Future<void> localAuthLock() async {
    _nodeStatus = _copyStatus(localUnlocked: false, localUnlockRemainingMs: BigInt.zero);
  }

  final List<SettingDto> _settings = [
    const SettingDto(
      name: "max_sessions_per_controller",
      value: 4,
      min: 2,
      max: 8,
      defaultValue: 4,
    ),
    const SettingDto(
      name: "session_idle_timeout_ms",
      value: 90000,
      min: 60000,
      max: 120000,
      defaultValue: 90000,
    ),
    const SettingDto(
      name: "keepalive_interval_ms",
      value: 15000,
      min: 15000,
      max: 20000,
      defaultValue: 15000,
    ),
    const SettingDto(
      name: "kill_ack_timeout_ms",
      value: 1000,
      min: 500,
      max: 2000,
      defaultValue: 1000,
    ),
  ];

  @override
  Future<List<SettingDto>> getSettings() async => List.unmodifiable(_settings);

  @override
  Future<List<SettingDto>> setSetting({required String name, required int value}) async {
    final idx = _settings.indexWhere((s) => s.name == name);
    if (idx < 0) {
      throw ArgumentError("Unknown setting: $name");
    }
    final current = _settings[idx];
    if (value < current.min || value > current.max) {
      throw RangeError.range(value, current.min, current.max, name);
    }
    _settings[idx] = SettingDto(
      name: current.name,
      value: value,
      min: current.min,
      max: current.max,
      defaultValue: current.defaultValue,
    );
    return List.unmodifiable(_settings);
  }

  @override
  Future<void> injectDiscoveredEndpoint({
    required String addr,
    required String ephemeralLabel,
    required bool pairingOpen,
  }) async {}

  @override
  Future<List<String>> listDiscoveredEndpoints() async => const [];
}

NodeStatusDto stubNodeStatus({
  bool controllerOnly = false,
  bool targetOnly = false,
  bool killed = false,
  int peerCount = 3,
  String shortNodeId = "7C4E-91A2",
  String nodeIdPhrase = "Ada Nne Ofo Udo",
  String? mode,
  String? visibility,
  String? activeProfileId,
  String? activeProfileName,
  String? activeTargetNodeId,
}) {
  final resolvedMode =
      mode ??
      (controllerOnly
          ? "controller"
          : targetOnly
          ? "target"
          : "dual");
  final controllerRole = !targetOnly;
  final targetRole = !controllerOnly;

  return NodeStatusDto(
    running: true,
    mode: resolvedMode,
    nodeId: "node-$shortNodeId",
    displayId: "OF-$shortNodeId",
    nodeIdHex: "9f3a4c12d05c883a2b81e7047c4e91a23b09f44d8e110c70a5d2619e19f0228b",
    shortNodeId: shortNodeId,
    nodeIdPhrase: nodeIdPhrase,
    visibility: controllerOnly ? null : (visibility ?? "lan"),
    killed: killed,
    peerCount: peerCount,
    controllerRole: controllerRole,
    targetRole: targetRole,
    listenAddr: controllerOnly ? null : "0.0.0.0:47650",
    mdnsLabel: controllerOnly ? null : "ofo-stub0001",
    activeProfileId: activeProfileId ?? "local-default",
    activeProfileName: activeProfileName ?? "Default",
    activeTargetNodeId: activeTargetNodeId,
    localUnlocked: false,
    localUnlockRemainingMs: BigInt.zero,
    voiceEnrolled: false,
    modelsConfigured: true,
    version: "0.1.0",
    platform: "stub",
  );
}
