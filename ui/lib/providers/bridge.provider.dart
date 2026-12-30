import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/bridge/stub_bridge.dart";
import "package:ofo_ozi/bridge/ofo_bridge.dart";

final ofoBridgeProvider = Provider<OfoBridge>((ref) {
  return StubOfoBridge();
});
