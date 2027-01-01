import "dart:async";
import "dart:io";

import "package:flutter/foundation.dart";
import "package:flutter/material.dart";
import "package:flutter/services.dart";
import "package:go_router/go_router.dart";
import "package:url_launcher/url_launcher.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/routes.dart";
import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/platform/android_ble.dart";
import "package:ofo_ozi/platform/android_overlay.dart";
import "package:ofo_ozi/platform/local_auth.dart";
import "package:ofo_ozi/platform/local_notifications.dart";
import "package:ofo_ozi/widgets/audit_status_banner.widget.dart";
import "package:ofo_ozi/widgets/home.widget.dart";
import "package:ofo_ozi/widgets/peer.widget.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";
import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/utilities/app_feedback.dart";
import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/utilities/sound_cues.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/providers/peer.provider.dart";
import "package:ofo_ozi/providers/voice.provider.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";

const double _contentMaxWidth = 1120;
const double _dockMaxWidth = 760;

class HomeRoute extends ConsumerStatefulWidget {
  final String? initialCommand;

  const HomeRoute({super.key, this.initialCommand});

  @override
  ConsumerState<HomeRoute> createState() => _HomeRouteState();
}

class _HomeRouteState extends ConsumerState<HomeRoute> with SingleTickerProviderStateMixin {
  late final AnimationController _pulseController;
  final _commandController = TextEditingController();
  bool _showCommandBar = false;
  bool _submittingCommand = false;
  bool _bleDiscoveryActive = false;
  bool _holdingSpeak = false;
  String? _lastSurfaceSyncKey;

  @override
  void initState() {
    super.initState();
    _pulseController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 1600),
    );
    AndroidOverlay.setActionHandler(_handleNativeVoiceAction);
    _checkBleDiscovery();
    _consumePendingNativeVoiceAction();
    _applyInitialCommand(widget.initialCommand);
  }

  @override
  void didUpdateWidget(covariant HomeRoute oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.initialCommand != oldWidget.initialCommand) {
      _applyInitialCommand(widget.initialCommand);
    }
  }

  void _applyInitialCommand(String? raw) {
    final cmd = raw?.trim();
    if (cmd == null || cmd.isEmpty) return;
    _showCommandBar = true;
    _commandController.text = cmd;
    _commandController.selection = TextSelection.collapsed(offset: cmd.length);
  }

  Future<void> _consumePendingNativeVoiceAction() async {
    if (!AndroidOverlay.isSupported) return;
    try {
      final pending = await AndroidOverlay.consumePendingVoiceAction();
      if (pending == null || !mounted) return;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _handleNativeVoiceAction(pending);
      });
    } catch (error, stack) {
      AppLogger.error("home.pending_widget_action", error, stack);
    }
  }

  void _handleNativeVoiceAction(String action) {
    if (!mounted) return;
    final nodeStatus = ref.read(nodeStatusProvider);
    switch (action) {
      case "speak":
        _handleSpeakTap(nodeStatus);
      case "type":
        if (!_showCommandBar) _toggleCommandBar();
      case "toggle_pause":
        _togglePauseListening();
      case "cancel":
        _cancelVoice();
    }
  }

  void _syncNativeSurfaces({
    required String nodeName,
    required String? targetName,
    required bool kwsEnabled,
    required bool liveOverlayEnabled,
    required bool listening,
    required bool paused,
    required bool pauseAvailable,
    required String label,
  }) {
    if (!AndroidOverlay.isSupported) return;
    final syncKey =
        "$nodeName|${targetName ?? ""}|$kwsEnabled|$liveOverlayEnabled|$listening|$paused|$pauseAvailable|$label";
    if (_lastSurfaceSyncKey == syncKey) return;
    _lastSurfaceSyncKey = syncKey;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      AndroidOverlay.updateWidget(
        nodeName: nodeName,
        targetName: targetName,
        kwsEnabled: kwsEnabled,
        listening: listening,
        paused: paused,
        pauseAvailable: pauseAvailable,
      ).catchError((Object error, StackTrace stack) {
        AppLogger.error("home.widget_sync", error, stack);
      });
      if (liveOverlayEnabled && kwsEnabled) {
        AndroidOverlay.update(
          label: label,
          listening: listening,
          paused: paused,
          pauseAvailable: pauseAvailable,
        ).catchError((Object error, StackTrace stack) {
          AppLogger.error("home.overlay_sync", error, stack);
        });
      }
    });
  }

  Future<void> _checkBleDiscovery() async {
    if (!AndroidBleDiscovery.isSupportedPlatform) return;
    try {
      final supported = await AndroidBleDiscovery.isSupported();
      final hasPerm = supported && await AndroidBleDiscovery.hasScanPermission();
      if (!mounted) return;
      setState(() => _bleDiscoveryActive = supported && hasPerm);
    } catch (error, stack) {
      AppLogger.error("home.ble_status", error, stack);
    }
  }

  @override
  void dispose() {
    AndroidOverlay.setActionHandler(null);
    _pulseController.dispose();
    _commandController.dispose();
    super.dispose();
  }

  void _syncPulse({required bool listening, required bool disableAnimations}) {
    final shouldPulse = listening && !disableAnimations;
    if (shouldPulse) {
      if (!_pulseController.isAnimating) {
        _pulseController.repeat();
      }
    } else if (_pulseController.isAnimating) {
      _pulseController.stop();
      _pulseController.reset();
    }
  }

  void _toggleCommandBar() {
    HapticFeedback.selectionClick();
    setState(() => _showCommandBar = !_showCommandBar);
  }

  void _chooseTypeInstead() {
    ref.read(voiceStateProvider.notifier).clear();
    setState(() => _showCommandBar = true);
  }

  Future<void> _submitCommandString() async {
    if (_submittingCommand) return;
    final text = _commandController.text.trim();
    if (text.isEmpty) return;
    setState(() => _submittingCommand = true);
    try {
      final outcome = await ref
          .read(ofoBridgeProvider)
          .submitCommandText(surfaceId: homeSurfaceId, text: text);
      if (!mounted) return;
      final rawTarget = outcome.targetLabel?.trim() ?? "";
      final selfNodeId = ref.read(nodeStatusProvider).displayId;
      final targetLabel = rawTarget.isEmpty || rawTarget == selfNodeId ? "local" : rawTarget;
      ref
          .read(voicePreviewProvider.notifier)
          .show(
            VoicePreviewDto(
              surfaceId: homeSurfaceId,
              heardText: text,
              dispatchedMessage: "Target: $targetLabel\n${outcome.prompt ?? outcome.message}",
              // Leave challengeId null here because `_handleCommandOutcome` already opens the
              // confirmation/OTP sheet for typed commands (avoiding a duplicate sheet).
              challengeId: null,
              otpRequired: outcome.otpRequired,
              tier: outcome.tier,
            ),
          );
      _commandController.clear();
      FocusScope.of(context).unfocus();
      setState(() {
        _showCommandBar = false;
        _submittingCommand = false;
      });
      await _handleCommandOutcome(outcome);
    } catch (error, stack) {
      final detail = error.toString().trim();
      final isUnrecognized = detail.toLowerCase().contains("command not recognized");
      if (isUnrecognized) {
        if (kDebugMode) {
          AppLogger.info("home.submit_command", "Command not recognized.");
        }
      } else {
        AppLogger.error("home.submit_command", error, stack);
      }
      if (!mounted) return;
      const fallbackMsg = "Command could not be sent. Check the connection and try again.";
      ref
          .read(voicePreviewProvider.notifier)
          .show(
            VoicePreviewDto(
              surfaceId: homeSurfaceId,
              heardText: text,
              dispatchedMessage: "Not sent: ${detail.isNotEmpty ? detail : fallbackMsg}",
              challengeId: null,
              otpRequired: false,
            ),
          );
    } finally {
      if (mounted) setState(() => _submittingCommand = false);
    }
  }

  Future<void> _handleVoiceChallenge({
    required String challengeId,
    required String prompt,
    required bool otpRequired,
    required int tier,
  }) async {
    if (!mounted) return;
    if (otpRequired) {
      await showOfoOziBottomSheet<void>(
        context: context,
        builder: (_) => _OtpChallengeSheet(
          prompt: prompt,
          onSubmit: (codeBytes) async {
            final CommandOutcomeDto reply;
            try {
              reply = await ref
                  .read(ofoBridgeProvider)
                  .submitOtp(challengeId: challengeId, codeBytes: codeBytes);
            } finally {
              codeBytes.fillRange(0, codeBytes.length, 0);
            }
            if (!mounted) return;
            AppFeedback.showInfo(context, reply.message);
          },
        ),
      );
      return;
    }

    final voiceEnrolled = ref.read(nodeStatusProvider).voiceEnrolled;
    await showOfoOziBottomSheet<void>(
      context: context,
      builder: (_) => _ConfirmationSheet(
        prompt: prompt,
        tier: tier,
        onReply: (approved) async {
          final reply = await ref
              .read(ofoBridgeProvider)
              .replyConfirmation(challengeId: challengeId, approved: approved);
          if (!mounted) return;
          AppFeedback.showInfo(context, reply.message);
        },
        onReplyVoicePtt: voiceEnrolled
            ? () async {
                final reply = await ref
                    .read(ofoBridgeProvider)
                    .replyConfirmationVoice(
                      challengeId: challengeId,
                      approved: true,
                      wakeWordTriggered: false,
                      pushToTalk: true,
                    );
                if (!mounted) return;
                AppFeedback.showInfo(context, reply.message);
              }
            : null,
      ),
    );
  }

  Future<void> _handleCommandOutcome(CommandOutcomeDto outcome) async {
    if (!mounted) return;
    final challengeId = outcome.challengeId;
    if (challengeId != null && outcome.otpRequired) {
      await showOfoOziBottomSheet<void>(
        context: context,
        builder: (_) => _OtpChallengeSheet(
          prompt: outcome.prompt ?? outcome.message,
          onSubmit: (codeBytes) async {
            final CommandOutcomeDto reply;
            try {
              reply = await ref
                  .read(ofoBridgeProvider)
                  .submitOtp(challengeId: challengeId, codeBytes: codeBytes);
            } finally {
              codeBytes.fillRange(0, codeBytes.length, 0);
            }
            if (!mounted) return;
            AppFeedback.showInfo(context, reply.message);
          },
        ),
      );
      return;
    }

    if (challengeId != null && outcome.status == "confirmation_required") {
      await showOfoOziBottomSheet<void>(
        context: context,
        builder: (_) => _ConfirmationSheet(
          prompt: outcome.prompt ?? outcome.message,
          tier: outcome.tier ?? 2,
          onReply: (approved) async {
            final reply = await ref
                .read(ofoBridgeProvider)
                .replyConfirmation(challengeId: challengeId, approved: approved);
            if (!mounted) return;
            AppFeedback.showInfo(context, reply.message);
          },
        ),
      );
      return;
    }

    if (outcome.pendingRequestIds.isNotEmpty) {
      final pendingId = outcome.pendingRequestIds.first;
      ScaffoldMessenger.of(context)
        ..hideCurrentSnackBar()
        ..showSnackBar(
          SnackBar(
            content: Text(outcome.message),
            action: SnackBarAction(
              label: "Cancel",
              onPressed: () async {
                try {
                  final cancelled = await ref
                      .read(ofoBridgeProvider)
                      .cancelActive(requestId: pendingId);
                  if (!mounted) return;
                  AppFeedback.showInfo(context, cancelled.message);
                } catch (_) {
                  if (!mounted) return;
                  AppFeedback.showError(context, "Could not cancel the active action.");
                }
              },
            ),
          ),
        );
      return;
    }

    AppFeedback.showInfo(context, outcome.message);
  }

  Future<void> _triggerHalt() async {
    final bridge = ref.read(ofoBridgeProvider);
    final targetLabel = ref.read(homeSummaryProvider).activeTargetLabel;
    try {
      final status = await LocalAuthPlatform.runWithUnlock(
        bridge,
        () => bridge.setLocalKill(killed: true),
      );
      SoundCues.playKillSwitch();
      unawaited(
        LocalNotificationsService.showKillSwitch(
          targetLabel: targetLabel == "No active target" ? "this device" : targetLabel,
          cleared: false,
        ),
      );
      ref.read(voiceStateProvider.notifier).clear();
      ref.read(voicePreviewProvider.notifier).dismiss();
      if (!mounted) return;
      ref.read(nodeStatusProvider.notifier).set(status);
      AppFeedback.showInfo(context, "Remote control halted on this device.");
    } catch (error, stack) {
      AppLogger.error("home.halt", error, stack);
      if (!mounted) return;
      AppFeedback.showError(context, "Halt could not be sent.");
    }
  }

  Future<void> _togglePauseListening() async {
    HapticFeedback.selectionClick();
    try {
      final voice = ref.read(voiceStateProvider);
      final nextPaused = !voice.paused;
      if (nextPaused && voice.capture.isListening) {
        // Stop the active microphone capture immediately when the user taps Pause so the button
        // visibly halts listening instead of leaving the mic recording.
        await ref.read(voiceStateProvider.notifier).cancel();
      }
      await ref.read(voiceStateProvider.notifier).setPaused(nextPaused);
      if (!nextPaused && mounted) {
        // Resuming from paused returns directly to active listening.
        await ref.read(voiceStateProvider.notifier).toggleTapCapture();
      }
      if (!mounted) return;
      AppFeedback.showInfo(
        context,
        nextPaused ? "Listening paused (models stay warm in RAM)." : "Listening resumed.",
      );
    } catch (error, stack) {
      AppLogger.error("home.toggle_pause", error, stack);
      if (!mounted) return;
      AppFeedback.showError(context, "Could not change listening state.");
    }
  }

  Future<void> _handleSpeakTap(NodeStatusDto nodeStatus) async {
    HapticFeedback.lightImpact();
    final derived = _derivedNodeIssue(nodeStatus);
    if (derived != null) {
      if (derived.kind == VoiceIssueKind.daemonDisconnected) {
        await _retryDaemon();
      }
      return;
    }
    if (ref.read(voiceStateProvider).paused) {
      await ref.read(voiceStateProvider.notifier).setPaused(false);
    }
    await ref.read(voiceStateProvider.notifier).toggleTapCapture();
  }

  Future<void> _handleLongPressStart(NodeStatusDto nodeStatus) async {
    if (_derivedNodeIssue(nodeStatus) != null) return;
    _holdingSpeak = true;
    if (ref.read(voiceStateProvider).paused) {
      await ref.read(voiceStateProvider.notifier).setPaused(false);
      // User released while unpausing warm standby — do not start recording after release.
      if (!mounted || !_holdingSpeak) return;
    }
    HapticFeedback.lightImpact();
    await ref.read(voiceStateProvider.notifier).startHoldCapture();
  }

  void _handleLongPressEnd() {
    if (!_holdingSpeak) return;
    _holdingSpeak = false;
    HapticFeedback.lightImpact();
    ref.read(voiceStateProvider.notifier).endHoldCapture();
  }

  Future<void> _cancelVoice() async {
    HapticFeedback.lightImpact();
    SoundCues.playListenCancel();
    await ref.read(voiceStateProvider.notifier).cancel();
  }

  Future<void> _retryDaemon() async {
    try {
      ref.invalidate(nodeStartupProvider);

      await ref.read(nodeStartupProvider.future);

      if (!mounted) return;
      if (ref.read(nodeStatusProvider).running) {
        ref.read(voiceStateProvider.notifier).clear();
        AppFeedback.showSuccess(context, "Connected to Ọfọ.");
      } else {
        AppFeedback.showError(context, "Ọfọ still isn't running on this device.");
      }
    } catch (error, stack) {
      AppLogger.error("home.retry_node", error, stack);
      if (!mounted) return;
      AppFeedback.showError(context, "Couldn't start Ọfọ. Try again.");
    }
  }

  static const _systemChannel = MethodChannel("org.ofo.ofo_ozi/system");

  Future<void> _openAppSettings() async {
    try {
      if (Platform.isAndroid) {
        final opened = await _systemChannel.invokeMethod<bool>("openAppSettings");
        if (opened == true) return;
      } else if (Platform.isIOS) {
        final uri = Uri.parse("app-settings:");
        if (await canLaunchUrl(uri)) {
          await launchUrl(uri, mode: LaunchMode.externalApplication);
          return;
        }
      }
    } catch (error, stack) {
      AppLogger.error("home.open_app_settings", error, stack);
      // Fall through to the inline instruction.
    }
    if (!mounted) return;
    AppFeedback.showInfo(
      context,
      "Open your Device Settings to allow microphone access for Ọfọ Ozi.",
    );
  }

  Future<void> _copyNodeId(String id) async {
    HapticFeedback.selectionClick();
    await Clipboard.setData(ClipboardData(text: id));
    if (!mounted) return;
    AppFeedback.showInfo(context, "Node ID copied.");
  }

  void _openProfiles() {
    context.pushNamed(AppRoutes.profiles.name);
  }

  void _openSettings() {
    context.pushNamed(AppRoutes.settings.name);
  }

  List<Widget> _issueActions(VoiceIssue? issue, VoiceIssue? derivedIssue) {
    if (issue == null) return const [];
    if (derivedIssue != null) {
      if (derivedIssue.kind == VoiceIssueKind.daemonDisconnected) {
        return [
          OutlinedButton.icon(
            key: const Key("voice_issue_primary"),
            onPressed: _retryDaemon,
            icon: const Icon(Icons.refresh_rounded, size: 18),
            label: const Text("Retry"),
          ),
        ];
      }
      if (derivedIssue.offerTypeInstead) {
        return [
          OutlinedButton.icon(
            key: const Key("voice_issue_primary"),
            onPressed: () => context.pushNamed(AppRoutes.advancedSettings.name),
            icon: const Icon(Icons.settings_outlined, size: 18),
            label: const Text("Configure models"),
          ),
          TextButton(
            key: const Key("voice_issue_secondary"),
            onPressed: _chooseTypeInstead,
            child: const Text("Type instead"),
          ),
        ];
      }
      return const [];
    }
    switch (issue.kind) {
      case VoiceIssueKind.microphone:
        return [
          OutlinedButton.icon(
            key: const Key("voice_issue_primary"),
            onPressed: _openAppSettings,
            icon: const Icon(Icons.settings_outlined, size: 18),
            label: const Text("Open settings"),
          ),
          TextButton(
            key: const Key("voice_issue_secondary"),
            onPressed: _chooseTypeInstead,
            child: const Text("Type instead"),
          ),
        ];
      case VoiceIssueKind.daemonDisconnected:
        return [
          OutlinedButton.icon(
            key: const Key("voice_issue_primary"),
            onPressed: _retryDaemon,
            icon: const Icon(Icons.refresh_rounded, size: 18),
            label: const Text("Retry"),
          ),
        ];
      case VoiceIssueKind.unavailable:
        return [
          TextButton(
            key: const Key("voice_issue_secondary"),
            onPressed: _chooseTypeInstead,
            child: const Text("Type instead"),
          ),
        ];
      case VoiceIssueKind.generic:
        return [
          OutlinedButton.icon(
            key: const Key("voice_issue_primary"),
            onPressed: () => _handleSpeakTap(ref.read(nodeStatusProvider)),
            icon: const Icon(Icons.refresh_rounded, size: 18),
            label: const Text("Try again"),
          ),
          TextButton(
            key: const Key("voice_issue_secondary"),
            onPressed: _chooseTypeInstead,
            child: const Text("Type instead"),
          ),
        ];
    }
  }

  @override
  Widget build(BuildContext context) {
    final summary = ref.watch(homeSummaryProvider);
    final nodeStatus = ref.watch(nodeStatusProvider);
    final controllerOnly = isControllerOnlyNode(nodeStatus);
    final voiceState = ref.watch(voiceStateProvider);
    final captureState = voiceState.capture;
    final listeningPaused = voiceState.paused;
    final wakeWordEnabled = ref.watch(
      UserConfigProviders.node.select((a) => a.value?.wakeWordEnabled ?? false),
    );
    final preview = ref.watch(voicePreviewProvider);
    ref.listen<VoiceCaptureState>(voiceStateProvider.select((s) => s.capture), (previous, next) {
      // Play the listen-start cue only once `voiceStart` has succeeded and capture is
      // actively `listening` (not during the pre-flight `micActive` permission/open phase).
      final isListening = next == VoiceCaptureState.listening;
      final wasListening = previous == VoiceCaptureState.listening;
      if (isListening && !wasListening) {
        SoundCues.playListenStart();
        if (_commandController.text.isNotEmpty) {
          _commandController.clear();
        }
      } else if (wasListening &&
          (next == VoiceCaptureState.listeningEnded ||
              next == VoiceCaptureState.parsed ||
              next == VoiceCaptureState.dispatched ||
              next == VoiceCaptureState.completed)) {
        SoundCues.playListenStop();
      }
    });
    ref.listen<VoicePreviewDto?>(voicePreviewProvider, (previous, next) {
      if (next == null) return;
      final heard = next.heardText.trim();
      if (heard.isNotEmpty &&
          (heard != previous?.heardText.trim() || _commandController.text.isEmpty)) {
        _commandController.value = TextEditingValue(
          text: heard,
          selection: TextSelection.collapsed(offset: heard.length),
        );
      }
      final challengeId = next.challengeId;
      if (challengeId == null || challengeId.isEmpty) return;
      if (previous?.challengeId == challengeId) return;
      _handleVoiceChallenge(
        challengeId: challengeId,
        prompt: next.dispatchedMessage,
        otpRequired: next.otpRequired,
        tier: next.tier ?? 2,
      );
    });
    final rawIssue = voiceState.issue;
    final disableAnimations = MediaQuery.disableAnimationsOf(context);

    final startupIsLoading = ref.watch(nodeStartupProvider.select((s) => s.isLoading));
    final modelsLoading =
        startupIsLoading &&
        nodeStatus.running &&
        nodeStatus.controllerRole &&
        !nodeStatus.modelsConfigured;
    final derivedIssue = modelsLoading ? null : _derivedNodeIssue(nodeStatus);
    final disconnected = !nodeStatus.running || rawIssue?.kind == VoiceIssueKind.daemonDisconnected;
    final issue = disconnected
        ? const VoiceIssue(
            kind: VoiceIssueKind.daemonDisconnected,
            message: "Ọfọ isn't running on this device",
          )
        : derivedIssue ?? rawIssue;
    final basePhase = _phaseFor(captureState);
    final phase = modelsLoading
        ? DockPhase.processing
        : disconnected || derivedIssue != null
        ? DockPhase.unavailable
        : (listeningPaused && basePhase == DockPhase.idle)
        ? DockPhase.paused
        : basePhase;
    _syncPulse(listening: phase == DockPhase.listening, disableAnimations: disableAnimations);

    final haltVisible = captureState.isActive || preview != null;
    final cancelVisible = phase == DockPhase.listening;
    final pauseAvailable =
        nodeStatus.controllerRole &&
        nodeStatus.modelsConfigured &&
        !modelsLoading &&
        (listeningPaused || wakeWordEnabled || phase == DockPhase.listening);
    final dockLabel = modelsLoading ? "Loading voice models…" : _dockLabel(phase, issue);
    final liveOverlayEnabled = ref.watch(
      UserConfigProviders.node.select((a) => a.value?.liveOverlayEnabled ?? false),
    );
    final targetName = summary.activeTargetLabel == "No active target"
        ? null
        : summary.activeTargetLabel;
    final peerConnected = ref.watch(
      peersProvider.select((list) => list.any((p) => p.status == NodeStatus.online)),
    );
    _syncNativeSurfaces(
      nodeName: nodeStatus.nodeIdPhrase.trim().isNotEmpty
          ? nodeStatus.nodeIdPhrase.trim()
          : (nodeStatus.displayId.isNotEmpty ? nodeStatus.displayId : "unknown"),
      targetName: targetName,
      kwsEnabled: wakeWordEnabled,
      liveOverlayEnabled: liveOverlayEnabled,
      listening: phase == DockPhase.listening,
      paused: listeningPaused,
      pauseAvailable: pauseAvailable,
      label: dockLabel,
    );

    return AppPageScaffold(
      title: "",
      showAppBar: false,
      padding: EdgeInsets.zero,
      // Keep the native FAB slot for the idle voice dock, and swap to a flush,
      // opaque keyboard-docked composer + scrim when typing is open so nav cards
      // underneath cannot be tapped through gaps.
      floatingActionButtonLocation: FloatingActionButtonLocation.centerFloat,
      floatingActionButton: _showCommandBar && !disconnected
          ? null
          : Padding(
              padding: const EdgeInsets.symmetric(horizontal: AppThemeSpacing.md),
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: _dockMaxWidth),
                child: SizedBox(
                  width: double.infinity,
                  child: HomeVoiceDock(
                    phase: phase,
                    stateLabel: dockLabel,
                    issue: issue,
                    issueActions: _issueActions(issue, derivedIssue),
                    preview: preview,
                    pulseAnimation: _pulseController,
                    disableAnimations: disableAnimations,
                    showTextFallback: false,
                    disconnected: disconnected,
                    onRetry: _retryDaemon,
                    haltVisible: haltVisible,
                    cancelVisible: cancelVisible,
                    commandController: _commandController,
                    onSubmitCommand: _submitCommandString,
                    onTapSpeak: () => _handleSpeakTap(nodeStatus),
                    onLongPressStart: () => _handleLongPressStart(nodeStatus),
                    onLongPressEnd: _handleLongPressEnd,
                    onTapType: _toggleCommandBar,
                    onCancel: _cancelVoice,
                    onHalt: _triggerHalt,
                    onDismissPreview: () => ref.read(voicePreviewProvider.notifier).dismiss(),
                    paused: listeningPaused,
                    pauseAvailable: pauseAvailable,
                    onTogglePause: _togglePauseListening,
                  ),
                ),
              ),
            ),
      overlay: (_showCommandBar && !disconnected)
          ? Stack(
              children: [
                Positioned.fill(
                  child: GestureDetector(
                    key: const Key("command_bar_scrim"),
                    behavior: HitTestBehavior.opaque,
                    onTap: () {
                      FocusScope.of(context).unfocus();
                      setState(() => _showCommandBar = false);
                    },
                    child: ColoredBox(color: Colors.black.withValues(alpha: 0.45)),
                  ),
                ),
                Align(
                  alignment: Alignment.bottomCenter,
                  child: HomeCommandComposer(
                    controller: _commandController,
                    preview: preview,
                    submitting: _submittingCommand,
                    onDismissPreview: () => ref.read(voicePreviewProvider.notifier).dismiss(),
                    onSubmit: _submitCommandString,
                    onClose: () {
                      FocusScope.of(context).unfocus();
                      setState(() => _showCommandBar = false);
                    },
                  ),
                ),
              ],
            )
          : null,
      body: Column(
        children: [
          HomeHeader(onProfilesTap: _openProfiles, onSettingsTap: _openSettings),
          Expanded(
            child: SingleChildScrollView(
              key: const Key("home_scroll_view"),
              keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
              padding: EdgeInsets.fromLTRB(
                AppThemeSpacing.md,
                AppThemeSpacing.xs,
                AppThemeSpacing.md,
                MediaQuery.paddingOf(context).bottom + 240,
              ),
              child: Center(
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: _contentMaxWidth),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Center(
                        child: ConstrainedBox(
                          constraints: const BoxConstraints(maxWidth: _dockMaxWidth),
                          child: SizedBox(
                            width: double.infinity,
                            child: NodeStatusCard(
                              nodeStatus: nodeStatus,
                              disconnected: disconnected,
                              peerConnected: peerConnected,
                              wakeWordEnabled: wakeWordEnabled,
                              bleDiscoveryActive: _bleDiscoveryActive,
                              onCopyId: () => _copyNodeId(nodeStatus.shortNodeId),
                              onWakeWordTap: () => context.pushNamed(AppRoutes.nodeSettings.name),
                            ),
                          ),
                        ),
                      ),
                      Center(
                        child: ConstrainedBox(
                          constraints: const BoxConstraints(maxWidth: _dockMaxWidth),
                          child: const AuditStatusBanner(),
                        ),
                      ),
                      if (nodeStatus.controllerRole) ...[
                        const SizedBox(height: AppThemeSpacing.sm),
                        Center(
                          child: ConstrainedBox(
                            constraints: const BoxConstraints(maxWidth: _dockMaxWidth),
                            child: SizedBox(
                              width: double.infinity,
                              child: _ActiveTargetSection(
                                activeTargetNodeId: nodeStatus.activeTargetNodeId,
                                disconnected: disconnected,
                                onTap: () => context.pushNamed(AppRoutes.peers.name),
                              ),
                            ),
                          ),
                        ),
                      ],
                      const SizedBox(height: AppThemeSpacing.xxl),
                      HomeNavCardsContainer(
                        summary: summary,
                        disconnected: disconnected,
                        controllerOnly: controllerOnly,
                        onQuickActions: () => context.pushNamed(AppRoutes.quickActions.name),
                        onPeers: () => context.pushNamed(AppRoutes.peers.name),
                        onAuthority: () => context.pushNamed(AppRoutes.authority.name),
                        onAudit: () => context.pushNamed(AppRoutes.audit.name),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

VoiceIssue? _derivedNodeIssue(NodeStatusDto status) {
  if (!status.running) {
    return const VoiceIssue(
      kind: VoiceIssueKind.daemonDisconnected,
      message: "The Ọfọ node is not connected. Start Ọfọ on this Device, then retry.",
    );
  }
  if (!status.controllerRole) {
    return const VoiceIssue(
      kind: VoiceIssueKind.unavailable,
      message: "Voice needs a Controller node. This Device is Target-only.",
    );
  }
  if (!status.modelsConfigured) {
    return const VoiceIssue(
      kind: VoiceIssueKind.unavailable,
      message: "Voice models are not configured on this Device. Type a command instead.",
      offerTypeInstead: true,
    );
  }
  return null;
}

DockPhase _phaseFor(VoiceCaptureState state) {
  return switch (state) {
    VoiceCaptureState.idle || VoiceCaptureState.completed => DockPhase.idle,
    VoiceCaptureState.micActive || VoiceCaptureState.listening => DockPhase.listening,
    VoiceCaptureState.listeningEnded ||
    VoiceCaptureState.parsed ||
    VoiceCaptureState.dispatched => DockPhase.processing,
    VoiceCaptureState.awaitingConfirmation => DockPhase.awaitingConfirmation,
    VoiceCaptureState.error => DockPhase.error,
    VoiceCaptureState.unavailable => DockPhase.unavailable,
  };
}

String _dockLabel(DockPhase phase, VoiceIssue? issue) {
  return switch (phase) {
    DockPhase.idle => "Tap to speak",
    DockPhase.listening => "Listening",
    DockPhase.paused => "Listening paused",
    DockPhase.processing => "Processing",
    DockPhase.awaitingConfirmation => "Awaiting confirmation",
    DockPhase.error => "Voice error",
    DockPhase.unavailable => switch (issue?.kind) {
      VoiceIssueKind.daemonDisconnected => "Disconnected",
      VoiceIssueKind.microphone => "Microphone needed",
      _ => "Voice unavailable",
    },
  };
}

class _ConfirmationSheet extends StatelessWidget {
  final String prompt;
  final int tier;
  final Future<void> Function(bool approved) onReply;
  final Future<void> Function()? onReplyVoicePtt;

  const _ConfirmationSheet({
    required this.prompt,
    required this.tier,
    required this.onReply,
    this.onReplyVoicePtt,
  });

  @override
  Widget build(BuildContext context) {
    return AppSheetFrame(
      title: "Confirm Tier $tier action",
      description: prompt,
      child: Wrap(
        alignment: WrapAlignment.end,
        spacing: AppThemeSpacing.xs,
        runSpacing: AppThemeSpacing.xs,
        children: [
          TextButton(
            key: const Key("home_confirm_cancel"),
            onPressed: () async {
              context.pop();
              await onReply(false);
            },
            child: const Text("Cancel"),
          ),
          if (onReplyVoicePtt != null)
            OutlinedButton(
              key: const Key("home_confirm_ptt"),
              onPressed: () async {
                context.pop();
                await onReplyVoicePtt!();
              },
              child: const Text("Confirm (PTT)"),
            ),
          FilledButton(
            key: const Key("home_confirm_approve"),
            onPressed: () async {
              context.pop();
              await onReply(true);
            },
            child: const Text("Confirm"),
          ),
        ],
      ),
    );
  }
}

class _OtpChallengeSheet extends StatefulWidget {
  final String prompt;
  final Future<void> Function(List<int> codeBytes) onSubmit;

  const _OtpChallengeSheet({required this.prompt, required this.onSubmit});

  @override
  State<_OtpChallengeSheet> createState() => _OtpChallengeSheetState();
}

class _OtpChallengeSheetState extends State<_OtpChallengeSheet> {
  final _otpCtrl = TextEditingController();

  @override
  void dispose() {
    _otpCtrl.clear();
    _otpCtrl.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final code = _otpCtrl.text.trim();
    if (code.isEmpty) return;
    final bytes = code.codeUnits.toList();
    _otpCtrl.clear();
    context.pop();
    await widget.onSubmit(bytes);
  }

  @override
  Widget build(BuildContext context) {
    return AppSheetFrame(
      title: "Authenticator code required",
      description: widget.prompt,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          TextField(
            key: const Key("home_otp_field"),
            controller: _otpCtrl,
            keyboardType: TextInputType.number,
            obscureText: true,
            enableSuggestions: false,
            autocorrect: false,
            decoration: const InputDecoration(
              labelText: "6-digit code",
              border: OutlineInputBorder(),
            ),
            onSubmitted: (_) => _submit(),
          ),
          const SizedBox(height: AppThemeSpacing.sm),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              TextButton(onPressed: () => context.pop(), child: const Text("Cancel")),
              const SizedBox(width: AppThemeSpacing.xs),
              FilledButton(
                key: const Key("home_otp_submit"),
                onPressed: _submit,
                child: const Text("Verify"),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _ActiveTargetSection extends ConsumerWidget {
  final String? activeTargetNodeId;
  final bool disconnected;
  final VoidCallback onTap;

  const _ActiveTargetSection({
    required this.activeTargetNodeId,
    required this.disconnected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final activePeer = ref.watch(
      peersProvider.select((peers) => peers.where((p) => p.isActiveTarget).firstOrNull),
    );
    return ActiveTargetCard(
      targetLabel: activePeer?.name ?? activeTargetNodeId,
      targetShortId: activePeer == null ? null : formatShortId(activePeer.nodeId),
      targetCodeName: activePeer?.keyPrefix,
      targetSavedName: activePeer?.name,
      disconnected: disconnected,
      onTap: activePeer != null ? () => openPeerDetailSheet(context, ref, activePeer) : onTap,
    );
  }
}
