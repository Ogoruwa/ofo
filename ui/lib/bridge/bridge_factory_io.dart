import "dart:io";

import "package:ofo_ozi/bridge/frb_bridge.dart";
import "package:ofo_ozi/bridge/ofo_bridge.dart";
import "package:ofo_ozi/bridge/unix_socket_bridge.dart";

OfoBridge createPlatformBridge({
  String? controlSocketPath,
  String? adminSocketPath,
  Uri? webSocketEndpoint,
}) {
  if (Platform.isLinux || Platform.isMacOS || Platform.isWindows) {
    return UnixSocketOfoBridge(
      controlSocketPath: controlSocketPath,
      adminSocketPath: adminSocketPath,
    );
  }
  return FrbOfoBridge();
}
