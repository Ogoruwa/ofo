import "package:ofo_ozi/bridge/ofo_bridge.dart";
import "package:ofo_ozi/generated/bridge/api.dart";

/// Thin web client `OfoBridge` transport slot (WebSocket over local bridge, no WASM,
/// no `dart:io`, and no `dart:ffi`).
class WebSocketOfoBridge implements OfoBridge {
  WebSocketOfoBridge({Uri? endpoint})
    : endpoint = endpoint ?? Uri.parse("ws://127.0.0.1:15815/ofo"),
      _status = defaultNodeStatus();

  final Uri endpoint;
  final NodeStatusDto _status;

  Never _notImplemented(String method) {
    throw UnimplementedError(
      "WebSocketOfoBridge.$method is reserved for the thin web client ($endpoint).",
    );
  }

  @override
  NodeStatusDto get currentStatus => _status;

  @override
  Future<NodeStatusDto> startNode({required String dataDir, required String mode}) async =>
      _notImplemented("startNode");

  @override
  Future<void> stopNode() async {}

  @override
  Future<NodeStatusDto> getNodeStatus() async => _notImplemented("getNodeStatus");

  @override
  Future<CommandOutcomeDto> submitCommandText({
    required String surfaceId,
    required String text,
  }) async => _notImplemented("submitCommandText");

  @override
  Future<CommandOutcomeDto> replyConfirmation({
    required String challengeId,
    required bool approved,
  }) async => _notImplemented("replyConfirmation");

  @override
  Future<CommandOutcomeDto> replyConfirmationVoice({
    required String challengeId,
    required bool approved,
    required bool wakeWordTriggered,
    required bool pushToTalk,
  }) async => _notImplemented("replyConfirmationVoice");

  @override
  Future<CommandOutcomeDto> submitOtp({
    required String challengeId,
    required List<int> codeBytes,
  }) async => _notImplemented("submitOtp");

  @override
  Future<CommandOutcomeDto> cancelActive({required String requestId}) async =>
      _notImplemented("cancelActive");

  @override
  Future<CommandOutcomeDto> triggerKill({required String targetNodeId}) async =>
      _notImplemented("triggerKill");

  @override
  Future<NodeStatusDto> setLocalKill({required bool killed}) async =>
      _notImplemented("setLocalKill");

  @override
  Future<VoiceSessionDto> voiceStart({required String surfaceId}) async =>
      _notImplemented("voiceStart");

  @override
  Future<VoiceSessionDto> voiceStop() async => _notImplemented("voiceStop");

  @override
  Future<VoiceSessionDto> voiceCancel() async => _notImplemented("voiceCancel");

  @override
  Future<bool> voiceSetPaused({required bool paused}) async => _notImplemented("voiceSetPaused");

  @override
  Future<bool> voiceSetWakeWord({required bool enabled, String wakePhrase = ""}) async =>
      _notImplemented("voiceSetWakeWord");

  @override
  Stream<VoicePublicEventDto> voiceSubscribePublic() => Stream<VoicePublicEventDto>.error(
    UnimplementedError("WebSocketOfoBridge.voiceSubscribePublic is not yet wired ($endpoint)."),
  );

  @override
  Stream<VoicePreviewDto> voiceSubscribePreview({required String surfaceId}) =>
      Stream<VoicePreviewDto>.error(
        UnimplementedError(
          "WebSocketOfoBridge.voiceSubscribePreview is not yet wired ($endpoint).",
        ),
      );

  @override
  Future<void> voiceUnsubscribePreview({required String surfaceId}) async =>
      _notImplemented("voiceUnsubscribePreview");

  @override
  Future<String> configureVoiceModels({required String modelsRoot}) async =>
      _notImplemented("configureVoiceModels");

  @override
  Future<List<ProfileDto>> listProfiles() async => _notImplemented("listProfiles");

  @override
  Future<ProfileDto> upsertProfile({
    required String id,
    required String name,
    required String role,
  }) async => _notImplemented("upsertProfile");

  @override
  Future<ProfileDto> selectProfile({required String id}) async => _notImplemented("selectProfile");

  @override
  Future<List<ProfileDto>> deleteProfile({required String id}) async =>
      _notImplemented("deleteProfile");

  @override
  Future<List<PeerDto>> listPeers() async => _notImplemented("listPeers");

  @override
  Future<PairingStartDto> pairStart({
    required String pattern,
    required String peerName,
    required String addr,
    required String qrPayload,
  }) async => _notImplemented("pairStart");

  @override
  Future<PairingStatusDto> pairStatus() async => _notImplemented("pairStatus");

  @override
  Future<PairingStatusDto> pairConfirm({required bool accepted}) async =>
      _notImplemented("pairConfirm");

  @override
  Future<PairingStatusDto> pairCancel() async => _notImplemented("pairCancel");

  @override
  Future<List<PeerProbeResultDto>> probePeers() async => _notImplemented("probePeers");

  @override
  Future<List<PeerDto>> revokePeer({required String nodeId}) async => _notImplemented("revokePeer");

  @override
  Future<List<PeerDto>> renamePeer({required String nodeId, required String name}) async =>
      _notImplemented("renamePeer");

  @override
  Future<NodeStatusDto> setActiveTarget({required String nodeId}) async =>
      _notImplemented("setActiveTarget");

  @override
  Future<List<SettingDto>> getSettings() async => _notImplemented("getSettings");

  @override
  Future<List<SettingDto>> setSetting({required String name, required int value}) async =>
      _notImplemented("setSetting");

  @override
  Future<NodeStatusDto> setVisibility({required String visibility}) async =>
      _notImplemented("setVisibility");

  @override
  Future<List<CapabilityDto>> listCapabilities() async => _notImplemented("listCapabilities");

  @override
  Future<List<GrantEntryDto>> queryPeerGrants({required String nodeId}) async =>
      _notImplemented("queryPeerGrants");

  @override
  Future<List<GrantEntryDto>> listGrants() async => _notImplemented("listGrants");

  @override
  Future<GrantEntryDto> setGrant({
    required String controllerId,
    required String capability,
    required String grant,
    String? label,
  }) async => _notImplemented("setGrant");

  @override
  Future<OtpEnrollmentDto> enrollOtp({required String controllerNodeId}) async =>
      _notImplemented("enrollOtp");

  @override
  @override
  Future<AuditPageDto> listAudit({required BigInt cursor, required int limit}) async =>
      _notImplemented("listAudit");

  @override
  Future<AuditIntegrityDto> verifyAuditChain() async => _notImplemented("verifyAuditChain");

  @override
  Future<AuditExportDto> exportAuditLog() async => _notImplemented("exportAuditLog");

  @override
  Future<String> rotateAuditAfterFailure() async => _notImplemented("rotateAuditAfterFailure");

  @override
  Future<String> localAuthBegin() async => _notImplemented("localAuthBegin");

  @override
  Future<LocalAuthStatusDto> localAuthStatus() async => _notImplemented("localAuthStatus");

  @override
  Future<void> localAuthLock() async => _notImplemented("localAuthLock");

  @override
  Future<void> injectDiscoveredEndpoint({
    required String addr,
    required String ephemeralLabel,
    required bool pairingOpen,
  }) async {}

  @override
  Future<List<String>> listDiscoveredEndpoints() async =>
      _notImplemented("listDiscoveredEndpoints");
}
