import "package:flutter/material.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

/// Strictly ephemeral, in-memory **Command receipt** describing what was heard or typed,
/// the routed target (`local` or Peer name), and the outcome report body.
///
/// Never persisted to disk, `audit.db`, logs, or telemetry.
class CommandReceipt {
  final String input;
  final String? targetLabel;
  final String message;

  const CommandReceipt({required this.input, this.targetLabel, required this.message});

  /// Whether this receipt reports a send/recognition/target error rather than a normal outcome.
  bool get isError {
    final lower = message.trim().toLowerCase();
    return lower.startsWith("not sent:") ||
        lower.startsWith("speech recognition failed") ||
        lower.startsWith("request failed") ||
        lower.startsWith("no response from target");
  }

  /// Builds a [CommandReceipt] from an ephemeral [VoicePreviewDto], splitting out the
  /// optional `Target: <label>\n<message>` prefix emitted by Rust.
  factory CommandReceipt.fromVoicePreview(VoicePreviewDto preview) {
    final raw = preview.dispatchedMessage;
    const prefix = "Target: ";
    if (raw.startsWith(prefix)) {
      final newlineIdx = raw.indexOf("\n");
      if (newlineIdx > prefix.length) {
        final target = raw.substring(prefix.length, newlineIdx).trim();
        final body = raw.substring(newlineIdx + 1).trim();
        return CommandReceipt(
          input: preview.heardText.trim(),
          targetLabel: target.isEmpty ? null : target,
          message: body,
        );
      }
    }
    return CommandReceipt(input: preview.heardText.trim(), message: raw.trim());
  }
}

/// Ephemeral banner displaying a [CommandReceipt] with a dismiss control.
class CommandReceiptCard extends StatelessWidget {
  final CommandReceipt receipt;
  final VoidCallback onDismiss;

  const CommandReceiptCard({super.key, required this.receipt, required this.onDismiss});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    return AppSurfaceCard(
      key: const Key("voice_preview_banner"),
      borderColor: receipt.isError ? scheme.error : null,
      padding: const EdgeInsets.fromLTRB(12, 8, 4, 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const AppSectionLabel("Command receipt"),
              if (receipt.targetLabel != null) ...[
                const SizedBox(width: 6),
                Icon(Icons.arrow_forward_rounded, size: 13, color: scheme.onSurfaceVariant),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(
                    receipt.targetLabel!,
                    style: theme.textTheme.labelSmall?.copyWith(
                      color: scheme.onSurface,
                      fontWeight: FontWeight.w600,
                    ),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ] else
                const Spacer(),
              IconButton(
                onPressed: onDismiss,
                tooltip: "Dismiss receipt",
                icon: const Icon(Icons.close_rounded, size: 18),
                visualDensity: VisualDensity.compact,
                padding: EdgeInsets.zero,
                constraints: const BoxConstraints(minWidth: 40, minHeight: 40),
              ),
            ],
          ),
          if (receipt.input.isNotEmpty)
            Text(
              receipt.input,
              style: theme.textTheme.bodyMedium?.copyWith(color: scheme.onSurface),
            ),
          if (receipt.message.isNotEmpty)
            Text(
              receipt.message,
              style: theme.textTheme.bodyMedium?.copyWith(
                color: receipt.isError ? scheme.error : scheme.onSurfaceVariant,
              ),
            ),
        ],
      ),
    );
  }
}
