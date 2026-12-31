import "package:flutter/material.dart";
import "package:go_router/go_router.dart";

import "package:ofo_ozi/theme/theme.dart";

enum AppTone { neutral, cool, green, amber, crimson }

Color appToneColor(BuildContext context, AppTone tone) {
  final theme = Theme.of(context);
  final scheme = theme.colorScheme;
  return switch (tone) {
    AppTone.neutral => scheme.onSurfaceVariant,
    AppTone.cool => scheme.primary,
    AppTone.green => theme.brightness == Brightness.dark
        ? const Color(0xFF66BB6A)
        : const Color(0xFF1B5E20),
    AppTone.amber => scheme.secondary,
    AppTone.crimson => scheme.error,
  };
}

/// Formats an identifier as first 4 + ellipsis + last 4 (e.g. `c3en…kt5q`).
/// Identifiers of 9 characters or fewer are returned unchanged.
String formatShortId(String id) {
  if (id.length <= 9) return id;
  return "${id.substring(0, 4)}\u2026${id.substring(id.length - 4)}";
}

/// Renders a full peer/node ID on a single line when it fits, or splits it cleanly
/// in half across two lines when it does not — with no invisible characters.
class AppPeerIdText extends StatelessWidget {
  final String id;
  final TextStyle? style;
  final TextAlign textAlign;
  final CrossAxisAlignment crossAxisAlignment;

  const AppPeerIdText(
    this.id, {
    super.key,
    this.style,
    this.textAlign = TextAlign.start,
    this.crossAxisAlignment = CrossAxisAlignment.start,
  });

  @override
  Widget build(BuildContext context) {
    final base = (style ?? DefaultTextStyle.of(context).style).copyWith(
      fontFamily: appMonoFontFamily,
      fontFeatures: AppThemeTextStyles.tabular,
    );
    if (id.length < 24 || id.contains(RegExp(r"\s"))) {
      return Text(id, textAlign: textAlign, style: base);
    }
    final scaler = MediaQuery.textScalerOf(context);
    final dir = Directionality.of(context);
    return LayoutBuilder(
      builder: (context, constraints) {
        final maxWidth = constraints.maxWidth;
        if (maxWidth.isFinite) {
          final painter = TextPainter(
            text: TextSpan(text: id, style: base),
            textDirection: dir,
            textScaler: scaler,
            maxLines: 1,
          )..layout();
          final fits = painter.width <= maxWidth;
          painter.dispose();
          if (fits) {
            return Text(id, textAlign: textAlign, maxLines: 1, style: base);
          }
          final mid = id.length ~/ 2;
          return Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: crossAxisAlignment,
            children: [
              Text(id.substring(0, mid), textAlign: textAlign, style: base),
              Text(id.substring(mid), textAlign: textAlign, style: base),
            ],
          );
        }
        return Text(id, textAlign: textAlign, style: base);
      },
    );
  }
}

class AppMonoText extends StatelessWidget {
  final String text;
  final TextStyle? style;
  final int? maxLines;
  final TextOverflow? overflow;
  final TextAlign? textAlign;

  const AppMonoText(
    this.text, {
    super.key,
    this.style,
    this.maxLines,
    this.overflow,
    this.textAlign,
  });

  @override
  Widget build(BuildContext context) {
    final base = style ?? DefaultTextStyle.of(context).style;
    return Text(
      text,
      maxLines: maxLines,
      overflow: overflow,
      textAlign: textAlign,
      style: base.copyWith(fontFamily: appMonoFontFamily, fontFeatures: AppThemeTextStyles.tabular),
    );
  }
}

class AppTabularText extends StatelessWidget {
  final String text;
  final TextStyle? style;
  final int? maxLines;
  final TextOverflow? overflow;
  final TextAlign? textAlign;

  const AppTabularText(
    this.text, {
    super.key,
    this.style,
    this.maxLines,
    this.overflow,
    this.textAlign,
  });

  @override
  Widget build(BuildContext context) {
    final base = style ?? DefaultTextStyle.of(context).style;
    return Text(
      text,
      maxLines: maxLines,
      overflow: overflow,
      textAlign: textAlign,
      style: base.copyWith(fontFeatures: AppThemeTextStyles.tabular),
    );
  }
}

class AppSurfaceCard extends StatelessWidget {
  final Widget child;
  final VoidCallback? onTap;
  final EdgeInsetsGeometry padding;
  final Color? color;
  final Color? borderColor;
  final BorderRadius? borderRadius;
  final String? semanticLabel;

  const AppSurfaceCard({
    super.key,
    required this.child,
    this.onTap,
    this.padding = const EdgeInsets.all(AppThemeSpacing.md),
    this.color,
    this.borderColor,
    this.borderRadius,
    this.semanticLabel,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final cardShape = Theme.of(context).cardTheme.shape;
    final radius =
        borderRadius ??
        (cardShape is RoundedRectangleBorder
            ? cardShape.borderRadius.resolve(Directionality.of(context))
            : const BorderRadius.all(Radius.circular(14)));
    final content = Padding(padding: padding, child: child);
    final shape = RoundedRectangleBorder(
      borderRadius: radius,
      side: BorderSide(color: borderColor ?? scheme.outlineVariant),
    );

    return Semantics(
      button: onTap != null,
      label: semanticLabel,
      child: Material(
        color: color ?? scheme.surface,
        surfaceTintColor: Colors.transparent,
        elevation: 0,
        shape: shape,
        clipBehavior: Clip.antiAlias,
        child: onTap == null
            ? content
            : InkWell(onTap: onTap, borderRadius: radius, child: content),
      ),
    );
  }
}

class AppStatusPill extends StatelessWidget {
  final String label;
  final AppTone tone;
  final IconData? icon;

  const AppStatusPill({super.key, required this.label, this.tone = AppTone.neutral, this.icon});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final color = appToneColor(context, tone);

    return Container(
      padding: const EdgeInsets.symmetric(horizontal: AppThemeSpacing.xs, vertical: 4),
      decoration: BoxDecoration(
        color: color.withValues(alpha: 0.12),
        borderRadius: const BorderRadius.all(Radius.circular(10)),
        border: Border.all(color: color.withValues(alpha: 0.35)),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (icon != null) ...[Icon(icon, size: 13, color: color), const SizedBox(width: 5)],
          Text(
            label,
            style: theme.textTheme.labelSmall?.copyWith(color: color, fontWeight: FontWeight.w600),
          ),
        ],
      ),
    );
  }
}

class AppHeaderAction extends StatelessWidget {
  final String label;
  final IconData icon;
  final VoidCallback? onTap;
  final AppTone tone;
  final Key? actionKey;

  const AppHeaderAction({
    super.key,
    required this.label,
    required this.icon,
    required this.onTap,
    this.tone = AppTone.neutral,
    this.actionKey,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final color = tone == AppTone.crimson ? scheme.error : scheme.onSurface;
    final border = tone == AppTone.crimson
        ? scheme.error.withValues(alpha: 0.7)
        : scheme.outlineVariant;
    final background = tone == AppTone.crimson
        ? scheme.error.withValues(alpha: 0.14)
        : scheme.surface;

    return Semantics(
      button: true,
      label: label,
      child: Tooltip(
        message: label,
        child: Material(
          key: actionKey,
          color: background,
          surfaceTintColor: Colors.transparent,
          shape: RoundedRectangleBorder(
            borderRadius: const BorderRadius.all(Radius.circular(10)),
            side: BorderSide(color: border),
          ),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: onTap,
            child: ConstrainedBox(
              constraints: const BoxConstraints(minHeight: 40),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(icon, size: 18, color: color),
                    const SizedBox(width: 6),
                    Text(
                      label,
                      style: theme.textTheme.labelMedium?.copyWith(
                        color: color,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class AppSectionLabel extends StatelessWidget {
  final String label;

  const AppSectionLabel(this.label, {super.key});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Text(
      label,
      style: theme.textTheme.labelSmall?.copyWith(
        color: theme.colorScheme.onSurfaceVariant,
        letterSpacing: 1.0,
        fontWeight: FontWeight.w600,
      ),
    );
  }
}

class AppPageScaffold extends StatelessWidget {
  final String title;
  final Widget body;
  final List<Widget>? actions;
  final EdgeInsetsGeometry padding;
  final Widget? leading;
  final bool constrainWidth;
  final bool showAppBar;
  final Widget? floatingActionButton;
  final FloatingActionButtonLocation? floatingActionButtonLocation;
  final Widget? overlay;

  const AppPageScaffold({
    super.key,
    required this.title,
    required this.body,
    this.actions,
    this.padding = const EdgeInsets.fromLTRB(20, 8, 20, 20),
    this.leading,
    this.constrainWidth = true,
    this.showAppBar = true,
    this.floatingActionButton,
    this.floatingActionButtonLocation,
    this.overlay,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final content = Padding(padding: padding, child: body);
    final safeBody = SafeArea(
      child: constrainWidth
          ? Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 760),
                child: content,
              ),
            )
          : content,
    );

    return Scaffold(
      appBar: showAppBar
          ? AppBar(
              leading:
                  leading ??
                  IconButton(
                    icon: const Icon(Icons.arrow_back_rounded),
                    tooltip: "Back",
                    onPressed: () => context.pop(),
                  ),
              title: Text(title),
              actions: actions,
            )
          : null,
      floatingActionButton: floatingActionButton,
      floatingActionButtonLocation: floatingActionButtonLocation,
      body: overlay == null ? safeBody : Stack(children: [safeBody, overlay!]),
      backgroundColor: scheme.surfaceContainerLowest,
    );
  }
}

class AppSheetFrame extends StatelessWidget {
  final String title;
  final String? description;
  final Widget child;
  final Widget? footer;
  final Widget? trailing;
  final bool destructive;

  const AppSheetFrame({
    super.key,
    required this.title,
    this.description,
    required this.child,
    this.footer,
    this.trailing,
    this.destructive = false,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final frameColor = destructive ? scheme.error : scheme.outlineVariant;
    final titleColor = destructive ? scheme.error : scheme.onSurface;

    return Padding(
      padding: const EdgeInsets.fromLTRB(20, 0, 20, 24),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 560),
          child: Container(
            padding: const EdgeInsets.all(AppThemeSpacing.lg),
            decoration: BoxDecoration(
              color: scheme.surface,
              borderRadius: const BorderRadius.all(Radius.circular(14)),
              border: Border.all(color: frameColor, width: destructive ? 1.5 : 1),
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  children: [
                    if (destructive) ...[
                      Icon(Icons.stop_circle_outlined, color: scheme.error, size: 20),
                      const SizedBox(width: AppThemeSpacing.xs),
                    ],
                    Expanded(
                      child: Text(
                        title,
                        style: theme.textTheme.titleMedium?.copyWith(
                          color: titleColor,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                    ?trailing,
                  ],
                ),
                if (description != null) ...[
                  const SizedBox(height: 6),
                  Text(
                    description!,
                    style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                ],
                const SizedBox(height: AppThemeSpacing.md),
                Flexible(child: SingleChildScrollView(child: child)),
                if (footer != null) ...[const SizedBox(height: AppThemeSpacing.md), footer!],
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class AppButtonStyles {
  static ButtonStyle destructive(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return OutlinedButton.styleFrom(
      foregroundColor: scheme.error,
      side: BorderSide(color: scheme.error),
      backgroundColor: scheme.error.withValues(alpha: 0.12),
    );
  }

  static ButtonStyle destructiveFilled(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return ElevatedButton.styleFrom(
      backgroundColor: scheme.error,
      foregroundColor: scheme.onError,
      elevation: 0,
    );
  }
}

Future<T?> showOfoOziBottomSheet<T>({
  required BuildContext context,
  required WidgetBuilder builder,
  bool isScrollControlled = false,
  bool isDismissible = true,
}) {
  final scheme = Theme.of(context).colorScheme;
  return showModalBottomSheet<T>(
    context: context,
    useSafeArea: true,
    isScrollControlled: isScrollControlled,
    isDismissible: isDismissible,
    enableDrag: isDismissible,
    backgroundColor: scheme.surface,
    barrierColor: scheme.scrim,
    elevation: 0,
    showDragHandle: true,
    builder: builder,
  );
}

/// Shows a single-line text input dialog whose [TextEditingController] is owned by the dialog's
/// own [State] so it is disposed only after the exit animation unmounts the `TextField`
/// (avoiding `_dependents.isEmpty` assertion errors).
Future<String?> showOfoTextPromptDialog({
  required BuildContext context,
  required String title,
  required String labelText,
  String? hintText,
  String initialValue = "",
  String confirmLabel = "Save",
}) {
  return showDialog<String>(
    context: context,
    builder: (_) => _OfoTextPromptDialog(
      title: title,
      labelText: labelText,
      hintText: hintText,
      initialValue: initialValue,
      confirmLabel: confirmLabel,
    ),
  );
}

class _OfoTextPromptDialog extends StatefulWidget {
  final String title;
  final String labelText;
  final String? hintText;
  final String initialValue;
  final String confirmLabel;

  const _OfoTextPromptDialog({
    required this.title,
    required this.labelText,
    this.hintText,
    required this.initialValue,
    required this.confirmLabel,
  });

  @override
  State<_OfoTextPromptDialog> createState() => _OfoTextPromptDialogState();
}

class _OfoTextPromptDialogState extends State<_OfoTextPromptDialog> {
  late final TextEditingController _controller = TextEditingController(text: widget.initialValue);

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _submit() {
    Navigator.of(context).pop(_controller.text.trim());
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text(widget.title),
      content: TextField(
        controller: _controller,
        autofocus: true,
        textInputAction: TextInputAction.done,
        decoration: InputDecoration(
          labelText: widget.labelText,
          hintText: widget.hintText,
          border: const OutlineInputBorder(),
        ),
        onSubmitted: (_) => _submit(),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text("Cancel")),
        FilledButton(onPressed: _submit, child: Text(widget.confirmLabel)),
      ],
    );
  }
}
