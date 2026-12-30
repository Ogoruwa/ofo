import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:go_router/go_router.dart";

import "package:ofo_ozi/providers/audit.provider.dart";
import "package:ofo_ozi/routes.dart";
import "package:ofo_ozi/theme/theme.dart";

/// Distinct persistent banner shown while the audit log is unavailable or has failed its
/// integrity check. Never offers a one-tap "ignore".
class AuditStatusBanner extends ConsumerWidget {
  const AuditStatusBanner({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final status = ref.watch(auditHealthProvider);
    if (status == AuditHealthStatus.ok) {
      return const SizedBox.shrink();
    }

    final isUnavailable = status == AuditHealthStatus.unavailable;
    final cs = Theme.of(context).colorScheme;
    final bgColor = isUnavailable ? cs.surfaceContainerHighest : cs.errorContainer;
    final fgColor = isUnavailable ? cs.onSurface : cs.onErrorContainer;
    final borderColor = isUnavailable ? cs.outlineVariant : cs.error;
    final icon = isUnavailable ? Icons.lock_outline : Icons.warning_amber_rounded;
    final title = isUnavailable
        ? "Audit log unavailable."
        : "Audit log failed its integrity check.";
    final body = isUnavailable
        ? "This device isn't accepting commands. Unlock your keyring or check storage access."
        : "This device isn't accepting commands. Review it before resuming.";
    final actionLabel = isUnavailable ? "Try again" : "Review";

    return Padding(
      padding: const EdgeInsets.symmetric(
        horizontal: AppThemeSpacing.md,
        vertical: AppThemeSpacing.xs,
      ),
      child: Material(
        color: bgColor,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(12),
          side: BorderSide(color: borderColor),
        ),
        child: Padding(
          padding: const EdgeInsets.all(AppThemeSpacing.md),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(icon, color: fgColor, size: 22),
              const SizedBox(width: AppThemeSpacing.sm),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text.rich(
                      TextSpan(
                        children: [
                          TextSpan(
                            text: "$title ",
                            style: const TextStyle(fontWeight: FontWeight.w700),
                          ),
                          TextSpan(text: body),
                        ],
                      ),
                      style: Theme.of(context).textTheme.bodyMedium?.copyWith(color: fgColor),
                    ),
                    const SizedBox(height: AppThemeSpacing.sm),
                    Align(
                      alignment: Alignment.centerLeft,
                      child: isUnavailable
                          ? OutlinedButton(
                              onPressed: () => ref.read(auditProvider.notifier).verifyChain(),
                              child: Text(actionLabel),
                            )
                          : FilledButton.tonal(
                              onPressed: () => context.pushNamed(AppRoutes.audit.name),
                              child: Text(actionLabel),
                            ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
