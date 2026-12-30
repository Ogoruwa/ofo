import "package:flutter_test/flutter_test.dart";
import "package:ofo_ozi/bridge/unix_socket_bridge.dart";

void main() {
  test("env overrides take precedence over platform defaults", () {
    final paths = UnixSocketOfoBridge.resolveSocketPathsForEnv(
      isMacOS: false,
      isWindows: false,
      env: const {
        "OFO_CONTROL_SOCKET": "/tmp/custom-control.sock",
        "OFO_ADMIN_SOCKET": "/tmp/custom-admin.sock",
        "XDG_RUNTIME_DIR": "/run/user/1000",
        "HOME": "/home/alice",
      },
    );
    expect(paths.control, "/tmp/custom-control.sock");
    expect(paths.admin, "/tmp/custom-admin.sock");
  });

  test("linux resolves XDG_RUNTIME_DIR, XDG_DATA_HOME/ofo/run, and HOME/.local/share/ofo/run", () {
    final withRuntime = UnixSocketOfoBridge.resolveSocketPathsForEnv(
      isMacOS: false,
      isWindows: false,
      env: const {
        "XDG_RUNTIME_DIR": "/run/user/1000",
        "XDG_DATA_HOME": "/data",
        "HOME": "/home/alice",
      },
    );
    expect(withRuntime.control, "/run/user/1000/ofo/control.sock");
    expect(withRuntime.admin, "/run/user/1000/ofo/admin.sock");

    final withDataHome = UnixSocketOfoBridge.resolveSocketPathsForEnv(
      isMacOS: false,
      isWindows: false,
      env: const {"XDG_DATA_HOME": "/data", "HOME": "/home/alice"},
    );
    expect(withDataHome.control, "/data/ofo/run/control.sock");
    expect(withDataHome.admin, "/data/ofo/run/admin.sock");

    final homeOnly = UnixSocketOfoBridge.resolveSocketPathsForEnv(
      isMacOS: false,
      isWindows: false,
      env: const {"HOME": "/home/alice"},
    );
    expect(homeOnly.control, "/home/alice/.local/share/ofo/run/control.sock");
    expect(homeOnly.admin, "/home/alice/.local/share/ofo/run/admin.sock");
  });

  test(
    "macOS resolves Library/Application Support/ofo/run and Windows throws UnsupportedError",
    () {
      final macPaths = UnixSocketOfoBridge.resolveSocketPathsForEnv(
        isMacOS: true,
        isWindows: false,
        env: const {"HOME": "/Users/alice"},
      );
      expect(macPaths.control, "/Users/alice/Library/Application Support/ofo/run/control.sock");
      expect(macPaths.admin, "/Users/alice/Library/Application Support/ofo/run/admin.sock");

      expect(
        () => UnixSocketOfoBridge.resolveSocketPathsForEnv(
          isMacOS: false,
          isWindows: true,
          env: const {"HOME": "/Users/alice"},
        ),
        throwsA(isA<UnsupportedError>()),
      );
    },
  );

  test("rejects socket path exceeding OS byte limit", () {
    final longPath = "/tmp/${"a" * 120}.sock";
    expect(
      () => UnixSocketOfoBridge.checkUnixSocketPathLen(longPath, 107),
      throwsA(isA<StateError>()),
    );
  });
}
