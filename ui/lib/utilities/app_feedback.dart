import "package:flutter/material.dart";
import "package:go_router/go_router.dart";

import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/widgets/app_feedback.widget.dart";

class AppFeedback {
  static void showSuccess(BuildContext context, String message) =>
      _show(context, AppFeedbackKind.success, message);

  static void showInfo(BuildContext context, String message) =>
      _show(context, AppFeedbackKind.info, message);

  /// Ordinary, recoverable problems. Not for security alerts.
  static void showError(BuildContext context, String message) {
    AppLogger.error("ui.feedback.error", message);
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

  static void _show(BuildContext context, AppFeedbackKind kind, String message, {int seconds = 3}) {
    // Colours, shape and floating behaviour come from snackBarTheme.
    final bottomOffset = MediaQuery.viewInsetsOf(context).bottom > 0 ? 12.0 : 88.0;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(
        SnackBar(
          duration: Duration(seconds: seconds),
          margin: EdgeInsets.fromLTRB(16, 0, 16, bottomOffset),
          content: AppFeedbackContent(kind: kind, message: message),
        ),
      );
  }
}
