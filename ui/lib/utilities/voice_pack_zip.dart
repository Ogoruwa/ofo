import "dart:io";
import "dart:isolate";

import "package:archive/archive_io.dart";

/// Extracts `ofo-voice-pack.zip` by streaming from disk on a background isolate
/// so large voice packs (~168 MB+) do not spike Dart heap memory or block the UI.
///
/// Strictly rejects path traversal (`..`, absolute paths, backslashes, null
/// bytes) and any entry escaping `destinationDir` before writing files.
///
/// Note: extracted model files are **untrusted** until verified by Rust's
/// `configureVoiceModels` / `verify_model_dir` against the compiled-in BLAKE3
/// manifest (`DEFAULT_MODELS`).
Future<int> extractVoicePackZip({required File zipFile, required Directory destinationDir}) {
  final zipPath = zipFile.absolute.path;
  final destRoot = destinationDir.absolute.path;
  return Isolate.run(() => _extractStreaming(zipPath, destRoot));
}

Future<int> _extractStreaming(String zipPath, String destRoot) async {
  final destDir = Directory(destRoot);
  await destDir.create(recursive: true);
  final destPrefix = destRoot.endsWith(Platform.pathSeparator)
      ? destRoot
      : "$destRoot${Platform.pathSeparator}";

  final input = InputFileStream(zipPath);
  var extractedCount = 0;
  try {
    final archive = ZipDecoder().decodeStream(input, verify: true);
    for (final entry in archive) {
      if (!entry.isFile) continue;

      final name = entry.name;
      _validateArchivePath(name);

      final outFile = File("$destPrefix$name");
      final resolvedParent = outFile.parent.absolute.path;
      if (resolvedParent != destRoot && !resolvedParent.startsWith(destPrefix)) {
        throw FormatException("Refusing ZIP entry escaping destination: $name");
      }

      await outFile.parent.create(recursive: true);
      final output = OutputFileStream(outFile.path);
      try {
        entry.writeContent(output);
      } finally {
        await output.close();
      }
      extractedCount += 1;
    }
  } finally {
    await input.close();
  }

  return extractedCount;
}

void _validateArchivePath(String name) {
  if (name.isEmpty ||
      name.startsWith("/") ||
      name.startsWith("\\") ||
      name.contains("\\") ||
      name.contains("\u0000")) {
    throw FormatException("Refusing unsafe ZIP entry path: $name");
  }
  final segments = name.split("/");
  if (segments.any((s) => s.isEmpty || s == "." || s == "..")) {
    throw FormatException("Refusing unsafe ZIP entry path: $name");
  }
}
