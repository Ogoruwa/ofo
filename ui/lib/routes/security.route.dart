import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/platform/local_auth.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/utilities/app_feedback.dart";
import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

class SecurityRoute extends ConsumerStatefulWidget {
  const SecurityRoute({super.key});

  @override
  ConsumerState<SecurityRoute> createState() => _SecurityRouteState();
}

class _SecurityRouteState extends ConsumerState<SecurityRoute> {
  LocalAuthStatusDto? _authStatus;
  bool _loading = false;
  bool _busy = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    _refreshStatus();
  }

  Future<void> _refreshStatus() async {
    if (!ref.read(nodeStatusProvider).running) return;
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final status = await ref.read(ofoBridgeProvider).localAuthStatus();
      if (!mounted) return;
      setState(() => _authStatus = status);
    } catch (error, stack) {
      AppLogger.error("security.local_auth_status", error, stack);
      if (!mounted) return;
      setState(() => _error = "Could not check local unlock status.");
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _unlockNow() async {
    if (!LocalAuthPlatform.isSupported) {
      AppFeedback.showInfo(
        context,
        "OS biometric/Polkit unlock is available on Android, iOS, and Linux.",
      );
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final bridge = ref.read(ofoBridgeProvider);
      final ok = await LocalAuthPlatform.unlockWithOsPrompt(bridge);
      await ref.read(nodeStatusProvider.notifier).refresh();
      await _refreshStatus();
      if (!mounted) return;
      if (ok) {
        AppFeedback.showSuccess(context, "Device unlocked for sensitive actions.");
      } else {
        setState(() => _error = "Local unlock was cancelled or not verified.");
      }
    } catch (error, stack) {
      AppLogger.error("security.unlock", error, stack);
      if (!mounted) return;
      setState(() => _error = "Could not complete local unlock: $error");
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _lockNow() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await ref.read(ofoBridgeProvider).localAuthLock();
      await ref.read(nodeStatusProvider.notifier).refresh();
      await _refreshStatus();
      if (!mounted) return;
      AppFeedback.showSuccess(context, "Local unlock locked.");
    } catch (error, stack) {
      AppLogger.error("security.lock", error, stack);
      if (!mounted) return;
      setState(() => _error = "Could not lock local unlock: $error");
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final nodeStatus = ref.watch(nodeStatusProvider);
    final unlocked = _authStatus?.unlocked ?? nodeStatus.localUnlocked;
    final remainingSecs = _authStatus != null
        ? (_authStatus!.remainingMs.toInt() / 1000).ceil()
        : (nodeStatus.localUnlockRemainingMs.toInt() / 1000).ceil();
    final windowSecs = _authStatus != null ? (_authStatus!.windowMs.toInt() / 1000).round() : 120;

    return AppPageScaffold(
      title: "Security",
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 32),
        children: [
          AppSurfaceCard(
            key: const Key("security_local_unlock_card"),
            padding: const EdgeInsets.all(AppThemeSpacing.md),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Icon(
                      unlocked ? Icons.lock_open_rounded : Icons.lock_outline_rounded,
                      color: unlocked ? scheme.secondary : scheme.onSurfaceVariant,
                      size: 20,
                    ),
                    const SizedBox(width: AppThemeSpacing.xs),
                    Expanded(
                      child: Text(
                        "Local unlock",
                        style: theme.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w600),
                      ),
                    ),
                    if (_loading)
                      const SizedBox(
                        width: 16,
                        height: 16,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    else
                      AppStatusPill(
                        label: unlocked ? "Unlocked · $remainingSecs s" : "Locked",
                        tone: unlocked ? AppTone.amber : AppTone.neutral,
                      ),
                  ],
                ),
                const SizedBox(height: AppThemeSpacing.xs),
                Text(
                  "Required for pairing, policy changes, and clearing Kill. Stays open for $windowSecs s.",
                  style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                ),
                if (_error != null) ...[
                  const SizedBox(height: AppThemeSpacing.xs),
                  Text(_error!, style: theme.textTheme.bodySmall?.copyWith(color: scheme.error)),
                ],
                const SizedBox(height: AppThemeSpacing.md),
                if (!nodeStatus.running)
                  Text(
                    "Start the node to manage local unlock.",
                    style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                  )
                else
                  Wrap(
                    spacing: AppThemeSpacing.xs,
                    runSpacing: AppThemeSpacing.xs,
                    children: [
                      FilledButton.icon(
                        key: const Key("security_unlock_button"),
                        onPressed: _busy ? null : _unlockNow,
                        icon: _busy
                            ? const SizedBox(
                                width: 16,
                                height: 16,
                                child: CircularProgressIndicator(strokeWidth: 2),
                              )
                            : const Icon(Icons.fingerprint_rounded, size: 18),
                        label: Text(unlocked ? "Refresh unlock" : "Unlock device"),
                      ),
                      if (unlocked)
                        OutlinedButton.icon(
                          key: const Key("security_lock_button"),
                          onPressed: _busy ? null : _lockNow,
                          icon: const Icon(Icons.lock_outline_rounded, size: 18),
                          label: const Text("Lock now"),
                        ),
                    ],
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
