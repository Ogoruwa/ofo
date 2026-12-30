import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

enum AuthorityTab { policies, capabilities }

enum CapabilitySort { alpha, tier }

class PolicyItem {
  final GrantEntryDto entry;
  final String label;
  final bool requiresOtp;

  const PolicyItem({required this.entry, this.label = "", required this.requiresOtp});
}

String shortAuthorityId(String id) => formatShortId(id);

AppTone authorityGrantTone(String grant) => switch (grant) {
  "run" => AppTone.cool,
  "confirm" => AppTone.amber,
  "verify" => AppTone.amber,
  _ => AppTone.crimson,
};

AppTone authorityTierTone(int tier) => switch (tier) {
  0 || 1 => AppTone.neutral,
  2 => AppTone.amber,
  _ => AppTone.crimson,
};
