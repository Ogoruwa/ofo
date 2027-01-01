import "dart:async";

import "package:flutter/material.dart";
import "package:go_router/go_router.dart";

import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/widgets/app_feedback.widget.dart";

class AppFeedback {
  static OverlayEntry? _activeEntry;
  static Timer? _dismissTimer;

  static void showSuccess(BuildContext context, String message) =>
      _show(context, AppFeedbackKind.success, message);

  static void showInfo(BuildContext context, String message) =>
      _show(context, AppFeedbackKind.info, message);

  /// Ordinary, recoverable problems. Not for security alerts.
  static void showError(BuildContext context, String message) {
    _show(context, AppFeedbackKind.problem, message, seconds: 6);
  }

  static void showRateLimitError(BuildContext context, String error) {
    AppLogger.error("ui.feedback.rate_limit", error);
    final time = RegExp(r"retry in (.*)").firstMatch(error)?.group(1) ?? "a bit";
    _show(context, AppFeedbackKind.wait, "Too many attempts. Try again in $time.", seconds: 4);
  }

  /// Kill, revocation and audit integrity alerts. Stays until acknowledged.
  static Future<void> showCritical(BuildContext context, String message) {
    AppLogger.error("ui.feedback.critical", message);
    return showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (context) => AlertDialog(
        scrollable: true,
        content: AppFeedbackContent(kind: AppFeedbackKind.critical, message: message),
        actions: [TextButton(onPressed: () => context.pop(), child: const Text("Close"))],
      ),
    );
  }

  static void _dismissActive() {
    _dismissTimer?.cancel();
    _dismissTimer = null;
    _activeEntry?.remove();
    _activeEntry = null;
  }

  static void _show(BuildContext context, AppFeedbackKind kind, String message, {int seconds = 3}) {
    final overlay = Overlay.maybeOf(context, rootOverlay: true);
    if (overlay == null) return;
    _dismissActive();

    final theme = Theme.of(context);
    final snackTheme = theme.snackBarTheme;
    late final OverlayEntry entry;
    entry = OverlayEntry(
      builder: (ctx) {
        final topInset = MediaQuery.paddingOf(ctx).top + 12.0;
        return Positioned(
          top: topInset,
          left: 16,
          right: 16,
          child: Dismissible(
            key: UniqueKey(),
            direction: DismissDirection.up,
            onDismissed: (_) {
              if (_activeEntry == entry) _dismissActive();
            },
            child: Material(
              color: snackTheme.backgroundColor ?? theme.colorScheme.inverseSurface,
              elevation: snackTheme.elevation ?? 4,
              shape:
                  snackTheme.shape ??
                  RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
                child: AppFeedbackContent(kind: kind, message: message),
              ),
            ),
          ),
        );
      },
    );
    _activeEntry = entry;
    overlay.insert(entry);
    _dismissTimer = Timer(Duration(seconds: seconds), () {
      if (_activeEntry == entry) _dismissActive();
    });
  }
}
