import "package:flutter/material.dart";
import "package:flutter/services.dart";
import "package:go_router/go_router.dart";

import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

Future<bool?> showOfoConfirmationSheet({
  required BuildContext context,
  required String title,
  required String summary,
  required String confirmLabel,
  String cancelLabel = "Cancel",
  bool destructive = false,
}) {
  return showOfoOziBottomSheet<bool>(
    context: context,
    builder: (context) => AppConfirmationSheet(
      title: title,
      summary: summary,
      confirmLabel: confirmLabel,
      cancelLabel: cancelLabel,
      destructive: destructive,
    ),
  );
}

class AppConfirmationSheet extends StatelessWidget {
  final String title;
  final String summary;
  final String confirmLabel;
  final String cancelLabel;
  final bool destructive;

  const AppConfirmationSheet({
    super.key,
    required this.title,
    required this.summary,
    required this.confirmLabel,
    this.cancelLabel = "Cancel",
    this.destructive = false,
  });

  @override
  Widget build(BuildContext context) {
    final confirmButton = ElevatedButton(
      onPressed: () => context.pop(true),
      style: destructive ? AppButtonStyles.destructiveFilled(context) : null,
      child: Text(confirmLabel),
    );
    final cancelButton = OutlinedButton(
      onPressed: () => context.pop(false),
      child: Text(cancelLabel),
    );

    return AppSheetFrame(
      title: title,
      description: summary,
      destructive: destructive,
      footer: Row(
        children: [
          Expanded(child: cancelButton),
          const SizedBox(width: AppThemeSpacing.sm),
          Expanded(child: confirmButton),
        ],
      ),
      child: const SizedBox.shrink(),
    );
  }
}

Future<String?> showOfoOtpSheet({
  required BuildContext context,
  required String title,
  required String summary,
  String submitLabel = "Verify code",
}) {
  return showOfoOziBottomSheet<String>(
    context: context,
    isScrollControlled: true,
    builder: (context) => AppOtpSheet(title: title, summary: summary, submitLabel: submitLabel),
  );
}

class AppOtpSheet extends StatefulWidget {
  final String title;
  final String summary;
  final String submitLabel;

  const AppOtpSheet({
    super.key,
    required this.title,
    required this.summary,
    this.submitLabel = "Verify code",
  });

  @override
  State<AppOtpSheet> createState() => _AppOtpSheetState();
}

class _AppOtpSheetState extends State<AppOtpSheet> {
  final _controller = TextEditingController();
  final _focusNode = FocusNode();
  bool _invalid = false;

  @override
  void initState() {
    super.initState();
    _controller.addListener(_onChanged);
    _focusNode.addListener(_onChanged);
  }

  @override
  void dispose() {
    _controller.removeListener(_onChanged);
    _focusNode.removeListener(_onChanged);
    _controller.dispose();
    _focusNode.dispose();
    super.dispose();
  }

  void _onChanged() {
    if (mounted) {
      setState(() => _invalid = false);
    }
  }

  void _submit() {
    final code = _controller.text.trim();
    if (code.length != 6) {
      setState(() => _invalid = true);
      return;
    }
    context.pop(code);
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final complete = _controller.text.length == 6;

    return Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
      child: AppSheetFrame(
        title: widget.title,
        description: widget.summary,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            AppOtpInput(controller: _controller, focusNode: _focusNode, hasError: _invalid),
            if (_invalid) ...[
              const SizedBox(height: AppThemeSpacing.xs),
              Text(
                "Enter the six-digit authenticator code.",
                style: theme.textTheme.bodySmall?.copyWith(color: scheme.error),
              ),
            ],
            const SizedBox(height: AppThemeSpacing.md),
            Row(
              children: [
                Expanded(
                  child: OutlinedButton(
                    onPressed: () => context.pop(),
                    child: const Text("Cancel"),
                  ),
                ),
                const SizedBox(width: AppThemeSpacing.sm),
                Expanded(
                  child: ElevatedButton(
                    onPressed: complete ? _submit : null,
                    child: Text(widget.submitLabel),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class AppOtpInput extends StatelessWidget {
  final TextEditingController controller;
  final FocusNode focusNode;
  final bool hasError;

  const AppOtpInput({
    super.key,
    required this.controller,
    required this.focusNode,
    this.hasError = false,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final digits = controller.text;
    final focusedIndex = focusNode.hasFocus ? (digits.length >= 6 ? 5 : digits.length) : -1;

    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: focusNode.requestFocus,
      child: SizedBox(
        height: 56,
        child: Stack(
          children: [
            Row(
              children: [
                for (var i = 0; i < 6; i++) ...[
                  if (i > 0) const SizedBox(width: AppThemeSpacing.xs),
                  Expanded(
                    child: Container(
                      height: 56,
                      alignment: Alignment.center,
                      decoration: BoxDecoration(
                        color: scheme.surfaceContainerLow,
                        borderRadius: const BorderRadius.all(Radius.circular(10)),
                        border: Border.all(
                          color: hasError
                              ? scheme.error
                              : (focusedIndex == i ? scheme.primary : scheme.outlineVariant),
                          width: focusedIndex == i || hasError ? 1.5 : 1,
                        ),
                      ),
                      child: Text(
                        i < digits.length ? digits[i] : "",
                        style: AppThemeTextStyles.mono(
                          color: scheme.onSurface,
                          fontSize: 22,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                    ),
                  ),
                ],
              ],
            ),
            Positioned.fill(
              child: Opacity(
                opacity: 0.01,
                child: TextField(
                  controller: controller,
                  focusNode: focusNode,
                  keyboardType: TextInputType.number,
                  textInputAction: TextInputAction.done,
                  maxLength: 6,
                  inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                  onSubmitted: (_) {},
                  style: const TextStyle(color: Colors.transparent, fontSize: 1),
                  cursorColor: Colors.transparent,
                  decoration: const InputDecoration(
                    counterText: "",
                    border: InputBorder.none,
                    enabledBorder: InputBorder.none,
                    focusedBorder: InputBorder.none,
                    filled: false,
                    contentPadding: EdgeInsets.zero,
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
