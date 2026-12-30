import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:go_router/go_router.dart";

import "package:ofo_ozi/providers/mini_hud.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/routes.dart";

/// Lightweight floating Desktop Mini-HUD popover.
///
/// Combines:
/// - Persistent Active-Control status + one-tap Tier 9 Halt bar (stark crimson reserved strictly here).
/// - Push-to-talk trigger scoped to [miniHudSurfaceId].
/// - Quick text command input scoped to [miniHudSurfaceId].
/// - Strictly ephemeral in-memory **Command receipt** feed.
class MiniHudRoute extends ConsumerStatefulWidget {
  const MiniHudRoute({super.key});

  @override
  ConsumerState<MiniHudRoute> createState() => _MiniHudRouteState();
}

class _MiniHudRouteState extends ConsumerState<MiniHudRoute> {
  final TextEditingController _textController = TextEditingController();
  bool _submitting = false;

  @override
  void dispose() {
    _textController.dispose();
    super.dispose();
  }

  Future<void> _submitText() async {
    final text = _textController.text.trim();
    if (text.isEmpty || _submitting) return;
    setState(() => _submitting = true);
    try {
      await ref.read(miniHudMicActiveProvider.notifier).submitText(text);
      _textController.clear();
    } finally {
      if (mounted) {
        setState(() => _submitting = false);
      }
    }
  }

  Future<void> _toggleVoice(bool micActive) async {
    final notifier = ref.read(miniHudMicActiveProvider.notifier);
    if (micActive) {
      await notifier.stopVoice();
    } else {
      await notifier.startVoice();
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final status = ref.watch(nodeStatusProvider);
    final micActive = ref.watch(miniHudMicActiveProvider);
    final preview = ref.watch(miniHudPreviewProvider);
    final outcome = ref.watch(miniHudOutcomeProvider);

    return Scaffold(
      backgroundColor: scheme.surfaceContainerLowest,
      body: SafeArea(
        child: Column(
          children: [
            // Persistent Active-Control + one-tap Tier 9 Halt bar.
            Container(
              key: const Key("mini_hud_halt_bar"),
              width: double.infinity,
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
              decoration: BoxDecoration(
                color: scheme.surface,
                border: Border(bottom: BorderSide(color: scheme.outlineVariant)),
              ),
              child: Row(
                children: [
                  Icon(
                    status.killed ? Icons.block_outlined : Icons.verified_user_outlined,
                    size: 18,
                    color: status.killed ? scheme.error : scheme.secondary,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Text(
                          status.killed ? "Remote control halted" : status.displayId,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: theme.textTheme.labelLarge?.copyWith(fontWeight: FontWeight.w600),
                        ),
                        Text(
                          status.mode.isEmpty ? "Offline" : status.mode,
                          style: theme.textTheme.labelSmall?.copyWith(
                            color: scheme.onSurfaceVariant,
                          ),
                        ),
                      ],
                    ),
                  ),
                  IconButton(
                    key: const Key("mini_hud_expand_button"),
                    tooltip: "Open Ọfọ",
                    icon: const Icon(Icons.open_in_full, size: 18),
                    onPressed: () => context.goNamed(AppRoutes.home.name),
                  ),
                  const SizedBox(width: 4),
                  Semantics(
                    button: true,
                    label: "Halt remote control",
                    child: FilledButton.icon(
                      key: const Key("mini_hud_halt_button"),
                      style: FilledButton.styleFrom(
                        backgroundColor: scheme.error,
                        foregroundColor: scheme.onError,
                        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
                      ),
                      onPressed: () => ref.read(miniHudMicActiveProvider.notifier).halt(),
                      icon: const Icon(Icons.stop_circle_outlined, size: 18),
                      label: const Text("Halt"),
                    ),
                  ),
                ],
              ),
            ),
            Expanded(
              child: ListView(
                padding: const EdgeInsets.all(12),
                children: [
                  if (status.controllerRole) ...[
                    Row(
                      children: [
                        Expanded(
                          child: FilledButton.icon(
                            key: const Key("mini_hud_ptt_button"),
                            style: FilledButton.styleFrom(
                              backgroundColor: micActive ? scheme.secondary : scheme.primary,
                              foregroundColor: micActive ? scheme.onSecondary : scheme.onPrimary,
                              padding: const EdgeInsets.symmetric(vertical: 14),
                            ),
                            onPressed: () => _toggleVoice(micActive),
                            icon: Icon(micActive ? Icons.mic : Icons.mic_none_outlined),
                            label: Text(micActive ? "Listening · Tap to stop" : "Tap to speak"),
                          ),
                        ),
                        if (micActive) ...[
                          const SizedBox(width: 8),
                          IconButton.outlined(
                            key: const Key("mini_hud_cancel_voice_button"),
                            tooltip: "Cancel voice",
                            icon: const Icon(Icons.close),
                            onPressed: () =>
                                ref.read(miniHudMicActiveProvider.notifier).cancelVoice(),
                          ),
                        ],
                      ],
                    ),
                    const SizedBox(height: 10),
                    Row(
                      children: [
                        Expanded(
                          child: TextField(
                            key: const Key("mini_hud_text_field"),
                            controller: _textController,
                            textInputAction: TextInputAction.send,
                            onSubmitted: (_) => _submitText(),
                            decoration: const InputDecoration(
                              hintText: "Type a command...",
                              isDense: true,
                              border: OutlineInputBorder(),
                            ),
                          ),
                        ),
                        const SizedBox(width: 8),
                        IconButton.filledTonal(
                          key: const Key("mini_hud_send_button"),
                          tooltip: "Send command",
                          onPressed: _submitting ? null : _submitText,
                          icon: const Icon(Icons.arrow_upward_rounded, size: 18),
                        ),
                      ],
                    ),
                    const SizedBox(height: 12),
                  ] else
                    Padding(
                      padding: const EdgeInsets.symmetric(vertical: 16),
                      child: Text(
                        "Voice and command input require a Controller mode.",
                        textAlign: TextAlign.center,
                        style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                      ),
                    ),
                  if (preview != null) ...[
                    Container(
                      key: const Key("mini_hud_preview_card"),
                      padding: const EdgeInsets.all(10),
                      decoration: BoxDecoration(
                        color: scheme.surface,
                        borderRadius: BorderRadius.circular(10),
                        border: Border.all(color: scheme.secondary),
                      ),
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Icon(Icons.hearing_outlined, size: 16, color: scheme.secondary),
                          const SizedBox(width: 8),
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Text(
                                  preview.heardText,
                                  style: theme.textTheme.bodySmall?.copyWith(
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                                const SizedBox(height: 2),
                                Text(
                                  preview.dispatchedMessage,
                                  style: theme.textTheme.bodySmall?.copyWith(
                                    color: scheme.onSurfaceVariant,
                                  ),
                                ),
                              ],
                            ),
                          ),
                          IconButton(
                            tooltip: "Dismiss preview",
                            icon: const Icon(Icons.close, size: 16),
                            onPressed: () => ref.read(miniHudPreviewProvider.notifier).dismiss(),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(height: 8),
                  ],
                  if (outcome != null)
                    Container(
                      key: const Key("mini_hud_outcome_card"),
                      padding: const EdgeInsets.all(10),
                      decoration: BoxDecoration(
                        color: scheme.surface,
                        borderRadius: BorderRadius.circular(10),
                        border: Border.all(color: scheme.outlineVariant),
                      ),
                      child: Row(
                        children: [
                          Icon(Icons.info_outline, size: 16, color: scheme.onSurfaceVariant),
                          const SizedBox(width: 8),
                          Expanded(child: Text(outcome.message, style: theme.textTheme.bodySmall)),
                          IconButton(
                            tooltip: "Dismiss status",
                            icon: const Icon(Icons.close, size: 16),
                            onPressed: () => ref.read(miniHudOutcomeProvider.notifier).clear(),
                          ),
                        ],
                      ),
                    ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}
