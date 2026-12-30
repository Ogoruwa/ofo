import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/providers/userconfig.provider.dart";

class AppSubtitle extends ConsumerWidget {
  final Widget child;

  /// Optional spacing to include only when the subtitle is visible.
  final Widget? leading;

  const AppSubtitle({super.key, required this.child, this.leading});

  /// Static helper for cases like ListTile.subtitle where a null value is required
  /// to trigger layout adjustments.
  static Widget? of(WidgetRef ref, Widget subtitle) {
    final hide = ref.watch(
      UserConfigProviders.appearance.select((v) => v.value?.removeSubtitles ?? false),
    );
    return hide ? null : subtitle;
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final hide = ref.watch(
      UserConfigProviders.appearance.select((v) => v.value?.removeSubtitles ?? false),
    );

    if (hide) return const SizedBox.shrink();

    if (leading != null) {
      return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [leading!, child],
      );
    }

    return child;
  }
}
