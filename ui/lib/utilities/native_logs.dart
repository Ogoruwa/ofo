import "dart:io";

import "package:path_provider/path_provider.dart";
import "package:share_plus/share_plus.dart";

class NativeLogs {
  /// Fetches the current log buffer from the device.
  /// On Android, this uses 'logcat -d'. On iOS, it returns a message about platform limitations.
  static Future<String> fetchLogs() async {
    try {
      if (Platform.isAndroid) {
        final result = await Process.run("logcat", ["-d", "-v", "time"]);
        return result.stdout.toString();
      } else if (Platform.isIOS) {
        return "Native log access (syslog) is restricted on iOS for privacy. \n"
            "Please use the application's internal diagnostics for debugging.";
      }
      return "Unsupported platform for native logs.";
    } catch (e) {
      return "Failed to fetch native logs: $e";
    }
  }

  /// Exports the logs as a .txt file for sharing.
  static Future<void> exportLogs() async {
    final logs = await fetchLogs();
    final tempDir = await getTemporaryDirectory();
    final file = File("${tempDir.path}/lynkup_system_logs.txt");

    await file.writeAsString(logs);

    await SharePlus.instance.share(
      ShareParams(files: [XFile(file.path)], subject: "Ọfọ System Logs"),
    );
  }
}
