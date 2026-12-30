import "package:ofo_ozi/bridge/ofo_bridge.dart";
import "package:ofo_ozi/generated/bridge/api.dart" as api;

class FrbOfoBridge implements OfoBridge {
  FrbOfoBridge() : _status = defaultNodeStatus();

  api.NodeStatusDto _status;

  @override
  api.NodeStatusDto get currentStatus => _status;

  Future<void> _refreshStatus() async {
    try {
      _status = await api.getNodeStatus();
    } catch (error) {
      if (!error.toString().contains("Node is not running")) rethrow;
      _status = defaultNodeStatus();
    }
  }

  @override
  Future<api.NodeStatusDto> startNode({required String dataDir, required String mode}) async {
    _status = await api.startNode(dataDir: dataDir, mode: mode);
    return _status;
  }

  @override
  Future<void> stopNode() async {
    await api.stopNode();
    _status = defaultNodeStatus();
  }

  @override
  Future<api.NodeStatusDto> getNodeStatus() async {
    await _refreshStatus();
    return _status;
  }

  @override
  Future<api.CommandOutcomeDto> submitCommandText({
    required String surfaceId,
    required String text,
  }) {
    return api.submitCommandText(surfaceId: surfaceId, text: text);
  }

  @override
  Future<api.CommandOutcomeDto> replyConfirmation({
    required String challengeId,
    required bool approved,
  }) {
    return api.replyConfirmation(challengeId: challengeId, approved: approved);
  }

  @override
  Future<api.CommandOutcomeDto> submitOtp({
    required String challengeId,
    required List<int> codeBytes,
  }) {
    return api.submitOtp(challengeId: challengeId, codeBytes: codeBytes);
  }

  @override
  Future<api.CommandOutcomeDto> cancelActive({required String requestId}) {
    return api.cancelActive(requestId: requestId);
  }

  @override
  Future<api.CommandOutcomeDto> triggerKill({required String targetNodeId}) {
    return api.triggerKill(targetNodeId: targetNodeId);
  }

  @override
  Future<api.NodeStatusDto> setLocalKill({required bool killed}) async {
    _status = await api.setLocalKill(killed: killed);
    return _status;
  }

  @override
  Future<api.VoiceSessionDto> voiceStart({required String surfaceId}) {
    return api.voiceStart(surfaceId: surfaceId);
  }

  @override
  Future<api.VoiceSessionDto> voiceStop() => api.voiceStop();

  @override
  Future<api.VoiceSessionDto> voiceCancel() => api.voiceCancel();

  @override
  Future<bool> voiceSetPaused({required bool paused}) => api.voiceSetPaused(paused: paused);

  @override
  Future<bool> voiceSetWakeWord({required bool enabled, String wakePhrase = ""}) {
    return api.voiceSetWakeWord(enabled: enabled, wakePhrase: wakePhrase);
  }

  @override
  Stream<api.VoicePublicEventDto> voiceSubscribePublic() => api.voiceSubscribePublic();

  @override
  Stream<api.VoicePreviewDto> voiceSubscribePreview({required String surfaceId}) {
    return api.voiceSubscribePreview(surfaceId: surfaceId);
  }

  @override
  Future<void> voiceUnsubscribePreview({required String surfaceId}) {
    return api.voiceUnsubscribePreview(surfaceId: surfaceId);
  }

  @override
  Future<String> configureVoiceModels({required String modelsRoot}) async {
    final message = await api.configureVoiceModels(modelsRoot: modelsRoot);
    await _refreshStatus();
    return message;
  }

  @override
  Future<api.CommandOutcomeDto> replyConfirmationVoice({
    required String challengeId,
    required bool approved,
    required bool wakeWordTriggered,
    required bool pushToTalk,
  }) {
    return api.replyConfirmationVoice(
      challengeId: challengeId,
      approved: approved,
      wakeWordTriggered: wakeWordTriggered,
      pushToTalk: pushToTalk,
    );
  }

  @override
  Future<List<api.ProfileDto>> listProfiles() => api.listProfiles();

  @override
  Future<api.ProfileDto> upsertProfile({
    required String id,
    required String name,
    required String role,
  }) async {
    final profile = await api.upsertProfile(id: id, name: name, role: role);
    await _refreshStatus();
    return profile;
  }

  @override
  Future<api.ProfileDto> selectProfile({required String id}) async {
    final profile = await api.selectProfile(id: id);
    await _refreshStatus();
    return profile;
  }

  @override
  Future<List<api.ProfileDto>> deleteProfile({required String id}) async {
    final profiles = await api.deleteProfile(id: id);
    await _refreshStatus();
    return profiles;
  }

  @override
  Future<List<api.PeerDto>> listPeers() => api.listPeers();

  @override
  Future<List<api.PeerProbeResultDto>> probePeers() => api.probePeers();

  @override
  Future<api.PairingStartDto> pairStart({
    required String pattern,
    required String peerName,
    required String addr,
    required String qrPayload,
  }) {
    return api.pairStart(pattern: pattern, peerName: peerName, addr: addr, qrPayload: qrPayload);
  }

  @override
  Future<api.PairingStatusDto> pairStatus() => api.pairStatus();

  @override
  Future<api.PairingStatusDto> pairConfirm({required bool accepted}) async {
    final status = await api.pairConfirm(accepted: accepted);
    await _refreshStatus();
    return status;
  }

  @override
  Future<api.PairingStatusDto> pairCancel() => api.pairCancel();

  @override
  Future<List<api.PeerDto>> revokePeer({required String nodeId}) async {
    final peers = await api.revokePeer(nodeId: nodeId);
    await _refreshStatus();
    return peers;
  }

  @override
  Future<List<api.PeerDto>> renamePeer({required String nodeId, required String name}) =>
      api.renamePeer(nodeId: nodeId, name: name);

  @override
  Future<api.NodeStatusDto> setActiveTarget({required String nodeId}) async {
    _status = await api.setActiveTarget(nodeId: nodeId);
    return _status;
  }

  @override
  Future<List<api.SettingDto>> getSettings() => api.getSettings();

  @override
  Future<List<api.SettingDto>> setSetting({required String name, required int value}) {
    return api.setSetting(name: name, value: value);
  }

  @override
  Future<api.NodeStatusDto> setVisibility({required String visibility}) async {
    _status = await api.setVisibility(visibility: visibility);
    return _status;
  }

  @override
  Future<List<api.CapabilityDto>> listCapabilities() => api.listCapabilities();

  @override
  Future<List<api.GrantEntryDto>> queryPeerGrants({required String nodeId}) =>
      api.queryPeerGrants(nodeId: nodeId);

  @override
  Future<List<api.GrantEntryDto>> listGrants() => api.listGrants();

  @override
  Future<api.GrantEntryDto> setGrant({
    required String controllerId,
    required String capability,
    required String grant,
    String? label,
  }) {
    return api.setGrant(
      controllerId: controllerId,
      capability: capability,
      grant: grant,
      label: label,
    );
  }

  @override
  Future<api.OtpEnrollmentDto> enrollOtp({required String controllerNodeId}) {
    return api.enrollOtp(controllerNodeId: controllerNodeId);
  }

  @override
  Future<api.AuditPageDto> listAudit({required BigInt cursor, required int limit}) {
    return api.listAudit(cursor: cursor, limit: limit);
  }

  @override
  Future<api.AuditIntegrityDto> verifyAuditChain() => api.verifyAuditChain();

  @override
  Future<api.AuditExportDto> exportAuditLog() => api.exportAuditLog();

  @override
  Future<String> rotateAuditAfterFailure() => api.rotateAuditAfterFailure();

  @override
  Future<String> localAuthBegin() => api.localAuthBegin();

  @override
  Future<api.LocalAuthStatusDto> localAuthStatus() => api.localAuthStatus();

  @override
  Future<void> localAuthLock() async {
    await api.localAuthLock();
    await _refreshStatus();
  }

  @override
  Future<void> injectDiscoveredEndpoint({
    required String addr,
    required String ephemeralLabel,
    required bool pairingOpen,
  }) {
    return api.injectDiscoveredEndpoint(
      addr: addr,
      ephemeralLabel: ephemeralLabel,
      pairingOpen: pairingOpen,
    );
  }

  @override
  Future<List<String>> listDiscoveredEndpoints() => api.listDiscoveredEndpoints();
}
