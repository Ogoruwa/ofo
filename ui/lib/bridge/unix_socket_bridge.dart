import "dart:async";
import "dart:convert";
import "dart:io";
import "dart:math";
import "dart:typed_data";

import "package:fixnum/fixnum.dart";
import "package:ofo_ozi/bridge/ofo_bridge.dart";
import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/generated/proto/ofo/ofo.pb.dart" as pb;

/// Protocol version matching `crates/ofo-proto` (`PROTOCOL_VERSION`).
const int _protocolVersion = 1;

/// Maximum `PlainFrameCodec` payload length (`u16::MAX`).
const int _maxFrameLength = 65535;

/// Linux desktop `OfoBridge` transport backed by `ofod`'s split `0600` Unix domain sockets:
/// - **Control API** (`controlSocketPath`): `voice.*` commands and public/preview events
/// - **Target Admin API** (`adminSocketPath`): status, visibility, kill, pairing, policy, audit
///
/// Implements `crates/ofo-proto`'s `PlainFrameCodec` directly (2-byte big-endian length prefix +
/// protobuf-encoded `ofo.v1.Frame`) with zero extra Dart dependencies. All `dart:io` imports stay
/// confined to this file and `bridge_factory_io.dart`.
class UnixSocketOfoBridge implements OfoBridge {
  UnixSocketOfoBridge({String? controlSocketPath, String? adminSocketPath})
    : controlSocketPath =
          controlSocketPath ?? _defaultSocketPath("OFO_CONTROL_SOCKET", "control.sock"),
      adminSocketPath = adminSocketPath ?? _defaultSocketPath("OFO_ADMIN_SOCKET", "admin.sock"),
      _status = defaultNodeStatus();

  final String controlSocketPath;
  final String adminSocketPath;
  NodeStatusDto _status;

  Socket? _voiceSocket;
  final StreamController<VoicePublicEventDto> _publicEvents =
      StreamController<VoicePublicEventDto>.broadcast();
  final StreamController<VoicePreviewDto> _previewEvents =
      StreamController<VoicePreviewDto>.broadcast();
  final Map<String, Completer<_DecodedFrame>> _pendingVoiceReplies = {};
  String _lastSurfaceId = "home";
  final _random = Random.secure();

  /// Mirrors `libofo_node::ipc::resolve_ipc_socket_paths_from_env`.
  ///
  /// Resolution order per socket:
  /// 1. `OFO_CONTROL_SOCKET` / `OFO_ADMIN_SOCKET` (when non-empty after trimming).
  /// 2. Windows: throws [UnsupportedError] (named-pipe IPC not yet supported).
  /// 3. macOS: `$HOME/Library/Application Support/ofo/run/{control,admin}.sock`.
  /// 4. Linux/other Unix: `$XDG_RUNTIME_DIR/ofo/{control,admin}.sock`, then
  ///    `$XDG_DATA_HOME/ofo/run/{control,admin}.sock`, then
  ///    `$HOME/.local/share/ofo/run/{control,admin}.sock`.
  static ({String control, String admin}) resolveSocketPathsForEnv({
    required bool isMacOS,
    required bool isWindows,
    required Map<String, String> env,
  }) {
    final maxLen = isMacOS ? 103 : 107;
    final control = _resolveOneSocketPath(
      isMacOS: isMacOS,
      isWindows: isWindows,
      env: env,
      envKey: "OFO_CONTROL_SOCKET",
      socketName: "control.sock",
      maxLen: maxLen,
    );
    final admin = _resolveOneSocketPath(
      isMacOS: isMacOS,
      isWindows: isWindows,
      env: env,
      envKey: "OFO_ADMIN_SOCKET",
      socketName: "admin.sock",
      maxLen: maxLen,
    );
    return (control: control, admin: admin);
  }

  static void checkUnixSocketPathLen(String path, int maxLen) {
    final byteLen = utf8.encode(path).length;
    if (byteLen > maxLen) {
      throw StateError(
        "IPC socket path too long ($byteLen bytes > max $maxLen bytes): $path. "
        "Override with OFO_CONTROL_SOCKET / OFO_ADMIN_SOCKET.",
      );
    }
  }

  static String? _nonEmptyEnv(Map<String, String> env, String key) {
    final value = env[key]?.trim();
    return (value == null || value.isEmpty) ? null : value;
  }

  static String _resolveOneSocketPath({
    required bool isMacOS,
    required bool isWindows,
    required Map<String, String> env,
    required String envKey,
    required String socketName,
    required int maxLen,
  }) {
    if (isWindows) {
      throw UnsupportedError("Windows named-pipe IPC is not yet supported.");
    }
    final override = _nonEmptyEnv(env, envKey);
    if (override != null) {
      checkUnixSocketPathLen(override, maxLen);
      return override;
    }

    final String path;
    if (isMacOS) {
      final home = _nonEmptyEnv(env, "HOME");
      if (home == null) {
        throw StateError(
          "Cannot resolve macOS IPC socket path for $socketName: HOME is unset. "
          "Set $envKey or HOME.",
        );
      }
      path = "$home/Library/Application Support/ofo/run/$socketName";
    } else {
      final runtimeDir = _nonEmptyEnv(env, "XDG_RUNTIME_DIR");
      final dataHome = _nonEmptyEnv(env, "XDG_DATA_HOME");
      final home = _nonEmptyEnv(env, "HOME");
      if (runtimeDir != null) {
        path = "$runtimeDir/ofo/$socketName";
      } else if (dataHome != null) {
        path = "$dataHome/ofo/run/$socketName";
      } else if (home != null) {
        path = "$home/.local/share/ofo/run/$socketName";
      } else {
        throw StateError(
          "Cannot resolve Linux IPC socket path for $socketName: XDG_RUNTIME_DIR, "
          "XDG_DATA_HOME, and HOME are all unset. Set $envKey.",
        );
      }
    }

    checkUnixSocketPathLen(path, maxLen);
    return path;
  }

  static String _defaultSocketPath(String envKey, String socketName) {
    final paths = resolveSocketPathsForEnv(
      isMacOS: Platform.isMacOS,
      isWindows: Platform.isWindows,
      env: Platform.environment,
    );
    return envKey == "OFO_CONTROL_SOCKET" ? paths.control : paths.admin;
  }

  Future<Socket> connectControl({Duration timeout = const Duration(seconds: 5)}) {
    return _connectUnixSocket(controlSocketPath, label: "Control API", timeout: timeout);
  }

  Future<Socket> connectAdmin({Duration timeout = const Duration(seconds: 5)}) {
    return _connectUnixSocket(adminSocketPath, label: "Target Admin API", timeout: timeout);
  }

  Future<Socket> _connectUnixSocket(
    String path, {
    required String label,
    required Duration timeout,
  }) async {
    if (Platform.isWindows) {
      throw UnsupportedError(
        "Windows named-pipe IPC ($path) is not yet supported: dart:io Socket cannot open "
        "\\\\.\\pipe\\... endpoints, and ofod currently listens on Unix domain sockets only.",
      );
    }
    final addr = InternetAddress(path, type: InternetAddressType.unix);
    try {
      return await Socket.connect(addr, 0, timeout: timeout);
    } on SocketException catch (err) {
      throw StateError(
        "Cannot connect to ofod $label socket at $path (is ofod running?): ${err.message}",
      );
    }
  }

  Uint8List _randomId16() {
    final out = Uint8List(16);
    for (var i = 0; i < out.length; i++) {
      out[i] = _random.nextInt(256);
    }
    return out;
  }

  Future<_DecodedResult> _callAdmin(
    String capability, {
    List<_IpcArg> args = const [],
    Duration timeout = const Duration(seconds: 5),
  }) async {
    final socket = await connectAdmin(timeout: timeout);
    try {
      final frameBytes = _encodeCommandFrame(id: _randomId16(), capability: capability, args: args);
      _writeFrame(socket, frameBytes);
      final reader = _FrameStreamReader(socket);
      final reply = await reader.nextFrame().timeout(timeout);
      if (reply == null) {
        throw StateError("ofod closed admin socket before responding to $capability.");
      }
      if (reply.error != null) {
        throw StateError("${reply.error!.message} (code ${reply.error!.code})");
      }
      final result = reply.result;
      if (result == null) {
        throw StateError("Unexpected frame received from admin socket for $capability.");
      }
      return result;
    } finally {
      await socket.close();
    }
  }

  Future<_DecodedFrame> _callControlFrame(
    Uint8List frameBytes, {
    required String label,
    Duration timeout = const Duration(seconds: 5),
  }) async {
    final socket = await connectControl(timeout: timeout);
    try {
      _writeFrame(socket, frameBytes);
      final reader = _FrameStreamReader(socket);
      final reply = await reader.nextFrame().timeout(timeout);
      if (reply == null) {
        throw StateError("ofod closed control socket before responding to $label.");
      }
      if (reply.error != null) {
        throw StateError("${reply.error!.message} (code ${reply.error!.code})");
      }
      return reply;
    } finally {
      await socket.close();
    }
  }

  Future<_DecodedResult> _callControl(
    Uint8List frameBytes, {
    required String label,
    Duration timeout = const Duration(seconds: 5),
  }) async {
    final reply = await _callControlFrame(frameBytes, label: label, timeout: timeout);
    final result = reply.result;
    if (result == null) {
      throw StateError("Unexpected frame received from control socket for $label.");
    }
    return result;
  }

  Future<Socket> _ensureVoiceSocket() async {
    final existing = _voiceSocket;
    if (existing != null) return existing;

    final socket = await connectControl();
    _voiceSocket = socket;
    final reader = _FrameStreamReader(socket);

    unawaited(() async {
      try {
        while (true) {
          final frame = await reader.nextFrame();
          if (frame == null) break;
          if (frame.event != null) {
            _handleVoiceEvent(frame.event!);
          } else {
            final replyId = frame.result?.requestId ?? frame.error?.requestId ?? "";
            Completer<_DecodedFrame>? pending;
            if (replyId.isNotEmpty) {
              pending = _pendingVoiceReplies.remove(replyId);
            } else if (_pendingVoiceReplies.length == 1) {
              final soleKey = _pendingVoiceReplies.keys.first;
              pending = _pendingVoiceReplies.remove(soleKey);
            }
            if (pending != null && !pending.isCompleted) {
              pending.complete(frame);
            }
          }
        }
      } catch (err) {
        for (final pending in _pendingVoiceReplies.values) {
          if (!pending.isCompleted) pending.completeError(err);
        }
        _pendingVoiceReplies.clear();
      } finally {
        for (final pending in _pendingVoiceReplies.values) {
          if (!pending.isCompleted) {
            pending.completeError(StateError("ofod closed control socket unexpectedly."));
          }
        }
        _pendingVoiceReplies.clear();
        _voiceSocket = null;
      }
    }());

    // Subscribe to public/preview events on this single owning connection.
    await _sendControlCommand("voice.subscribe");
    return socket;
  }

  Future<_DecodedResult> _sendSocketCommand(
    String capability, {
    List<_IpcArg> args = const [],
    required Duration timeout,
  }) async {
    final socket = await _ensureVoiceSocket();
    final reqId = _randomId16();
    final reqKey = _bytesToHex(reqId);
    final completer = Completer<_DecodedFrame>();
    _pendingVoiceReplies[reqKey] = completer;
    try {
      _writeFrame(socket, _encodeCommandFrame(id: reqId, capability: capability, args: args));
      final frame = await completer.future.timeout(timeout);
      if (frame.error != null) {
        throw StateError("${frame.error!.message} (code ${frame.error!.code})");
      }
      final result = frame.result;
      if (result == null) {
        throw StateError("Unexpected frame received from control socket for $capability.");
      }
      return result;
    } finally {
      _pendingVoiceReplies.remove(reqKey);
    }
  }

  /// Sends a user-initiated command over the voice socket (default 65 s timeout to cover
  /// long-running Target actions such as `device.ring`).
  Future<_DecodedResult> _sendUserCommand(
    String capability, {
    List<_IpcArg> args = const [],
    Duration timeout = const Duration(seconds: 65),
  }) => _sendSocketCommand(capability, args: args, timeout: timeout);

  /// Sends a lightweight voice control/lifecycle operation over the voice socket
  /// (default 10 s timeout).
  Future<_DecodedResult> _sendControlCommand(
    String capability, {
    List<_IpcArg> args = const [],
    Duration timeout = const Duration(seconds: 10),
  }) => _sendSocketCommand(capability, args: args, timeout: timeout);

  void _handleVoiceEvent(_DecodedEvent ev) {
    final map = ev.argMap;
    switch (ev.name) {
      case "voice.mic_active":
        _publicEvents.add(VoicePublicEventDto(kind: "mic_active", active: map.boolVal("active")));
      case "voice.standby":
        _publicEvents.add(VoicePublicEventDto(kind: "standby", active: map.boolVal("paused")));
      case "voice.timed_out":
        _publicEvents.add(const VoicePublicEventDto(kind: "timed_out", succeeded: false));
      case "voice.wake_detected":
        _publicEvents.add(const VoicePublicEventDto(kind: "wake_detected"));
      case "voice.listening_started":
        _publicEvents.add(const VoicePublicEventDto(kind: "listening_started"));
      case "voice.listening_ended":
        _publicEvents.add(
          VoicePublicEventDto(
            kind: "listening_ended",
            vadMs: _bigIntOrNull(map.intVal("vad_ms")),
            sttMs: _bigIntOrNull(map.intVal("stt_ms")),
          ),
        );
      case "voice.parsed":
        _publicEvents.add(
          VoicePublicEventDto(kind: "parsed", hypothesisCount: map.intVal("hypothesis_count")),
        );
      case "voice.dispatched":
        _publicEvents.add(
          VoicePublicEventDto(kind: "dispatched", targetTier: map.intVal("target_tier")),
        );
      case "voice.completed":
        _publicEvents.add(
          VoicePublicEventDto(
            kind: "completed",
            succeeded: map.boolVal("succeeded"),
            totalMs: _bigIntOrNull(map.intVal("total_ms")),
          ),
        );
      case "voice.preview":
        _previewEvents.add(
          VoicePreviewDto(
            surfaceId: map.strVal("surface_id") ?? "",
            heardText: map.strVal("heard_text") ?? "",
            dispatchedMessage: map.strVal("dispatched_message") ?? "",
            challengeId: map.strVal("challenge_id"),
            otpRequired: map.boolVal("otp_required") ?? false,
            tier: map.intVal("tier"),
          ),
        );
    }
  }

  static BigInt? _bigIntOrNull(int? v) => v == null ? null : BigInt.from(v);

  @override
  NodeStatusDto get currentStatus => _status;

  @override
  Future<NodeStatusDto> startNode({required String dataDir, required String mode}) async {
    // Desktop daemon lifecycle is managed by `ofod`; refresh status from admin.sock.
    return getNodeStatus();
  }

  @override
  Future<void> stopNode() async {
    await _voiceSocket?.close();
    _voiceSocket = null;
    _status = defaultNodeStatus();
  }

  @override
  Future<NodeStatusDto> getNodeStatus() async {
    final res = await _callAdmin("admin.status");
    final v = res.argMap;
    final mode = v.strVal("mode") ?? "";
    final port = v.intVal("listening_port");
    final host = v.strVal("advertised_hostname");
    _status = NodeStatusDto(
      running: true,
      mode: mode,
      nodeId: v.strVal("display_id") ?? "",
      displayId: v.strVal("display_id") ?? "This device",
      nodeIdHex: v.strVal("node_id_hex") ?? "",
      shortNodeId: v.strVal("short_node_id") ?? v.strVal("display_id") ?? "",
      nodeIdPhrase: v.strVal("node_id_phrase") ?? "",
      visibility: v.strVal("visibility"),
      killed: v.boolVal("killed") ?? false,
      peerCount: v.intVal("peer_count") ?? 0,
      activeTargetNodeId: v.strVal("active_target_node_id"),
      controllerRole: mode == "controller" || mode == "dual",
      targetRole: mode == "target" || mode == "dual",
      listenAddr: (port != null && host != null) ? "$host:$port" : null,
      mdnsLabel: v.strVal("mdns_label"),
      localUnlocked: v.boolVal("local_unlocked") ?? false,
      localUnlockRemainingMs: BigInt.from(v.intVal("local_unlock_remaining_ms") ?? 0),
      voiceEnrolled: false,
      modelsConfigured: v.boolVal("models_configured") ?? false,
      version: v.strVal("version") ?? "",
      platform: v.strVal("platform") ?? "",
    );
    return _status;
  }

  CommandOutcomeDto _outcomeFromResult(
    _DecodedResult res, {
    required String surfaceId,
    String? requestId,
    String? challengeId,
    String? capability,
  }) {
    final ok = res.status == 1;
    final statusLabel =
        res.argMap.strVal("status") ??
        switch (res.status) {
          1 => "ok",
          4 => "cancelled",
          _ => "error",
        };
    return CommandOutcomeDto(
      status: statusLabel,
      message: res.argMap.strVal("message") ?? (ok ? "Done." : "Request failed."),
      surfaceId: surfaceId,
      requestId: requestId,
      challengeId: challengeId ?? res.argMap.strVal("challenge_id"),
      capability: capability,
      targetLabel: res.argMap.strVal("target_label"),
      dispatchAttempted: true,
      freshUnlockRequired: false,
      otpRequired: false,
      resultStatus: statusLabel,
      pendingRequestIds: const [],
    );
  }

  @override
  Future<CommandOutcomeDto> submitCommandText({
    required String surfaceId,
    required String text,
  }) async {
    _lastSurfaceId = surfaceId;
    final reqId = _randomId16();
    final reqIdHex = _bytesToHex(reqId);
    final frame = await _callControlFrame(
      _encodeCommandFrame(
        id: reqId,
        capability: "command.text",
        args: [_IpcArg.strArg("surface_id", surfaceId), _IpcArg.strArg("text", text.trim())],
      ),
      label: "submitCommandText",
      timeout: const Duration(seconds: 65),
    );
    final confirm = frame.confirmationRequest;
    if (confirm != null) {
      return CommandOutcomeDto(
        status: "confirmation_required",
        message: "Confirmation required.",
        surfaceId: surfaceId,
        requestId: confirm.requestIdHex.isNotEmpty ? confirm.requestIdHex : reqIdHex,
        challengeId: confirm.challengeIdHex,
        capability: text.trim(),
        dispatchAttempted: true,
        freshUnlockRequired: confirm.kind == 2 || confirm.kind == 3,
        otpRequired: confirm.kind == 2 || confirm.kind == 3,
        resultStatus: "confirmation_required",
        pendingRequestIds: const [],
      );
    }
    final res = frame.result;
    if (res == null) {
      throw StateError("Unexpected frame received from control socket for submitCommandText.");
    }
    return _outcomeFromResult(
      res,
      surfaceId: surfaceId,
      requestId: reqIdHex,
      capability: text.trim(),
    );
  }

  @override
  Future<CommandOutcomeDto> replyConfirmation({
    required String challengeId,
    required bool approved,
  }) async {
    final res = await _callControl(
      _encodeConfirmationReplyFrame(
        challengeId: _idBytesFromString(challengeId),
        approved: approved,
      ),
      label: "replyConfirmation",
    );
    return _outcomeFromResult(res, surfaceId: _lastSurfaceId, challengeId: challengeId);
  }

  @override
  Future<CommandOutcomeDto> replyConfirmationVoice({
    required String challengeId,
    required bool approved,
    required bool wakeWordTriggered,
    required bool pushToTalk,
  }) async {
    final res = await _sendUserCommand(
      "voice.confirm",
      args: [
        _IpcArg.strArg("challenge_id", challengeId),
        _IpcArg.boolArg("approved", approved),
        _IpcArg.boolArg("wake_word_triggered", wakeWordTriggered),
        _IpcArg.boolArg("push_to_talk", pushToTalk),
      ],
    );
    return _outcomeFromResult(res, surfaceId: _lastSurfaceId, challengeId: challengeId);
  }

  @override
  Future<CommandOutcomeDto> submitOtp({
    required String challengeId,
    required List<int> codeBytes,
  }) async {
    final otp = utf8.decode(codeBytes);
    final res = await _callControl(
      _encodeConfirmationReplyFrame(
        challengeId: _idBytesFromString(challengeId),
        approved: true,
        otp: otp,
      ),
      label: "submitOtp",
    );
    return _outcomeFromResult(res, surfaceId: _lastSurfaceId, challengeId: challengeId);
  }

  @override
  Future<CommandOutcomeDto> cancelActive({required String requestId}) async {
    final res = await _callControl(
      _encodeCancelFrame(requestId: _idBytesFromString(requestId)),
      label: "cancelActive",
    );
    return _outcomeFromResult(res, surfaceId: _lastSurfaceId, requestId: requestId);
  }

  @override
  Future<CommandOutcomeDto> triggerKill({required String targetNodeId}) async {
    final res = await _callAdmin(
      "admin.kill.remote",
      args: [_IpcArg.strArg("target_node_id", targetNodeId)],
    );
    return _outcomeFromResult(res, surfaceId: _lastSurfaceId, capability: "control.kill");
  }

  @override
  Future<NodeStatusDto> setLocalKill({required bool killed}) async {
    await _callAdmin("admin.kill.local", args: [_IpcArg.boolArg("killed", killed)]);
    return getNodeStatus();
  }

  @override
  Future<VoiceSessionDto> voiceStart({required String surfaceId}) async {
    _lastSurfaceId = surfaceId;
    final res = await _sendControlCommand(
      "voice.start",
      args: [_IpcArg.strArg("surface_id", surfaceId)],
    );
    return VoiceSessionDto(
      surfaceId: surfaceId,
      micActive: res.argMap.boolVal("mic_active") ?? true,
      processing: false,
    );
  }

  @override
  Future<VoiceSessionDto> voiceStop() async {
    final res = await _sendControlCommand("voice.stop");
    return VoiceSessionDto(
      surfaceId: "",
      micActive: res.argMap.boolVal("mic_active") ?? false,
      processing: res.argMap.boolVal("processing") ?? false,
    );
  }

  @override
  Future<VoiceSessionDto> voiceCancel() async {
    final res = await _sendControlCommand("voice.cancel");
    return VoiceSessionDto(
      surfaceId: "",
      micActive: res.argMap.boolVal("mic_active") ?? false,
      processing: false,
    );
  }

  @override
  Future<bool> voiceSetPaused({required bool paused}) async {
    final res = await _sendControlCommand(paused ? "voice.pause" : "voice.resume");
    return res.argMap.boolVal("paused") ?? paused;
  }

  @override
  Future<bool> voiceSetWakeWord({required bool enabled, String wakePhrase = ""}) async {
    final res = await _sendControlCommand(
      "voice.set_wake_word",
      args: [_IpcArg.boolArg("enabled", enabled), _IpcArg.strArg("wake_phrase", wakePhrase)],
      timeout: const Duration(seconds: 30),
    );
    return res.argMap.boolVal("enabled") ?? enabled;
  }

  @override
  Stream<VoicePublicEventDto> voiceSubscribePublic() {
    unawaited(_ensureVoiceSocket());
    return _publicEvents.stream;
  }

  @override
  Stream<VoicePreviewDto> voiceSubscribePreview({required String surfaceId}) {
    unawaited(_ensureVoiceSocket());
    return _previewEvents.stream.where((p) => p.surfaceId == surfaceId);
  }

  @override
  Future<void> voiceUnsubscribePreview({required String surfaceId}) async {
    if (_voiceSocket == null) return;
    await _sendControlCommand("voice.unsubscribe", args: [_IpcArg.strArg("surface_id", surfaceId)]);
  }

  @override
  Future<String> configureVoiceModels({required String modelsRoot}) async {
    final res = await _callAdmin(
      "admin.voice.configure",
      args: [_IpcArg.strArg("models_root", modelsRoot)],
      timeout: const Duration(seconds: 60),
    );
    await getNodeStatus();
    return res.argMap.strVal("message") ?? "Voice models verified and loaded.";
  }

  ProfileDto _profileFromItem(_DecodedChoice item) {
    final decoded = jsonDecode(item.label) as Map<String, dynamic>;
    return ProfileDto(
      id: (decoded["id"] as String?) ?? item.id,
      name: (decoded["name"] as String?) ?? "",
      role: (decoded["role"] as String?) ?? "member",
      createdAtUnixMs: BigInt.from((decoded["created_at_unix_ms"] as num?)?.toInt() ?? 0),
      active: (decoded["active"] as bool?) ?? false,
    );
  }

  @override
  Future<List<ProfileDto>> listProfiles() async {
    final res = await _callAdmin("admin.profiles.list");
    return res.items.map(_profileFromItem).toList(growable: false);
  }

  @override
  Future<ProfileDto> upsertProfile({
    required String id,
    required String name,
    required String role,
  }) async {
    final res = await _callAdmin(
      "admin.profiles.upsert",
      args: [_IpcArg.strArg("id", id), _IpcArg.strArg("name", name), _IpcArg.strArg("role", role)],
    );
    final v = res.argMap;
    return ProfileDto(
      id: v.strVal("id") ?? id,
      name: v.strVal("name") ?? name,
      role: v.strVal("role") ?? role,
      createdAtUnixMs: BigInt.from(v.intVal("created_at_unix_ms") ?? 0),
      active: v.boolVal("active") ?? false,
    );
  }

  @override
  Future<ProfileDto> selectProfile({required String id}) async {
    final res = await _callAdmin("admin.profiles.select", args: [_IpcArg.strArg("id", id)]);
    final v = res.argMap;
    return ProfileDto(
      id: v.strVal("id") ?? id,
      name: v.strVal("name") ?? "",
      role: v.strVal("role") ?? "member",
      createdAtUnixMs: BigInt.from(v.intVal("created_at_unix_ms") ?? 0),
      active: v.boolVal("active") ?? true,
    );
  }

  @override
  Future<List<ProfileDto>> deleteProfile({required String id}) async {
    final res = await _callAdmin("admin.profiles.delete", args: [_IpcArg.strArg("id", id)]);
    return res.items.map(_profileFromItem).toList(growable: false);
  }

  @override
  Future<List<PeerDto>> listPeers() async {
    final res = await _callAdmin("admin.pair.list");
    return res.items.map(_peerFromItem).toList(growable: false);
  }

  PeerDto _peerFromItem(_DecodedChoice item) {
    final decoded = jsonDecode(item.label) as Map<String, Object?>;
    final isActive = _status.activeTargetNodeId != null && _status.activeTargetNodeId == item.id;
    final phrase = (decoded["phrase"] as String?) ?? "";
    final rawLabel = ((decoded["label"] as String?) ?? "").trim();
    final name = rawLabel.isNotEmpty ? rawLabel : phrase;
    final lastSeen = (decoded["last_seen_unix_ms"] as num?)?.toInt() ?? 0;
    return PeerDto(
      nodeId: item.id,
      nodeIdHex: (decoded["node_id_hex"] as String?) ?? "",
      name: name,
      phrase: phrase,
      role: (decoded["role"] as String?) ?? "peer",
      revoked: (decoded["revoked"] as bool?) ?? false,
      activeTarget: isActive,
      otpEnrolled: (decoded["otp_enrolled"] as bool?) ?? false,
      lastSeenUnixMs: BigInt.from(lastSeen),
      platform: (decoded["platform"] as String?) ?? "",
      version: (decoded["version"] as String?) ?? "",
      controllerVersion: (decoded["controller_version"] as String?) ?? "",
      targetVersion: (decoded["target_version"] as String?) ?? "",
    );
  }

  @override
  Future<PairingStartDto> pairStart({
    required String pattern,
    required String peerName,
    required String addr,
    required String qrPayload,
  }) async {
    final trimmedAddr = addr.trim();
    final trimmedQr = qrPayload.trim();
    final trimmedName = peerName.trim();
    final args = <_IpcArg>[
      _IpcArg.strArg("pattern", pattern),
      if (trimmedName.isNotEmpty) _IpcArg.strArg("peer_name", trimmedName),
      if (trimmedAddr.isNotEmpty) _IpcArg.strArg("addr", trimmedAddr),
      if (trimmedQr.isNotEmpty) _IpcArg.strArg("qr_payload", trimmedQr),
    ];
    final res = await _callAdmin(
      "admin.pair.start",
      args: args,
      timeout: const Duration(seconds: 60),
    );
    final v = res.argMap;
    final timeoutSecs = v.intVal("timeout_secs") ?? 90;
    final addrsRaw = v.strVal("listen_addrs") ?? "";
    final isInitiator = trimmedAddr.isNotEmpty || trimmedQr.isNotEmpty;
    return PairingStartDto(
      role: v.strVal("role") ?? (isInitiator ? "controller" : "target"),
      pattern: v.strVal("pattern") ?? pattern,
      timeoutSecs: timeoutSecs,
      remainingMs: BigInt.from(timeoutSecs * 1000),
      listenAddrs: addrsRaw.isEmpty ? const [] : addrsRaw.split(","),
      qrPayload: v.strVal("qr_payload"),
      pendingSas: false,
      message: v.strVal("message") ?? "Pairing mode open.",
    );
  }

  @override
  Future<PairingStatusDto> pairStatus() async {
    final res = await _callAdmin("admin.pair.status");
    final v = res.argMap;
    final pendingSas = v.boolVal("pending_sas") ?? false;
    final active = v.boolVal("active") ?? pendingSas;
    final lastError = v.strVal("last_error");
    return PairingStatusDto(
      active: active,
      remainingMs: BigInt.from(v.intVal("remaining_ms") ?? 0),
      pendingSas: pendingSas,
      peerDisplayId: v.strVal("peer_display_id"),
      sasCode: v.strVal("sas_code"),
      lastPeerDisplayId: v.strVal("last_peer_display_id"),
      lastError: lastError,
      message: (lastError != null && lastError.isNotEmpty)
          ? lastError
          : pendingSas
          ? "Verify SAS code."
          : active
          ? "Pairing mode open."
          : "No pending pairing verification.",
    );
  }

  @override
  Future<PairingStatusDto> pairConfirm({required bool accepted}) async {
    await _callAdmin("admin.pair.confirm", args: [_IpcArg.boolArg("approved", accepted)]);
    await getNodeStatus();
    return PairingStatusDto(
      active: false,
      remainingMs: BigInt.zero,
      pendingSas: false,
      message: accepted ? "Pairing confirmed." : "Pairing rejected.",
    );
  }

  @override
  Future<PairingStatusDto> pairCancel() async {
    await _callAdmin("admin.pair.cancel");
    return PairingStatusDto(
      active: false,
      remainingMs: BigInt.zero,
      pendingSas: false,
      message: "Pairing cancelled.",
    );
  }

  @override
  Future<List<PeerProbeResultDto>> probePeers() async {
    final res = await _callAdmin("admin.pair.probe");
    final out = <PeerProbeResultDto>[];
    for (final item in res.items) {
      Map<String, Object?> data = const {};
      try {
        final decoded = jsonDecode(item.label);
        if (decoded is Map<String, Object?>) data = decoded;
      } catch (_) {}
      out.add(
        PeerProbeResultDto(
          nodeId: item.id,
          reachable: data["reachable"] == true,
          lastSeenUnixMs: BigInt.from((data["last_seen_unix_ms"] as num?)?.toInt() ?? 0),
        ),
      );
    }
    return out;
  }

  @override
  Future<List<PeerDto>> revokePeer({required String nodeId}) async {
    await _callAdmin("admin.pair.revoke", args: [_IpcArg.strArg("peer_id", nodeId)]);
    await getNodeStatus();
    return listPeers();
  }

  @override
  Future<List<PeerDto>> renamePeer({required String nodeId, required String name}) async {
    await _callAdmin(
      "admin.pair.rename",
      args: [_IpcArg.strArg("peer_id", nodeId), _IpcArg.strArg("name", name)],
    );
    return listPeers();
  }

  @override
  Future<NodeStatusDto> setActiveTarget({required String nodeId}) async {
    await _callAdmin("admin.target.set", args: [_IpcArg.strArg("node_id", nodeId)]);
    return getNodeStatus();
  }

  List<SettingDto> _parseSettingsArgs(Map<String, Object?> values, _ArgMap args) {
    final out = <SettingDto>[];
    for (final name in values.keys) {
      if (name.endsWith("_min") || name.endsWith("_max") || name.endsWith("_default")) continue;
      final value = args.intVal(name);
      final min = args.intVal("${name}_min");
      final max = args.intVal("${name}_max");
      final defaultValue = args.intVal("${name}_default") ?? min;
      if (value == null || min == null || max == null || defaultValue == null) continue;
      out.add(SettingDto(name: name, value: value, min: min, max: max, defaultValue: defaultValue));
    }
    return out;
  }

  @override
  Future<List<SettingDto>> getSettings() async {
    final res = await _callAdmin("admin.settings.get");
    return _parseSettingsArgs(res.values, res.argMap);
  }

  @override
  Future<List<SettingDto>> setSetting({required String name, required int value}) async {
    final res = await _callAdmin("admin.settings.set", args: [_IpcArg.intArg(name, value)]);
    return _parseSettingsArgs(res.values, res.argMap);
  }

  @override
  Future<NodeStatusDto> setVisibility({required String visibility}) async {
    await _callAdmin("admin.visibility.set", args: [_IpcArg.strArg("visibility", visibility)]);
    return getNodeStatus();
  }

  @override
  Future<List<CapabilityDto>> listCapabilities() async {
    final res = await _callAdmin("admin.capabilities.list");
    return [
      for (final c in res.items)
        () {
          final raw = jsonDecode(c.label);
          final map = raw is Map<String, Object?> ? raw : const <String, Object?>{};
          final templates = map["utterance_templates"];
          return CapabilityDto(
            id: c.id,
            summary: (map["summary"] as String?) ?? "",
            consequence: map["consequence"] as String?,
            tier: (map["tier"] as num?)?.toInt() ?? 0,
            tierLabel: (map["tier_label"] as String?) ?? "Read",
            minimumGrant: (map["minimum_grant"] as String?) ?? "deny",
            utteranceTemplates: templates is List
                ? [for (final t in templates) t.toString()]
                : const [],
          );
        }(),
    ];
  }

  @override
  Future<List<GrantEntryDto>> queryPeerGrants({required String nodeId}) async {
    final res = await _callAdmin("admin.grant.query", args: [_IpcArg.strArg("node_id", nodeId)]);
    return _parseGrantItems(res.items);
  }

  @override
  Future<List<GrantEntryDto>> listGrants() async {
    final res = await _callAdmin("admin.grant.list");
    return _parseGrantItems(res.items);
  }

  List<GrantEntryDto> _parseGrantItems(List<_DecodedChoice> items) {
    return items.where((c) => c.id.contains(":")).map(_grantFromItem).toList(growable: false);
  }

  GrantEntryDto _grantFromItem(_DecodedChoice c) {
    final sep = c.id.indexOf(":");
    if (sep < 0) {
      throw StateError("Malformed grant choice ID `${c.id}` (missing `:` separator).");
    }
    final controllerId = c.id.substring(0, sep);
    final capability = c.id.substring(sep + 1);
    final decoded = jsonDecode(c.label) as Map<String, Object?>;
    return GrantEntryDto(
      controllerNodeId: controllerId,
      controllerNodeIdHex: (decoded["controller_node_id_hex"] as String?) ?? "",
      capability: capability,
      grant: (decoded["grant"] as String?) ?? "",
      label: (decoded["label"] as String?) ?? "",
    );
  }

  @override
  Future<GrantEntryDto> setGrant({
    required String controllerId,
    required String capability,
    required String grant,
    String? label,
  }) async {
    final args = <_IpcArg>[
      _IpcArg.strArg("controller", controllerId),
      _IpcArg.strArg("capability", capability),
      _IpcArg.strArg("grant", grant),
    ];
    if (label != null && label.trim().isNotEmpty) {
      args.add(_IpcArg.strArg("label", label.trim()));
    }
    final res = await _callAdmin("admin.grant.set", args: args);
    final v = res.argMap;
    return GrantEntryDto(
      controllerNodeId: v.strVal("controller") ?? controllerId,
      controllerNodeIdHex: v.strVal("controller_node_id_hex") ?? "",
      capability: v.strVal("capability") ?? capability,
      grant: v.strVal("grant") ?? grant,
      label: label ?? "",
    );
  }

  @override
  Future<OtpEnrollmentDto> enrollOtp({required String controllerNodeId}) async {
    final res = await _callAdmin(
      "admin.otp.enroll",
      args: [_IpcArg.strArg("controller_node_id", controllerNodeId)],
    );
    final v = res.argMap;
    return OtpEnrollmentDto(
      controllerNodeId: v.strVal("controller_display_id") ?? controllerNodeId,
      controllerNodeIdHex: v.strVal("controller_node_id_hex") ?? "",
      secretBase32: v.strVal("secret_base32") ?? "",
      otpauthUri: v.strVal("otpauth_uri") ?? "",
      digits: 6,
      periodSecs: BigInt.from(30),
      algorithm: "SHA1",
      tier: "standard",
    );
  }

  @override
  Future<AuditPageDto> listAudit({required BigInt cursor, required int limit}) async {
    final res = await _callAdmin(
      "admin.audit.list",
      args: [
        _IpcArg.intArg("limit", limit),
        if (cursor > BigInt.zero) _IpcArg.intArg("cursor", cursor.toInt()),
      ],
    );
    final entries = <AuditEntryDto>[];
    for (final item in res.items) {
      final decoded = jsonDecode(item.label) as Map<String, dynamic>;
      entries.add(
        AuditEntryDto(
          seq: BigInt.from((decoded["seq"] as num?)?.toInt() ?? 0),
          actorNodeId: (decoded["actor_node_id"] as String?) ?? "",
          capability: (decoded["capability"] as String?) ?? "",
          statusCode: (decoded["status_code"] as num?)?.toInt() ?? 0,
          payloadDigest: (decoded["payload_digest"] as String?) ?? "",
          prevHash: (decoded["prev_hash"] as String?) ?? "",
          entryHash: (decoded["entry_hash"] as String?) ?? "",
          recordedAtBoottimeMs: BigInt.from(
            (decoded["recorded_at_boottime_ms"] as num?)?.toInt() ?? 0,
          ),
          recordedAtUnixMs: BigInt.from((decoded["recorded_at_unix_ms"] as num?)?.toInt() ?? 0),
          actorMode: (decoded["actor_mode"] as String?) ?? "",
        ),
      );
    }
    final nextCursor = entries.isNotEmpty ? entries.last.seq : cursor;
    return AuditPageDto(
      status: "Ok",
      entries: entries,
      nextCursor: nextCursor,
      hasMore: entries.length >= limit,
      integrityOk: res.argMap.boolVal("verified") ?? false,
    );
  }

  @override
  Future<AuditIntegrityDto> verifyAuditChain() async {
    final res = await _callAdmin("admin.audit.verify");
    final v = res.argMap;
    final tip = v.intVal("tip_seq");
    final health = v.strVal("audit_health") ?? "";
    final status = switch (health) {
      "unavailable" => "Unavailable",
      "failed" => "IntegrityAlert",
      _ => (v.boolVal("verified") ?? false) ? "Ok" : "IntegrityAlert",
    };
    return AuditIntegrityDto(
      status: status,
      verified: v.boolVal("verified") ?? false,
      anchorSeq: BigInt.from(v.intVal("anchor_seq") ?? 0),
      entryCount: BigInt.from(v.intVal("entry_count") ?? 0),
      tipSeq: tip != null ? BigInt.from(tip) : null,
      message: v.strVal("audit_health_message"),
    );
  }

  @override
  Future<AuditExportDto> exportAuditLog() async {
    final res = await _callAdmin("admin.audit.export");
    final v = res.argMap;
    return AuditExportDto(
      status: "Ok",
      exportedJson: v.strVal("exported_json") ?? "[]",
      entryCount: BigInt.from(v.intVal("entry_count") ?? 0),
      verified: v.boolVal("verified") ?? false,
    );
  }

  @override
  Future<String> rotateAuditAfterFailure() async {
    final res = await _callAdmin("admin.audit.rotate");
    return res.argMap.strVal("archive_path") ?? "";
  }

  @override
  Future<String> localAuthBegin() async {
    final res = await _callAdmin("admin.auth.unlock", timeout: const Duration(seconds: 60));
    await getNodeStatus();
    return (res.argMap.boolVal("unlocked") ?? false) ? "polkit-unlocked" : "";
  }

  @override
  Future<LocalAuthStatusDto> localAuthStatus() async {
    final res = await _callAdmin("admin.auth.status");
    return LocalAuthStatusDto(
      unlocked: res.argMap.boolVal("unlocked") ?? false,
      remainingMs: BigInt.from(res.argMap.intVal("remaining_ms") ?? 0),
      windowMs: BigInt.from(res.argMap.intVal("window_ms") ?? 60000),
    );
  }

  @override
  Future<void> localAuthLock() async {
    await _callAdmin("admin.auth.lock");
    await getNodeStatus();
  }

  @override
  Future<void> injectDiscoveredEndpoint({
    required String addr,
    required String ephemeralLabel,
    required bool pairingOpen,
  }) async {}

  @override
  Future<List<String>> listDiscoveredEndpoints() async {
    final res = await _callAdmin("admin.discovery.list");
    return res.items.map((item) => item.label).toList(growable: false);
  }
}

// ---------------------------------------------------------------------------
// Minimal `ofo.v1` protobuf wire codec matching `schemas/proto/ofo/ofo.proto`
// ---------------------------------------------------------------------------

void _writeFrame(Socket socket, Uint8List payload) {
  if (payload.length > _maxFrameLength) {
    throw ArgumentError("IPC frame exceeds u16 max length: ${payload.length}");
  }
  final header = ByteData(2)..setUint16(0, payload.length, Endian.big);
  socket.add(header.buffer.asUint8List());
  socket.add(payload);
}

class _FrameStreamReader {
  _FrameStreamReader(Socket socket) {
    socket.listen(
      (chunk) {
        _buf.add(chunk);
        _drain();
      },
      onError: (Object err) {
        _done = true;
        while (_waiters.isNotEmpty) {
          _waiters.removeAt(0).completeError(err);
        }
      },
      onDone: () {
        _done = true;
        while (_waiters.isNotEmpty) {
          _waiters.removeAt(0).complete(null);
        }
      },
      cancelOnError: false,
    );
  }

  final BytesBuilder _buf = BytesBuilder(copy: false);
  final List<_DecodedFrame> _queue = [];
  final List<Completer<_DecodedFrame?>> _waiters = [];
  bool _done = false;

  void _drain() {
    while (true) {
      final bytes = _buf.toBytes();
      if (bytes.length < 2) return;
      final len = ByteData.sublistView(bytes, 0, 2).getUint16(0, Endian.big);
      if (bytes.length < 2 + len) return;
      final payload = Uint8List.fromList(bytes.sublist(2, 2 + len));
      final rest = bytes.sublist(2 + len);
      _buf.clear();
      if (rest.isNotEmpty) _buf.add(rest);

      final frame = _decodeFrame(payload);
      if (_waiters.isNotEmpty) {
        _waiters.removeAt(0).complete(frame);
      } else {
        _queue.add(frame);
      }
    }
  }

  Future<_DecodedFrame?> nextFrame() {
    if (_queue.isNotEmpty) {
      return Future.value(_queue.removeAt(0));
    }
    if (_done) {
      return Future.value(null);
    }
    final c = Completer<_DecodedFrame?>();
    _waiters.add(c);
    return c.future;
  }
}

class _IpcArg {
  const _IpcArg.strArg(this.name, String this.stringValue) : intValue = null, boolValue = null;
  const _IpcArg.intArg(this.name, int this.intValue) : stringValue = null, boolValue = null;
  const _IpcArg.boolArg(this.name, bool this.boolValue) : stringValue = null, intValue = null;

  final String name;
  final String? stringValue;
  final int? intValue;
  final bool? boolValue;
}

class _ArgMap {
  _ArgMap(this._values);
  final Map<String, Object?> _values;

  String? strVal(String key) => _values[key] as String?;
  int? intVal(String key) => _values[key] as int?;
  bool? boolVal(String key) => _values[key] as bool?;
}

class _DecodedChoice {
  const _DecodedChoice(this.id, this.label);
  final String id;
  final String label;
}

class _DecodedResult {
  _DecodedResult({
    this.requestId = "",
    required this.status,
    required this.values,
    required this.items,
  });
  final String requestId;
  final int status;
  final Map<String, Object?> values;
  final List<_DecodedChoice> items;
  _ArgMap get argMap => _ArgMap(values);
}

class _DecodedError {
  const _DecodedError({this.requestId = "", required this.code, required this.message});
  final String requestId;
  final int code;
  final String message;
}

class _DecodedConfirmationRequest {
  const _DecodedConfirmationRequest({
    required this.challengeIdHex,
    required this.requestIdHex,
    required this.kind,
    required this.ttlMs,
  });
  final String challengeIdHex;
  final String requestIdHex;
  final int kind;
  final int ttlMs;
}

class _DecodedEvent {
  _DecodedEvent({required this.name, required this.values});
  final String name;
  final Map<String, Object?> values;
  _ArgMap get argMap => _ArgMap(values);
}

class _DecodedFrame {
  const _DecodedFrame({this.confirmationRequest, this.result, this.error, this.event});
  final _DecodedConfirmationRequest? confirmationRequest;
  final _DecodedResult? result;
  final _DecodedError? error;
  final _DecodedEvent? event;
}

Uint8List _encodeCommandFrame({
  required Uint8List id,
  required String capability,
  required List<_IpcArg> args,
}) {
  final cmd = pb.Command(
    meta: pb.RequestMeta(id: id, protocolVersion: _protocolVersion),
    capability: capability,
    args: [
      for (final arg in args)
        pb.Arg(
          name: arg.name,
          stringValue: arg.stringValue,
          intValue: arg.intValue != null ? Int64(arg.intValue!) : null,
          boolValue: arg.boolValue,
        ),
    ],
  );
  return pb.Frame(command: cmd).writeToBuffer();
}

Uint8List _encodeConfirmationReplyFrame({
  required Uint8List challengeId,
  required bool approved,
  String? otp,
}) {
  final reply = pb.ConfirmationReply(
    challengeId: challengeId,
    approved: approved,
    otp: (otp != null && otp.isNotEmpty) ? otp : null,
  );
  return pb.Frame(confirmationReply: reply).writeToBuffer();
}

Uint8List _encodeCancelFrame({required Uint8List requestId}) {
  return pb.Frame(cancel: pb.Cancel(requestId: requestId)).writeToBuffer();
}

Uint8List _idBytesFromString(String raw) {
  final cleaned = raw.trim();
  if (cleaned.length.isEven && RegExp(r"^[0-9a-fA-F]+$").hasMatch(cleaned)) {
    final out = Uint8List(cleaned.length ~/ 2);
    for (var i = 0; i < out.length; i++) {
      out[i] = int.parse(cleaned.substring(i * 2, i * 2 + 2), radix: 16);
    }
    return out;
  }
  return Uint8List.fromList(utf8.encode(cleaned));
}

String _bytesToHex(List<int> bytes) => bytes.map((b) => b.toRadixString(16).padLeft(2, "0")).join();

_DecodedFrame _decodeFrame(Uint8List bytes) {
  final frame = pb.Frame.fromBuffer(bytes);
  return switch (frame.whichBody()) {
    pb.Frame_Body.confirmationRequest => _DecodedFrame(
      confirmationRequest: _DecodedConfirmationRequest(
        challengeIdHex: _bytesToHex(frame.confirmationRequest.challengeId),
        requestIdHex: _bytesToHex(frame.confirmationRequest.requestId),
        kind: frame.confirmationRequest.kind.value,
        ttlMs: frame.confirmationRequest.ttlMs,
      ),
    ),
    pb.Frame_Body.result => _DecodedFrame(
      result: _DecodedResult(
        requestId: _bytesToHex(frame.result.requestId),
        status: frame.result.status.value,
        values: _argsToMap(frame.result.values),
        items: [for (final c in frame.result.items) _DecodedChoice(c.id, c.label)],
      ),
    ),
    pb.Frame_Body.error => _DecodedFrame(
      error: _DecodedError(
        requestId: _bytesToHex(frame.error.requestId),
        code: frame.error.code.value,
        message: frame.error.message,
      ),
    ),
    pb.Frame_Body.event => _DecodedFrame(
      event: _DecodedEvent(name: frame.event.name, values: _argsToMap(frame.event.values)),
    ),
    _ => const _DecodedFrame(),
  };
}

Map<String, Object?> _argsToMap(List<pb.Arg> args) {
  final values = <String, Object?>{};
  for (final arg in args) {
    if (arg.name.isEmpty) continue;
    values[arg.name] = switch (arg.whichValue()) {
      pb.Arg_Value.stringValue => arg.stringValue,
      pb.Arg_Value.intValue => arg.intValue.toInt(),
      pb.Arg_Value.boolValue => arg.boolValue,
      pb.Arg_Value.bytesValue => Uint8List.fromList(arg.bytesValue),
      pb.Arg_Value.notSet => null,
    };
  }
  return values;
}
