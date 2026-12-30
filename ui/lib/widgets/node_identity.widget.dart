import "package:flutter/material.dart";

import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

/// Shared compact identity display for any Ọfọ node (this device or a peer).
///
/// Displays the saved name (when present), code name, and short ID only — never
/// the full node ID, which is reserved for the peer detail screen.
class NodeIdentityWidget extends StatelessWidget {
  final String shortId;
  final String codeName;
  final String? savedName;
  final Key? shortIdKey;
  final TextStyle? titleStyle;
  final TextStyle? subtitleStyle;
  final bool compact;

  const NodeIdentityWidget({
    super.key,
    required this.shortId,
    required this.codeName,
    this.savedName,
    this.shortIdKey,
    this.titleStyle,
    this.subtitleStyle,
    this.compact = false,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    final name = savedName?.trim() ?? "";
    final code = codeName.trim();
    final id = shortId.trim();

    final primary = name.isNotEmpty ? name : (code.isNotEmpty ? code : id);
    final showCodeInSubtitle = code.isNotEmpty && code != primary;
    final showIdInSubtitle = id.isNotEmpty && (id != primary || !compact);

    final effectiveTitleStyle =
        titleStyle ??
        (compact
            ? theme.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w600)
            : theme.textTheme.titleMedium?.copyWith(
                fontSize: 18,
                fontWeight: FontWeight.w600,
                color: scheme.onSurface,
              ));
    final effectiveSubtitleStyle =
        subtitleStyle ?? theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant);

    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(primary, maxLines: 1, overflow: TextOverflow.ellipsis, style: effectiveTitleStyle),
        if (showIdInSubtitle || showCodeInSubtitle) ...[
          SizedBox(height: compact ? 2 : AppThemeSpacing.xxs),
          Wrap(
            spacing: 6,
            runSpacing: 2,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              if (showIdInSubtitle)
                AppMonoText(
                  id,
                  key: shortIdKey,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: effectiveSubtitleStyle,
                ),
              if (showIdInSubtitle && showCodeInSubtitle) Text("·", style: effectiveSubtitleStyle),
              if (showCodeInSubtitle)
                Text(
                  code,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: effectiveSubtitleStyle,
                ),
            ],
          ),
        ],
      ],
    );
  }
}
