import "package:ofo_ozi/bridge/ofo_bridge.dart";
import "package:ofo_ozi/bridge/web_socket_bridge.dart";

OfoBridge createPlatformBridge({
  String? controlSocketPath,
  String? adminSocketPath,
  Uri? webSocketEndpoint,
}) {
  return WebSocketOfoBridge(endpoint: webSocketEndpoint);
}
