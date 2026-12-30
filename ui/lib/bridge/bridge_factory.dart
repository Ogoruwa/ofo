import "package:ofo_ozi/bridge/bridge_factory_stub.dart"
    if (dart.library.io) "package:ofo_ozi/bridge/bridge_factory_io.dart"
    if (dart.library.js_interop) "package:ofo_ozi/bridge/bridge_factory_web.dart"
    as impl;
import "package:ofo_ozi/bridge/ofo_bridge.dart";

/// Selects the appropriate `OfoBridge` implementation for the active target platform while
/// keeping `dart:io` and `dart:ffi` strictly isolated behind conditional imports.
OfoBridge createPlatformBridge({
  String? controlSocketPath,
  String? adminSocketPath,
  Uri? webSocketEndpoint,
}) {
  return impl.createPlatformBridge(
    controlSocketPath: controlSocketPath,
    adminSocketPath: adminSocketPath,
    webSocketEndpoint: webSocketEndpoint,
  );
}
