import "package:flutter/material.dart";
import "package:flutter/services.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:flutter_test/flutter_test.dart";

import "package:ofo_ozi/bridge/stub_bridge.dart";
import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/providers/voice.provider.dart";
import "package:ofo_ozi/routes/home.route.dart";
import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";
import "package:ofo_ozi/widgets/home.widget.dart";

NodeStatusDto _status({
  bool running = true,
  String mode = "dual",
  String? visibility = "lan",
  bool killed = false,
  bool controllerRole = true,
  bool targetRole = true,
  String? listenAddr = "0.0.0.0:47650",
  bool modelsConfigured = true,
}) {
  return NodeStatusDto(
    running: running,
    mode: mode,
    nodeId: "node-7C4E-91A2",
    displayId: "OF-7C4E-91A2",
    nodeIdHex: "9f3a4c12d05c883a2b81e7047c4e91a23b09f44d8e110c70a5d2619e19f0228b",
    shortNodeId: "7C4E-91A2",
    nodeIdPhrase: "Ada Nne Ofo Udo",
    visibility: visibility,
    killed: killed,
    peerCount: 3,
    controllerRole: controllerRole,
    targetRole: targetRole,
    listenAddr: listenAddr,
    activeProfileId: "local-default",
    activeProfileName: "Default",
    activeTargetNodeId: null,
    localUnlocked: false,
    localUnlockRemainingMs: BigInt.zero,
    voiceEnrolled: false,
    modelsConfigured: modelsConfigured,
    version: "0.1.0",
    platform: "test",
  );
}

Widget _homeApp(StubOfoBridge bridge, {Widget home = const HomeRoute()}) {
  return ProviderScope(
    overrides: [ofoBridgeProvider.overrideWithValue(bridge)],
    child: MaterialApp(
      theme: AppTheme.buildTheme(appDarkColorScheme),
      darkTheme: AppTheme.buildTheme(appDarkColorScheme),
      themeMode: ThemeMode.dark,
      debugShowCheckedModeBanner: false,
      home: home,
    ),
  );
}

Future<ProviderContainer> _pumpHome(WidgetTester tester, StubOfoBridge bridge) async {
  final container = ProviderContainer(overrides: [ofoBridgeProvider.overrideWithValue(bridge)]);
  addTearDown(container.dispose);
  await tester.pumpWidget(
    UncontrolledProviderScope(
      container: container,
      child: MaterialApp(
        theme: AppTheme.buildTheme(appDarkColorScheme),
        darkTheme: AppTheme.buildTheme(appDarkColorScheme),
        themeMode: ThemeMode.dark,
        debugShowCheckedModeBanner: false,
        home: const HomeRoute(),
      ),
    ),
  );
  await tester.pumpAndSettle();
  return container;
}

void main() {
  setUp(() {
    final binding = TestWidgetsFlutterBinding.ensureInitialized();
    binding.platformDispatcher.views.first.physicalSize = const Size(430, 900);
    binding.platformDispatcher.views.first.devicePixelRatio = 1.0;
  });

  tearDown(() {
    final binding = TestWidgetsFlutterBinding.ensureInitialized();
    binding.platformDispatcher.views.first.resetPhysicalSize();
    binding.platformDispatcher.views.first.resetDevicePixelRatio();
    binding.platformDispatcher.clearTextScaleFactorTestValue();
  });

  testWidgets("home renders icon-only header, node status, and content-sized 2x2 grid", (
    tester,
  ) async {
    final bridge = StubOfoBridge.dual();
    addTearDown(bridge.dispose);
    final semantics = tester.ensureSemantics();

    await tester.pumpWidget(_homeApp(bridge));
    await tester.pumpAndSettle();

    // Header: centred wordmark, 48dp icon-only profile/settings actions.
    final profile = find.byKey(const Key("home_profiles_button"));
    final settings = find.byKey(const Key("home_settings_button"));
    expect(profile, findsOneWidget);
    expect(settings, findsOneWidget);
    expect(tester.getSize(profile), const Size(48, 48));
    expect(tester.getSize(settings), const Size(48, 48));
    expect(find.byTooltip("Profiles"), findsOneWidget);
    expect(find.byTooltip("Settings"), findsOneWidget);
    expect(find.bySemanticsLabel("Open profiles"), findsOneWidget);
    expect(find.bySemanticsLabel("Open settings"), findsOneWidget);
    expect(find.text("Profiles"), findsNothing);
    expect(find.text("Settings"), findsNothing);

    // Node status: device name, mono node id, status line with dot, quiet role.
    expect(find.text("Ada Nne Ofo Udo"), findsOneWidget);
    expect(find.text("OF-7\u202691A2"), findsOneWidget);
    final identifier = tester.widget<Text>(find.text("OF-7\u202691A2"));
    expect(identifier.style?.fontFamily, appMonoFontFamily);
    expect(find.text("Online, visible on LAN"), findsOneWidget);
    expect(find.text("Dual node"), findsOneWidget);
    expect(find.byType(AppStatusPill), findsNothing);

    // Cards: titles/subtexts, 2x2 placement, no arrows, no truncation.
    expect(find.text("Quick Actions"), findsOneWidget);
    expect(find.text("Peers"), findsOneWidget);
    expect(find.text("Authority"), findsOneWidget);
    expect(find.text("Audit Ledger"), findsOneWidget);
    expect(find.text("Run your presets"), findsOneWidget);
    expect(find.text("No paired Peers"), findsOneWidget);
    expect(find.text("Manage target permissions"), findsOneWidget);
    expect(find.text("See command history"), findsOneWidget);
    expect(find.byIcon(Icons.arrow_forward_rounded), findsNothing);

    final quick = find.byKey(const Key("home_nav_card_quick_actions"));
    final peers = find.byKey(const Key("home_nav_card_peers"));
    final authority = find.byKey(const Key("home_nav_card_authority"));
    final audit = find.byKey(const Key("home_nav_card_audit"));
    expect(tester.getTopLeft(quick).dx, lessThan(tester.getTopLeft(peers).dx));
    expect(tester.getTopLeft(authority).dx, lessThan(tester.getTopLeft(audit).dx));
    expect(tester.getTopLeft(quick).dy, lessThan(tester.getTopLeft(authority).dy));
    expect(tester.getTopLeft(peers).dy, lessThan(tester.getTopLeft(audit).dy));

    final title = tester.widget<Text>(find.text("Quick Actions"));
    expect(title.style?.fontSize, 20);
    expect(title.style?.fontWeight, FontWeight.w600);
    expect(title.maxLines, isNull);
    expect(title.overflow, isNull);
    final subtext = tester.widget<Text>(find.text("Run your presets"));
    expect(subtext.style?.fontSize, 15);
    expect(subtext.maxLines, isNull);
    expect(subtext.overflow, isNull);
    semantics.dispose();
  });

  testWidgets("voice dock: centered 96dp speak button, type moon, labels, cancel and Halt", (
    tester,
  ) async {
    final bridge = StubOfoBridge.dual();
    addTearDown(bridge.dispose);

    await tester.pumpWidget(_homeApp(bridge));
    await tester.pumpAndSettle();

    final trigger = find.byKey(const Key("voice_trigger_button"));
    final toggle = find.byKey(const Key("text_fallback_toggle"));
    expect(trigger, findsOneWidget);
    expect(toggle, findsOneWidget);
    expect(tester.getSize(trigger), const Size(96, 96));
    expect(tester.getCenter(trigger).dx, closeTo(215, 1.0));
    expect(tester.getSize(toggle), const Size(48, 48));
    expect(tester.getCenter(toggle).dx, greaterThan(tester.getCenter(trigger).dx));
    expect(tester.getCenter(toggle).dy, greaterThan(tester.getCenter(trigger).dy));
    expect(find.byKey(const Key("voice_state_label")), findsOneWidget);
    expect(find.text("Tap to speak"), findsOneWidget);
    expect(find.byKey(const Key("home_halt_button")), findsNothing);

    await tester.tap(toggle);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 250));
    expect(find.byKey(const Key("typed_command_field")), findsOneWidget);
    expect(find.byKey(const Key("home_command_composer")), findsOneWidget);
    expect(find.byKey(const Key("command_bar_scrim")), findsOneWidget);
    // Floating speak trigger is replaced by the docked composer while typing.
    expect(find.byKey(const Key("voice_trigger_button")), findsNothing);

    await tester.enterText(find.byKey(const Key("typed_command_field")), "mute audio");
    await tester.tap(find.byKey(const Key("typed_command_send")));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 250));
    expect(bridge.lastTextCommand, "mute audio");
    expect(find.byKey(const Key("home_command_composer")), findsNothing);
    expect(tester.getCenter(trigger).dx, closeTo(215, 1.0));

    await tester.tap(trigger);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));
    expect(find.text("Listening"), findsOneWidget);
    expect(find.byKey(const Key("voice_cancel_button")), findsOneWidget);
    expect(find.byKey(const Key("home_halt_button")), findsNothing);

    await tester.tap(find.byKey(const Key("voice_cancel_button")));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));
    expect(bridge.voiceCancelCount, 1);
    expect(find.text("Tap to speak"), findsOneWidget);
    expect(find.byKey(const Key("voice_cancel_button")), findsNothing);
    expect(find.byType(AlertDialog), findsNothing);
    expect(find.byType(BottomSheet), findsNothing);
    await tester.pump(const Duration(seconds: 4));
  });

  testWidgets("ephemeral Command receipt appears above the speak button", (
    tester,
  ) async {
    final bridge = StubOfoBridge.dual();
    addTearDown(bridge.dispose);

    await tester.pumpWidget(_homeApp(bridge));
    await tester.pumpAndSettle();

    bridge.emitPreview(
      const VoicePreviewDto(
        surfaceId: "home",
        heardText: "mute audio",
        dispatchedMessage: "Muting audio",
        otpRequired: false,
      ),
    );
    await tester.pump();

    final preview = find.byKey(const Key("voice_preview_banner"));
    final trigger = find.byKey(const Key("voice_trigger_button"));
    expect(preview, findsOneWidget);
    expect(find.text("Command receipt"), findsOneWidget);
    expect(find.text("mute audio"), findsOneWidget);
    expect(find.text("Muting audio"), findsOneWidget);
    expect(tester.getBottomLeft(preview).dy, lessThanOrEqualTo(tester.getTopLeft(trigger).dy));

    await tester.tap(find.byTooltip("Dismiss receipt"));
    await tester.pump();
    expect(find.byKey(const Key("voice_preview_banner")), findsNothing);
  });

  testWidgets("voice states are labelled and missing mic/daemon offer an explicit fix", (
    tester,
  ) async {
    final bridge = StubOfoBridge.dual();
    addTearDown(bridge.dispose);
    final container = await _pumpHome(tester, bridge);

    container.read(voiceStateProvider.notifier).set(VoiceCaptureState.listeningEnded);
    await tester.pump();
    expect(find.text("Processing"), findsOneWidget);

    container.read(voiceStateProvider.notifier).set(VoiceCaptureState.awaitingConfirmation);
    await tester.pump();
    expect(find.text("Awaiting confirmation"), findsOneWidget);

    container
        .read(voiceStateProvider.notifier)
        .setIssue(
          const VoiceIssue(
            kind: VoiceIssueKind.microphone,
            message: "Microphone access is needed. Allow it in Settings, or type instead.",
          ),
        );
    container.read(voiceStateProvider.notifier).set(VoiceCaptureState.unavailable);
    await tester.pump();
    expect(find.text("Microphone needed"), findsOneWidget);
    expect(find.byKey(const Key("voice_issue_card")), findsOneWidget);
    expect(find.text("Open settings"), findsOneWidget);
    expect(find.text("Type instead"), findsOneWidget);

    // Type instead opens the command field and clears the issue.
    await tester.tap(find.byKey(const Key("voice_issue_secondary")));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 250));
    expect(find.byKey(const Key("typed_command_field")), findsOneWidget);
    expect(find.byKey(const Key("voice_issue_card")), findsNothing);

    // Daemon-disconnected is derived from NodeStatusDto.running == false.
    container.read(nodeStatusProvider.notifier).set(_status(running: false));
    container.read(voiceStateProvider.notifier).clear();
    await tester.pump();
    expect(find.text("Ọfọ isn't running on this device"), findsWidgets);
    expect(find.byKey(const Key("voice_issue_primary")), findsOneWidget);
  });

  testWidgets("listening timeout resets to idle with a notice and never flashes Processing", (
    tester,
  ) async {
    final bridge = StubOfoBridge.dual();
    addTearDown(bridge.dispose);
    final container = await _pumpHome(tester, bridge);

    final seen = <VoiceCaptureState>[];
    final sub = container.listen<VoiceCaptureState>(
      voiceStateProvider.select((s) => s.capture),
      (_, next) => seen.add(next),
    );
    addTearDown(sub.close);

    bridge.emitVoiceEvent(const VoicePublicEventDto(kind: "mic_active", active: true));
    bridge.emitVoiceEvent(const VoicePublicEventDto(kind: "listening_started"));
    await tester.pump();
    expect(find.text("Listening"), findsOneWidget);

    // Mirror the exact event order emitted by Rust `VoiceController::check_timeout()`.
    bridge.emitVoiceEvent(const VoicePublicEventDto(kind: "timed_out", succeeded: false));
    bridge.emitVoiceEvent(const VoicePublicEventDto(kind: "completed", succeeded: false));
    bridge.emitVoiceEvent(const VoicePublicEventDto(kind: "mic_active", active: false));
    await tester.pump();

    expect(seen, isNot(contains(VoiceCaptureState.listeningEnded)));
    expect(find.text("Tap to speak"), findsOneWidget);
    expect(
      find.text("Listening timed out after 30 seconds. Tap to try again."),
      findsOneWidget,
    );
    expect(find.text("Microphone needed"), findsNothing);
    await tester.pump(const Duration(milliseconds: 50));
    container.dispose();
  });

  testWidgets("CaptureTimedOut from voiceStop shows timeout notice instead of mic permission", (
    tester,
  ) async {
    final bridge = _TimeoutStopBridge();
    addTearDown(bridge.dispose);
    final container = await _pumpHome(tester, bridge);

    container.read(voiceStateProvider.notifier).set(VoiceCaptureState.listening);
    await tester.pump();

    await container.read(voiceStateProvider.notifier).toggleTapCapture();
    await tester.pump();

    expect(find.text("Tap to speak"), findsOneWidget);
    expect(
      find.text("Listening timed out after 30 seconds. Tap to try again."),
      findsOneWidget,
    );
    expect(find.text("Microphone needed"), findsNothing);
    await tester.pump(const Duration(milliseconds: 50));
    container.dispose();
  });

  testWidgets("node status distinguishes hidden, offline, and daemon-disconnected", (tester) async {
    final bridge = StubOfoBridge.dual();
    addTearDown(bridge.dispose);
    final container = await _pumpHome(tester, bridge);

    container.read(nodeStatusProvider.notifier).set(_status(visibility: "hidden"));
    await tester.pump();
    expect(find.text("Online, hidden"), findsOneWidget);

    container.read(nodeStatusProvider.notifier).set(_status(listenAddr: null));
    await tester.pump();
    expect(find.text("Offline"), findsOneWidget);

    container.read(nodeStatusProvider.notifier).set(_status(running: false));
    await tester.pump();
    expect(find.text("Disconnected"), findsWidgets);
  });

  testWidgets("NodeStatusCard reflects LAN and Bluetooth discovery states", (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        theme: AppTheme.buildTheme(appDarkColorScheme),
        home: Scaffold(
          body: NodeStatusCard(
            nodeStatus: _status(visibility: "discoverable", listenAddr: "0.0.0.0:47650"),
            disconnected: false,
            bleDiscoveryActive: true,
            onCopyId: () {},
          ),
        ),
      ),
    );
    expect(find.text("Online · LAN & Bluetooth discovery"), findsOneWidget);

    await tester.pumpWidget(
      MaterialApp(
        theme: AppTheme.buildTheme(appDarkColorScheme),
        home: Scaffold(
          body: NodeStatusCard(
            nodeStatus: _status(
              mode: "controller",
              controllerRole: true,
              targetRole: false,
              visibility: "discoverable",
              listenAddr: null,
            ),
            disconnected: false,
            bleDiscoveryActive: true,
            onCopyId: () {},
          ),
        ),
      ),
    );
    expect(find.text("Online · Bluetooth discovery"), findsOneWidget);
  });

  testWidgets("long-press copies the node ID and confirms", (tester) async {
    final bridge = StubOfoBridge.dual();
    addTearDown(bridge.dispose);
    String? copied;
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == "Clipboard.setData") {
          copied = (call.arguments as Map)["text"] as String?;
        }
        return null;
      },
    );
    addTearDown(() {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      );
    });

    await tester.pumpWidget(_homeApp(bridge));
    await tester.pumpAndSettle();
    await tester.longPress(find.byKey(const Key("home_node_status")));
    await tester.pump();
    expect(copied, "7C4E-91A2");
    expect(find.text("Node ID copied."), findsOneWidget);
    await tester.pump(const Duration(seconds: 4));
  });

  testWidgets("200% text scale at 360x640 scrolls content while the voice dock stays put", (
    tester,
  ) async {
    final binding = TestWidgetsFlutterBinding.ensureInitialized();
    binding.platformDispatcher.views.first.physicalSize = const Size(360, 640);
    binding.platformDispatcher.views.first.devicePixelRatio = 1.0;
    binding.platformDispatcher.textScaleFactorTestValue = 2.0;
    final bridge = StubOfoBridge.dual();
    addTearDown(bridge.dispose);

    await tester.pumpWidget(_homeApp(bridge));
    await tester.pump(const Duration(milliseconds: 300));
    expect(tester.takeException(), isNull);

    final trigger = find.byKey(const Key("voice_trigger_button"));
    final before = tester.getCenter(trigger);
    expect(find.byKey(const Key("home_halt_button")), findsNothing);

    await tester.drag(find.byKey(const Key("home_scroll_view")), const Offset(0, -160));
    await tester.pump(const Duration(milliseconds: 200));
    expect(tester.takeException(), isNull);
    expect(tester.getCenter(trigger), before);
    expect(find.byKey(const Key("home_scroll_view")), findsOneWidget);
  });
}

class _TimeoutStopBridge extends StubOfoBridge {
  _TimeoutStopBridge()
    : super(peerCount: 3, shortNodeId: "7C4E-91A2", nodeIdPhrase: "Ada Nne Ofo Udo");

  @override
  Future<VoiceSessionDto> voiceStop() async {
    throw StateError("microphone capture exceeded maximum duration of 30000 ms (code 2)");
  }
}
