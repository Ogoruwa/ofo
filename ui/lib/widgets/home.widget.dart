import "package:flutter/material.dart";
import "package:flutter_svg/flutter_svg.dart";

import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";
import "package:ofo_ozi/widgets/command_receipt.widget.dart";
import "package:ofo_ozi/widgets/node_identity.widget.dart";
import "package:ofo_ozi/providers/voice.provider.dart";
import "package:ofo_ozi/models/home_summary.model.dart";

enum DockPhase { idle, listening, paused, processing, awaitingConfirmation, error, unavailable }

const double _dockTriggerSize = 96;
const double _dockTriggerFrame = 128;
const double _typeButtonSize = 48;
int _columnsForWidth(double width) => width >= 840 ? 4 : 2;

String _modeLabel(String mode) {
  return switch (mode) {
    "controller" => "Controller",
    "target" => "Target",
    "dual" => "Dual",
    _ => mode,
  };
}

enum _NodePresence { visible, hidden, offline, daemonDisconnected, halted }

_NodePresence _presenceFor(NodeStatusDto status) {
  if (!status.running) return _NodePresence.daemonDisconnected;
  if (status.killed) return _NodePresence.halted;
  if (status.targetRole && status.listenAddr == null) {
    return _NodePresence.offline;
  }
  final visibility = status.visibility?.trim().toLowerCase();
  final visible = visibility == "lan" || visibility == "discoverable";
  return visible ? _NodePresence.visible : _NodePresence.hidden;
}

String _presenceLabel(_NodePresence presence, {required bool lanActive, required bool bleActive}) {
  return switch (presence) {
    _NodePresence.visible =>
      (lanActive && bleActive)
          ? "Online · LAN & Bluetooth discovery"
          : (bleActive && !lanActive)
          ? "Online · Bluetooth discovery"
          : "Online, visible on LAN",
    _NodePresence.hidden => "Online, hidden",
    _NodePresence.offline => "Offline",
    _NodePresence.daemonDisconnected => "Disconnected",
    _NodePresence.halted => "Halted",
  };
}

class HomeHeader extends StatelessWidget {
  final VoidCallback onProfilesTap;
  final VoidCallback onSettingsTap;

  const HomeHeader({super.key, required this.onProfilesTap, required this.onSettingsTap});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);

    return SizedBox(
      height: 56,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: AppThemeSpacing.xs),
        child: Stack(
          alignment: Alignment.center,
          children: [
            Semantics(
              label: "Ọfọ Ozi",
              child: SvgPicture.asset(
                "assets/app/wordmark.svg",
                height: 40,
                fit: BoxFit.contain,
                excludeFromSemantics: true,
                placeholderBuilder: (context) => Text(
                  "Ọfọ Ozi",
                  style: theme.textTheme.titleLarge?.copyWith(fontWeight: FontWeight.w600),
                ),
              ),
            ),
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: [
                _HeaderIconButton(
                  key: const Key("home_profiles_button"),
                  icon: Icons.person_outline_rounded,
                  tooltip: "Profiles",
                  semanticLabel: "Open profiles",
                  onTap: onProfilesTap,
                ),
                _HeaderIconButton(
                  key: const Key("home_settings_button"),
                  icon: Icons.settings_outlined,
                  tooltip: "Settings",
                  semanticLabel: "Open settings",
                  onTap: onSettingsTap,
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _HeaderIconButton extends StatelessWidget {
  final IconData icon;
  final String tooltip;
  final String semanticLabel;
  final VoidCallback onTap;

  const _HeaderIconButton({
    super.key,
    required this.icon,
    required this.tooltip,
    required this.semanticLabel,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;

    return Semantics(
      button: true,
      label: semanticLabel,
      child: Tooltip(
        message: tooltip,
        excludeFromSemantics: true,
        child: IconButton(
          onPressed: onTap,
          padding: EdgeInsets.zero,
          constraints: const BoxConstraints.tightFor(width: 48, height: 48),
          style: IconButton.styleFrom(
            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
            minimumSize: const Size(48, 48),
            padding: EdgeInsets.zero,
            foregroundColor: scheme.onSurface,
            backgroundColor: Colors.transparent,
            shape: const CircleBorder(),
          ),
          icon: Icon(icon, size: 24),
        ),
      ),
    );
  }
}

class NodeStatusCard extends StatelessWidget {
  final NodeStatusDto nodeStatus;
  final bool disconnected;
  final bool peerConnected;
  final bool wakeWordEnabled;
  final bool bleDiscoveryActive;
  final VoidCallback onCopyId;
  final VoidCallback? onWakeWordTap;

  const NodeStatusCard({
    super.key,
    required this.nodeStatus,
    required this.disconnected,
    required this.onCopyId,
    this.peerConnected = false,
    this.wakeWordEnabled = false,
    this.bleDiscoveryActive = false,
    this.onWakeWordTap,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final displayName = nodeStatus.nodeIdPhrase.trim().isNotEmpty
        ? nodeStatus.nodeIdPhrase.trim()
        : nodeStatus.displayId;
    final id = formatShortId(
      nodeStatus.displayId.isNotEmpty ? nodeStatus.displayId : nodeStatus.shortNodeId,
    );
    final presence = disconnected ? _NodePresence.daemonDisconnected : _presenceFor(nodeStatus);
    final lanActive = nodeStatus.listenAddr != null && nodeStatus.listenAddr!.isNotEmpty;
    final presenceLabel = _presenceLabel(
      presence,
      lanActive: lanActive,
      bleActive: bleDiscoveryActive && !disconnected,
    );
    final rawRole = _modeLabel(nodeStatus.mode);
    final role = rawRole.isEmpty ? "" : "$rawRole node";
    final hasId = id.isNotEmpty;
    final hasRole = role.isNotEmpty;
    final dotColor = switch (presence) {
      _NodePresence.visible => peerConnected ? const Color(0xFF2E9E5B) : const Color(0xFFE59323),
      _NodePresence.hidden => peerConnected ? const Color(0xFF2E9E5B) : scheme.onSurfaceVariant,
      _NodePresence.offline => scheme.onSurfaceVariant,
      _NodePresence.daemonDisconnected => scheme.onSurfaceVariant,
      _NodePresence.halted => scheme.error,
    };

    return Semantics(
      container: true,
      label: [displayName, if (hasId) "node ID $id", presenceLabel, if (hasRole) role].join(", "),
      hint: hasId ? "Long-press to copy the node ID" : null,
      child: GestureDetector(
        key: const Key("home_node_status"),
        behavior: HitTestBehavior.opaque,
        onLongPress: hasId ? onCopyId : null,
        child: AppSurfaceCard(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      displayName,
                      style: theme.textTheme.titleLarge?.copyWith(fontWeight: FontWeight.w700),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  if (hasId) ...[
                    const SizedBox(width: AppThemeSpacing.sm),
                    AppMonoText(
                      id,
                      key: const Key("node_short_id"),
                      style: theme.textTheme.labelSmall?.copyWith(color: scheme.onSurfaceVariant),
                    ),
                  ],
                ],
              ),
              const SizedBox(height: AppThemeSpacing.xs),
              Row(
                children: [
                  if (disconnected)
                    Icon(Icons.cloud_off_outlined, size: 16, color: scheme.onSurfaceVariant)
                  else
                    _StatusDot(color: dotColor, hollow: presence == _NodePresence.offline),
                  const SizedBox(width: AppThemeSpacing.xs),
                  Expanded(
                    child: Text(
                      presenceLabel,
                      style: theme.textTheme.bodyMedium?.copyWith(
                        color: scheme.onSurface,
                        fontWeight: FontWeight.w500,
                      ),
                    ),
                  ),
                ],
              ),
              if (hasRole || (nodeStatus.controllerRole && !disconnected)) ...[
                const SizedBox(height: AppThemeSpacing.xs),
                Wrap(
                  spacing: AppThemeSpacing.sm,
                  runSpacing: AppThemeSpacing.xxs,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    if (nodeStatus.controllerRole && !disconnected)
                      Semantics(
                        button: onWakeWordTap != null,
                        label: wakeWordEnabled
                            ? "Wake word on. Open Node Settings."
                            : "Wake word off. Open Node Settings.",
                        child: InkWell(
                          key: const Key("wake_word_badge"),
                          borderRadius: BorderRadius.circular(8),
                          onTap: onWakeWordTap,
                          child: Padding(
                            padding: const EdgeInsets.symmetric(vertical: 2, horizontal: 2),
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                Icon(
                                  wakeWordEnabled
                                      ? Icons.hearing_outlined
                                      : Icons.hearing_disabled_outlined,
                                  size: 16,
                                  color: wakeWordEnabled
                                      ? scheme.secondary
                                      : scheme.onSurfaceVariant,
                                ),
                                const SizedBox(width: AppThemeSpacing.xs),
                                Flexible(
                                  child: Text(
                                    wakeWordEnabled ? "Wake word on" : "Wake word off",
                                    style: theme.textTheme.bodySmall?.copyWith(
                                      color: wakeWordEnabled
                                          ? scheme.secondary
                                          : scheme.onSurfaceVariant,
                                      fontWeight: wakeWordEnabled
                                          ? FontWeight.w600
                                          : FontWeight.w500,
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    if (hasRole)
                      Text(
                        role,
                        style: theme.textTheme.titleSmall?.copyWith(
                          color: scheme.onSurface,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                  ],
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

class ActiveTargetCard extends StatelessWidget {
  final String? targetLabel;
  final String? targetShortId;
  final String? targetCodeName;
  final String? targetSavedName;
  final bool disconnected;
  final VoidCallback onTap;

  const ActiveTargetCard({
    super.key,
    required this.targetLabel,
    this.targetShortId,
    this.targetCodeName,
    this.targetSavedName,
    required this.disconnected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final rawTarget = targetLabel?.trim() ?? "";
    final shortId = (targetShortId?.trim().isNotEmpty ?? false)
        ? targetShortId!.trim()
        : (rawTarget.length > 8 ? rawTarget.substring(0, 8) : rawTarget);
    final codeName = targetCodeName?.trim() ?? "";
    final savedName = targetSavedName?.trim();
    final hasTarget = shortId.isNotEmpty || codeName.isNotEmpty || (savedName?.isNotEmpty ?? false);
    final semanticName = disconnected
        ? "Target status unavailable"
        : (hasTarget
              ? ((savedName?.isNotEmpty ?? false)
                    ? savedName!
                    : (codeName.isNotEmpty ? codeName : shortId))
              : "No active target");

    return AppSurfaceCard(
      key: const Key("home_active_target_card"),
      onTap: disconnected ? null : onTap,
      padding: const EdgeInsets.symmetric(
        horizontal: AppThemeSpacing.md,
        vertical: AppThemeSpacing.sm,
      ),
      semanticLabel: "Active target: $semanticName. Tap to change.",
      child: Row(
        children: [
          Icon(
            hasTarget && !disconnected
                ? Icons.devices_other_rounded
                : Icons.device_unknown_outlined,
            size: 20,
            color: hasTarget && !disconnected ? scheme.primary : scheme.onSurfaceVariant,
          ),
          const SizedBox(width: AppThemeSpacing.sm),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  "ACTIVE TARGET",
                  style: theme.textTheme.labelSmall?.copyWith(
                    color: scheme.onSurfaceVariant,
                    fontWeight: FontWeight.w600,
                    letterSpacing: 1.0,
                  ),
                ),
                const SizedBox(height: 2),
                if (hasTarget && !disconnected)
                  NodeIdentityWidget(
                    shortId: shortId,
                    codeName: codeName,
                    savedName: savedName,
                    compact: true,
                  )
                else
                  Text(
                    semanticName,
                    style: theme.textTheme.bodyMedium?.copyWith(
                      color: scheme.onSurfaceVariant,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
              ],
            ),
          ),
          Icon(Icons.chevron_right_rounded, size: 20, color: scheme.onSurfaceVariant),
        ],
      ),
    );
  }
}

class _StatusDot extends StatelessWidget {
  final Color color;
  final bool hollow;

  const _StatusDot({required this.color, required this.hollow});

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;

    return Container(
      width: 8,
      height: 8,
      decoration: BoxDecoration(
        shape: BoxShape.circle,
        color: hollow ? scheme.surface : color,
        border: hollow ? Border.all(color: color, width: 1.5) : null,
      ),
    );
  }
}

class HomeNavCardsContainer extends StatelessWidget {
  final HomeSummary summary;
  final bool controllerOnly;
  final bool disconnected;
  final VoidCallback onQuickActions;
  final VoidCallback onPeers;
  final VoidCallback onAuthority;
  final VoidCallback onAudit;

  const HomeNavCardsContainer({
    super.key,
    required this.summary,
    required this.controllerOnly,
    required this.disconnected,
    required this.onQuickActions,
    required this.onPeers,
    required this.onAuthority,
    required this.onAudit,
  });

  String _peersDescription() {
    if (disconnected) {
      return "Peer status unavailable";
    }
    if (summary.totalNodes == 0) {
      return "No paired Peers";
    }
    return "${summary.onlineNodes} of ${summary.totalNodes} online";
  }

  @override
  Widget build(BuildContext context) {
    final cards = <Widget>[
      _HomeNavCard(
        key: const Key("home_nav_card_quick_actions"),
        icon: Icons.bolt_rounded,
        title: "Quick Actions",
        description: "Run your presets",
        onTap: onQuickActions,
      ),
      _HomeNavCard(
        key: const Key("home_nav_card_peers"),
        icon: Icons.devices_other_rounded,
        title: "Peers",
        description: _peersDescription(),
        onTap: onPeers,
      ),
      _HomeNavCard(
        key: const Key("home_nav_card_authority"),
        icon: Icons.shield_outlined,
        title: "Authority",
        description: "Manage target permissions",
        onTap: onAuthority,
      ),
      _HomeNavCard(
        key: const Key("home_nav_card_audit"),
        icon: Icons.receipt_long_rounded,
        title: "Audit Ledger",
        description: "See command history",
        notice: controllerOnly ? "Not available on controller-only Nodes." : null,
        onTap: controllerOnly ? null : onAudit,
      ),
    ];

    return LayoutBuilder(
      builder: (context, constraints) {
        final columns = _columnsForWidth(constraints.maxWidth);
        const spacing = AppThemeSpacing.sm;
        final rowWidgets = <Widget>[];
        for (var start = 0; start < cards.length; start += columns) {
          final end = (start + columns).clamp(0, cards.length);
          final rowCards = cards.sublist(start, end);
          final row = <Widget>[];
          for (var i = 0; i < columns; i++) {
            if (i > 0) row.add(const SizedBox(width: spacing));
            row.add(Expanded(child: i < rowCards.length ? rowCards[i] : const SizedBox.shrink()));
          }
          rowWidgets.add(
            IntrinsicHeight(
              child: Row(crossAxisAlignment: CrossAxisAlignment.stretch, children: row),
            ),
          );
          if (end < cards.length) rowWidgets.add(const SizedBox(height: spacing));
        }
        return Column(
          key: const Key("home_nav_grid"),
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: rowWidgets,
        );
      },
    );
  }
}

class _HomeNavCard extends StatelessWidget {
  final IconData icon;
  final String title;
  final String description;
  final String? notice;
  final VoidCallback? onTap;

  const _HomeNavCard({
    super.key,
    required this.icon,
    required this.title,
    required this.description,
    required this.onTap,
    this.notice,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final enabled = onTap != null;
    final semanticLabel = notice == null ? "$title. $description" : "$title. $description. $notice";

    return Opacity(
      opacity: enabled ? 1.0 : 0.65,
      child: AppSurfaceCard(
        onTap: onTap,
        padding: const EdgeInsets.all(AppThemeSpacing.md),
        semanticLabel: semanticLabel,
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Icon(icon, size: 24, color: scheme.onSurfaceVariant),
            const SizedBox(width: AppThemeSpacing.xs),
            Expanded(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    title,
                    style: theme.textTheme.titleLarge?.copyWith(
                      fontSize: 20,
                      fontWeight: FontWeight.w600,
                      color: scheme.onSurface,
                      height: 1.2,
                    ),
                  ),
                  const SizedBox(height: AppThemeSpacing.xxs),
                  Text(
                    description,
                    style: theme.textTheme.bodyMedium?.copyWith(
                      fontSize: 15,
                      color: scheme.onSurfaceVariant,
                    ),
                  ),
                  if (notice != null) ...[
                    const SizedBox(height: AppThemeSpacing.xxs),
                    Text(
                      notice!,
                      style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                    ),
                  ],
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class HomeVoiceDock extends StatelessWidget {
  final DockPhase phase;
  final String stateLabel;
  final VoiceIssue? issue;
  final List<Widget> issueActions;
  final VoicePreviewDto? preview;
  final Animation<double> pulseAnimation;
  final bool disableAnimations;
  final bool showTextFallback;
  final bool haltVisible;
  final bool cancelVisible;
  final bool disconnected;
  final VoidCallback onRetry;
  final TextEditingController commandController;
  final VoidCallback onSubmitCommand;
  final VoidCallback onTapSpeak;
  final VoidCallback onLongPressStart;
  final VoidCallback onLongPressEnd;
  final VoidCallback onTapType;
  final VoidCallback onCancel;
  final VoidCallback onHalt;
  final VoidCallback onDismissPreview;
  final bool paused;
  final bool pauseAvailable;
  final VoidCallback onTogglePause;

  const HomeVoiceDock({
    super.key,
    required this.phase,
    required this.stateLabel,
    required this.issue,
    required this.issueActions,
    required this.preview,
    required this.pulseAnimation,
    required this.disableAnimations,
    required this.showTextFallback,
    required this.haltVisible,
    required this.cancelVisible,
    required this.disconnected,
    required this.onRetry,
    required this.commandController,
    required this.onSubmitCommand,
    required this.onTapSpeak,
    required this.onLongPressStart,
    required this.onLongPressEnd,
    required this.onTapType,
    required this.onCancel,
    required this.onHalt,
    required this.onDismissPreview,
    required this.paused,
    required this.pauseAvailable,
    required this.onTogglePause,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    const activeWordmarkColor = wordmarkGold;
    final processingColor = scheme.tertiary;
    final isListening = phase == DockPhase.listening;
    final isPaused = phase == DockPhase.paused;
    final isProcessing = phase == DockPhase.processing;
    final isAwaiting = phase == DockPhase.awaitingConfirmation;

    // Active (listening / awaiting confirmation) matches the wordmark (#E5A93C);
    // paused uses secondary tone to match the pause control;
    // processing uses the distinct tertiary tone (matching its progress ring);
    // inactive/disconnected stays muted stone (`onSurfaceVariant`).
    final Color speakColor;
    if (disconnected) {
      speakColor = scheme.onSurfaceVariant;
    } else if (isListening || isAwaiting) {
      speakColor = activeWordmarkColor;
    } else if (isPaused) {
      speakColor = scheme.secondary;
    } else if (isProcessing) {
      speakColor = processingColor;
    } else {
      speakColor = scheme.onSurfaceVariant;
    }

    final speakSemanticLabel = switch (phase) {
      DockPhase.idle => "Voice input. Tap to speak.",
      DockPhase.listening => "Voice input. Listening.",
      DockPhase.paused => "Voice input. Listening paused. Tap to resume.",
      DockPhase.processing => "Voice input. Processing.",
      DockPhase.awaitingConfirmation => "Voice input. Awaiting confirmation.",
      DockPhase.error => "Voice input. Voice error.",
      DockPhase.unavailable => "Voice input. $stateLabel.",
    };

    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (preview != null) ...[
          CommandReceiptCard(
            receipt: CommandReceipt.fromVoicePreview(preview!),
            onDismiss: onDismissPreview,
          ),
          const SizedBox(height: AppThemeSpacing.xs),
        ],
        SizedBox(
          width: double.infinity,
          height: _dockTriggerFrame,
          child: Stack(
            alignment: Alignment.center,
            clipBehavior: Clip.none,
            children: [
              if (isListening && !disableAnimations)
                RepaintBoundary(
                  child: AnimatedBuilder(
                    animation: pulseAnimation,
                    builder: (context, _) {
                      final t = pulseAnimation.value;
                      final diameter = _dockTriggerSize + (t * 16);
                      return Container(
                        width: diameter,
                        height: diameter,
                        decoration: BoxDecoration(
                          shape: BoxShape.circle,
                          border: Border.all(
                            color: activeWordmarkColor.withValues(alpha: (1 - t) * 0.55),
                            width: 1.5,
                          ),
                        ),
                      );
                    },
                  ),
                ),
              if (isProcessing)
                SizedBox(
                  width: _dockTriggerSize + 12,
                  height: _dockTriggerSize + 12,
                  child: CircularProgressIndicator(
                    strokeWidth: 2,
                    color: processingColor,
                    value: disableAnimations ? 0.7 : null,
                  ),
                ),
              Semantics(
                button: true,
                enabled: !disconnected,
                label: speakSemanticLabel,
                hint: disconnected ? null : "Tap to start or stop. Hold to talk.",
                onTap: disconnected ? null : onTapSpeak,
                child: GestureDetector(
                  key: const Key("voice_trigger_button"),
                  behavior: HitTestBehavior.opaque,
                  onTap: disconnected ? null : onTapSpeak,
                  onLongPressStart: disconnected ? null : (_) => onLongPressStart(),
                  onLongPressEnd: disconnected ? null : (_) => onLongPressEnd(),
                  child: AnimatedContainer(
                    duration: AppThemeMotion.duration(context, AppThemeMotion.fast),
                    curve: AppThemeMotion.curve,
                    width: _dockTriggerSize,
                    height: _dockTriggerSize,
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      color: scheme.surface,
                      border: Border.all(color: speakColor, width: isListening ? 2.5 : 2),
                      boxShadow: (!disconnected && isListening)
                          ? [
                              BoxShadow(
                                color: activeWordmarkColor.withValues(alpha: 0.35),
                                blurRadius: 16,
                                spreadRadius: 2,
                              ),
                            ]
                          : null,
                    ),
                    child: Center(
                      child: SvgPicture.asset(
                        "assets/icons/speak.svg",
                        width: 50,
                        height: 50,
                        colorFilter: ColorFilter.mode(speakColor, BlendMode.srcIn),
                        excludeFromSemantics: true,
                        placeholderBuilder: (context) =>
                            Icon(Icons.graphic_eq_rounded, size: 56, color: speakColor),
                      ),
                    ),
                  ),
                ),
              ),
              if (pauseAvailable && !disconnected)
                Transform.translate(
                  offset: const Offset(-86, 32),
                  child: _DockSideButton(
                    key: const Key("voice_pause_toggle"),
                    icon: paused ? Icons.play_arrow_rounded : Icons.pause_rounded,
                    label: paused ? "Resume listening" : "Pause listening",
                    active: paused,
                    onTap: onTogglePause,
                  ),
                ),
              Transform.translate(
                offset: const Offset(86, 32),
                child: cancelVisible && !disconnected
                    ? _DockSideButton(
                        key: const Key("voice_cancel_button"),
                        icon: Icons.close_rounded,
                        label: "Cancel",
                        active: false,
                        onTap: onCancel,
                      )
                    : _TypeButton(
                        key: const Key("text_fallback_toggle"),
                        active: showTextFallback,
                        onTap: disconnected ? null : onTapType,
                      ),
              ),
            ],
          ),
        ),
        const SizedBox(height: AppThemeSpacing.xs),
        if (disconnected)
          AppSurfaceCard(
            key: const Key("voice_issue_card"),
            padding: const EdgeInsets.symmetric(
              horizontal: AppThemeSpacing.sm,
              vertical: AppThemeSpacing.xs,
            ),
            child: Row(
              children: [
                Icon(Icons.cloud_off_outlined, size: 20, color: scheme.onSurfaceVariant),
                const SizedBox(width: AppThemeSpacing.xs),
                Expanded(
                  child: Text(
                    "Ọfọ isn't running on this device",
                    style: theme.textTheme.bodyMedium?.copyWith(color: scheme.onSurface),
                  ),
                ),
                const SizedBox(width: AppThemeSpacing.xs),
                OutlinedButton(
                  key: const Key("voice_issue_primary"),
                  onPressed: onRetry,
                  child: const Text("Retry"),
                ),
              ],
            ),
          )
        else ...[
          Wrap(
            key: const Key("voice_state_label"),
            alignment: WrapAlignment.center,
            crossAxisAlignment: WrapCrossAlignment.center,
            spacing: AppThemeSpacing.xs,
            runSpacing: AppThemeSpacing.xxs,
            children: [
              if (phase == DockPhase.processing)
                SizedBox(
                  width: 16,
                  height: 16,
                  child: CircularProgressIndicator(
                    strokeWidth: 2,
                    color: processingColor,
                    value: disableAnimations ? 0.7 : null,
                  ),
                ),
              if (phase == DockPhase.awaitingConfirmation)
                Icon(Icons.pending_outlined, size: 16, color: scheme.primary),
              if (phase == DockPhase.error)
                Icon(Icons.error_outline_rounded, size: 16, color: scheme.onSurface),
              if (phase == DockPhase.unavailable)
                Icon(
                  issue?.kind == VoiceIssueKind.daemonDisconnected
                      ? Icons.cloud_off_outlined
                      : Icons.info_outline_rounded,
                  size: 16,
                  color: scheme.onSurfaceVariant,
                ),
              if (phase == DockPhase.paused)
                Icon(Icons.pause_circle_outline_rounded, size: 16, color: scheme.secondary),
              if (phase == DockPhase.listening)
                Icon(Icons.graphic_eq_rounded, size: 16, color: scheme.primary),
              Text(
                stateLabel,
                textAlign: TextAlign.center,
                style: theme.textTheme.labelLarge?.copyWith(color: scheme.onSurface),
              ),
            ],
          ),
          if (issue != null) ...[
            const SizedBox(height: AppThemeSpacing.xs),
            AppSurfaceCard(
              key: const Key("voice_issue_card"),
              padding: const EdgeInsets.symmetric(
                horizontal: AppThemeSpacing.sm,
                vertical: AppThemeSpacing.xs,
              ),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    issue!.message,
                    textAlign: TextAlign.center,
                    style: theme.textTheme.bodyMedium?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                  if (issueActions.isNotEmpty) ...[
                    const SizedBox(height: AppThemeSpacing.xs),
                    Wrap(
                      alignment: WrapAlignment.center,
                      spacing: AppThemeSpacing.xs,
                      runSpacing: AppThemeSpacing.xs,
                      children: issueActions,
                    ),
                  ],
                ],
              ),
            ),
          ],
        ],
      ],
    );
  }
}

class HomeCommandComposer extends StatelessWidget {
  final TextEditingController controller;
  final VoicePreviewDto? preview;
  final bool submitting;
  final VoidCallback onDismissPreview;
  final VoidCallback onSubmit;
  final VoidCallback onClose;

  const HomeCommandComposer({
    super.key,
    required this.controller,
    required this.preview,
    this.submitting = false,
    required this.onDismissPreview,
    required this.onSubmit,
    required this.onClose,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    return Material(
      key: const Key("home_command_composer"),
      color: scheme.surfaceContainerLow,
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(
        borderRadius: const BorderRadius.vertical(top: Radius.circular(20)),
        side: BorderSide(color: scheme.outlineVariant),
      ),
      clipBehavior: Clip.antiAlias,
      child: SafeArea(
        top: false,
        child: Center(
          heightFactor: 1.0,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 760),
            child: Padding(
              padding: const EdgeInsets.fromLTRB(
                AppThemeSpacing.xs,
                AppThemeSpacing.xs,
                AppThemeSpacing.xs,
                AppThemeSpacing.xs,
              ),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  if (preview != null) ...[
                    Padding(
                      padding: const EdgeInsets.symmetric(horizontal: AppThemeSpacing.xxs),
                      child: CommandReceiptCard(
                        receipt: CommandReceipt.fromVoicePreview(preview!),
                        onDismiss: onDismissPreview,
                      ),
                    ),
                    const SizedBox(height: AppThemeSpacing.xs),
                  ],
                  Row(
                    children: [
                      IconButton(
                        key: const Key("command_composer_close"),
                        onPressed: onClose,
                        tooltip: "Back to voice",
                        constraints: const BoxConstraints.tightFor(width: 48, height: 48),
                        icon: Icon(Icons.keyboard_hide_outlined, color: scheme.onSurfaceVariant),
                      ),
                      Expanded(
                        child: TextField(
                          key: const Key("typed_command_field"),
                          controller: controller,
                          autofocus: true,
                          textInputAction: TextInputAction.send,
                          onSubmitted: (_) => onSubmit(),
                          style: theme.textTheme.bodyMedium?.copyWith(color: scheme.onSurface),
                          decoration: const InputDecoration(
                            hintText: "Type a command",
                            filled: false,
                            border: InputBorder.none,
                            enabledBorder: InputBorder.none,
                            focusedBorder: InputBorder.none,
                            contentPadding: EdgeInsets.symmetric(
                              horizontal: AppThemeSpacing.xxs,
                              vertical: 12,
                            ),
                          ),
                        ),
                      ),
                      IconButton(
                        key: const Key("typed_command_send"),
                        onPressed: submitting ? null : onSubmit,
                        tooltip: submitting ? "Sending…" : "Send command",
                        constraints: const BoxConstraints.tightFor(width: 48, height: 48),
                        icon: submitting
                            ? SizedBox(
                                width: 18,
                                height: 18,
                                child: CircularProgressIndicator(
                                  strokeWidth: 2,
                                  color: scheme.primary,
                                ),
                              )
                            : Icon(Icons.arrow_upward_rounded, color: scheme.primary),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _DockSideButton extends StatelessWidget {
  final IconData icon;
  final String label;
  final bool active;
  final VoidCallback? onTap;

  const _DockSideButton({
    super.key,
    required this.icon,
    required this.label,
    required this.active,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final Color color;
    if (onTap == null) {
      color = scheme.outline;
    } else if (active) {
      color = scheme.secondary;
    } else {
      color = scheme.onSurfaceVariant;
    }

    return Semantics(
      button: true,
      enabled: onTap != null,
      toggled: active,
      label: label,
      child: Tooltip(
        message: label,
        excludeFromSemantics: true,
        child: SizedBox(
          width: _typeButtonSize,
          height: _typeButtonSize,
          child: Material(
            color: scheme.surface,
            surfaceTintColor: Colors.transparent,
            shape: CircleBorder(
              side: BorderSide(color: active ? scheme.secondary : scheme.outlineVariant),
            ),
            clipBehavior: Clip.antiAlias,
            child: InkWell(
              onTap: onTap,
              customBorder: const CircleBorder(),
              child: Icon(icon, size: 22, color: color),
            ),
          ),
        ),
      ),
    );
  }
}

class _TypeButton extends StatelessWidget {
  final bool active;
  final VoidCallback? onTap;

  const _TypeButton({super.key, required this.active, required this.onTap});

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final color = onTap == null
        ? scheme.outline
        : active
        ? scheme.primary
        : scheme.onSurfaceVariant;

    return Semantics(
      button: true,
      enabled: onTap != null,
      label: "Type a command",
      child: Tooltip(
        message: "Type",
        excludeFromSemantics: true,
        child: SizedBox(
          width: _typeButtonSize,
          height: _typeButtonSize,
          child: Material(
            color: scheme.surface,
            surfaceTintColor: Colors.transparent,
            shape: CircleBorder(
              side: BorderSide(color: active ? scheme.primary : scheme.outlineVariant),
            ),
            clipBehavior: Clip.antiAlias,
            child: InkWell(
              onTap: onTap,
              customBorder: const CircleBorder(),
              child: Icon(Icons.keyboard_alt_outlined, size: 22, color: color),
            ),
          ),
        ),
      ),
    );
  }
}
