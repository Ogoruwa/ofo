import "package:ofo_ozi/generated/bridge/api.dart";

abstract class OfoBridge {
  NodeStatusDto get currentStatus;

  Future<NodeStatusDto> startNode({required String dataDir, required String mode});

  Future<void> stopNode();

  Future<NodeStatusDto> getNodeStatus();

  Future<CommandOutcomeDto> submitCommandText({required String surfaceId, required String text});

  Future<CommandOutcomeDto> replyConfirmation({
    required String challengeId,
    required bool approved,
  });

  Future<CommandOutcomeDto> submitOtp({required String challengeId, required List<int> codeBytes});

  Future<CommandOutcomeDto> cancelActive({required String requestId});

  Future<CommandOutcomeDto> triggerKill({required String targetNodeId});

  Future<NodeStatusDto> setLocalKill({required bool killed});

  Future<VoiceSessionDto> voiceStart({required String surfaceId});

  Future<VoiceSessionDto> voiceStop();

  Future<VoiceSessionDto> voiceCancel();

  /// Warm "Pause Listening": blocks new captures, keeps models in RAM, never cancels an
  /// active capture. Returns the resulting paused state.
  Future<bool> voiceSetPaused({required bool paused});

  /// Starts or stops the opt-in background wake-word (KWS) listener.
  /// Returns the resulting enabled state.
  Future<bool> voiceSetWakeWord({required bool enabled, String wakePhrase = ""});

  Stream<VoicePublicEventDto> voiceSubscribePublic();

  Stream<VoicePreviewDto> voiceSubscribePreview({required String surfaceId});

  Future<void> voiceUnsubscribePreview({required String surfaceId});

  Future<String> configureVoiceModels({required String modelsRoot});

  Future<CommandOutcomeDto> replyConfirmationVoice({
    required String challengeId,
    required bool approved,
    required bool wakeWordTriggered,
    required bool pushToTalk,
  });

  Future<List<ProfileDto>> listProfiles();

  Future<ProfileDto> upsertProfile({
    required String id,
    required String name,
    required String role,
  });

  Future<ProfileDto> selectProfile({required String id});

  Future<List<ProfileDto>> deleteProfile({required String id});

  Future<List<PeerDto>> listPeers();

  Future<List<PeerProbeResultDto>> probePeers();

  Future<PairingStartDto> pairStart({
    required String pattern,
    required String peerName,
    required String addr,
    required String qrPayload,
  });

  Future<PairingStatusDto> pairStatus();

  Future<PairingStatusDto> pairConfirm({required bool accepted});

  Future<PairingStatusDto> pairCancel();

  Future<List<PeerDto>> revokePeer({required String nodeId});

  Future<List<PeerDto>> renamePeer({required String nodeId, required String name});

  Future<NodeStatusDto> setActiveTarget({required String nodeId});

  Future<List<SettingDto>> getSettings();

  Future<List<SettingDto>> setSetting({required String name, required int value});

  Future<NodeStatusDto> setVisibility({required String visibility});

  Future<List<CapabilityDto>> listCapabilities();

  /// Queries a paired Target peer for ONLY this Controller's own granted capabilities.
  Future<List<GrantEntryDto>> queryPeerGrants({required String nodeId});

  /// Lists all persisted policy grants on this Target node.
  Future<List<GrantEntryDto>> listGrants();

  Future<GrantEntryDto> setGrant({
    required String controllerId,
    required String capability,
    required String grant,
    String? label,
  });

  Future<OtpEnrollmentDto> enrollOtp({required String controllerNodeId});

  Future<AuditPageDto> listAudit({required BigInt cursor, required int limit});

  Future<AuditIntegrityDto> verifyAuditChain();

  Future<AuditExportDto> exportAuditLog();

  /// Archives a failed `audit.db` (never deletes evidence), starts a fresh signed hash chain,
  /// and returns the archive path. Requires fresh local authentication.
  Future<String> rotateAuditAfterFailure();

  Future<String> localAuthBegin();

  Future<LocalAuthStatusDto> localAuthStatus();

  Future<void> localAuthLock();

  Future<void> injectDiscoveredEndpoint({
    required String addr,
    required String ephemeralLabel,
    required bool pairingOpen,
  });

  /// Returns discovered `_ofo._tcp` LAN endpoints formatted as `"addr|label|open|closed"`.
  Future<List<String>> listDiscoveredEndpoints();
}

/// Status before the node has reported anything. Never put demo data here.
NodeStatusDto defaultNodeStatus() {
  return NodeStatusDto(
    running: false,
    mode: "",
    nodeId: "",
    displayId: "This device",
    nodeIdHex: "",
    shortNodeId: "",
    nodeIdPhrase: "",
    killed: false,
    peerCount: 0,
    controllerRole: false,
    targetRole: false,
    localUnlocked: false,
    localUnlockRemainingMs: BigInt.zero,
    voiceEnrolled: false,
    modelsConfigured: false,
    version: "",
    platform: "",
  );
}
