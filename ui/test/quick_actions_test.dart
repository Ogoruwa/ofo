import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:flutter_test/flutter_test.dart";
import "package:go_router/go_router.dart";
import "package:shared_preferences/shared_preferences.dart";

import "package:ofo_ozi/bridge/stub_bridge.dart";
import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/models/quick_action.model.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/peer.provider.dart";
import "package:ofo_ozi/providers/quick_actions.provider.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";
import "package:ofo_ozi/routes/quick_actions.route.dart";
import "package:ofo_ozi/theme/theme.dart";

class _FakeSharedPreferencesAsync implements SharedPreferencesAsync {
  final Map<String, String> _strings = {};

  @override
  Future<String?> getString(String key) async => _strings[key];

  @override
  Future<void> setString(String key, String value) async {
    _strings[key] = value;
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _ConfirmingStubBridge extends StubOfoBridge {
  _ConfirmingStubBridge() : super(activeTargetNodeId: "node-workstation-01");

  String? lastConfirmedChallengeId;
  bool? lastConfirmedApproved;

  @override
  Future<CommandOutcomeDto> submitCommandText({
    required String surfaceId,
    required String text,
  }) async {
    lastTextCommand = text;
    lastTextSurfaceId = surfaceId;
    return CommandOutcomeDto(
      status: "confirmation_required",
      message: "Restart office-laptop?",
      surfaceId: surfaceId,
      challengeId: "chal-1",
      capability: "power.reboot",
      targetLabel: "office-laptop",
      tier: 2,
      dispatchAttempted: false,
      freshUnlockRequired: false,
      otpRequired: false,
      pendingRequestIds: const [],
    );
  }

  @override
  Future<CommandOutcomeDto> replyConfirmation({
    required String challengeId,
    required bool approved,
  }) async {
    lastConfirmedChallengeId = challengeId;
    lastConfirmedApproved = approved;
    return super.replyConfirmation(challengeId: challengeId, approved: approved);
  }
}

void main() {
  testWidgets("pinning, running with isolated surfaceId, and unpinning a Quick Action", (
    tester,
  ) async {
    final bridge = StubOfoBridge.dual();
    addTearDown(bridge.dispose);

    await tester.pumpWidget(
      ProviderScope(
        overrides: [
          ofoBridgeProvider.overrideWithValue(bridge),
          sharedPreferencesProvider.overrideWithValue(_FakeSharedPreferencesAsync()),
          peersProvider.overrideWith(_OfficeLaptopPeersNotifier.new),
        ],
        child: MaterialApp.router(
          theme: AppTheme.buildTheme(appDarkColorScheme),
          darkTheme: AppTheme.buildTheme(appDarkColorScheme),
          themeMode: ThemeMode.dark,
          routerConfig: GoRouter(
            routes: [GoRoute(path: "/", builder: (_, _) => const QuickActionsRoute())],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    expect(find.text("Created Quick Actions appear here."), findsOneWidget);

    await tester.tap(find.byKey(const Key("quick_action_add_button")));
    await tester.pumpAndSettle();

    await tester.enterText(find.byKey(const Key("quick_action_label_field")), "Mute laptop");
    await tester.enterText(
      find.byKey(const Key("quick_action_command_field")),
      "mute office-laptop",
    );
    await tester.tap(find.byKey(const Key("quick_action_target_dropdown")));
    await tester.pumpAndSettle();
    await tester.tap(find.text("office-laptop").last);
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key("quick_action_save_button")));
    await tester.pumpAndSettle();

    expect(find.text("Mute laptop"), findsOneWidget);
    expect(find.text("Command · office-laptop"), findsOneWidget);

    await tester.tap(find.text("Mute laptop"));
    await tester.pumpAndSettle();

    expect(bridge.lastTextCommand, "mute office-laptop");
    expect(bridge.lastTextSurfaceId, quickActionsSurfaceId);
    expect(find.byKey(const Key("quick_action_outcome_banner")), findsOneWidget);

    final unpinBtn = find.byTooltip("Unpin");
    await tester.tap(unpinBtn);
    await tester.pumpAndSettle();

    expect(find.text("Mute laptop"), findsNothing);
  });

  testWidgets("Tier 2 Quick Action surfaces confirmation and never bypasses Target policy", (
    tester,
  ) async {
    final bridge = _ConfirmingStubBridge();
    addTearDown(bridge.dispose);

    await tester.pumpWidget(
      ProviderScope(
        overrides: [
          ofoBridgeProvider.overrideWithValue(bridge),
          sharedPreferencesProvider.overrideWithValue(_FakeSharedPreferencesAsync()),
        ],
        child: MaterialApp(
          theme: AppTheme.buildTheme(appDarkColorScheme),
          darkTheme: AppTheme.buildTheme(appDarkColorScheme),
          themeMode: ThemeMode.dark,
          home: Consumer(
            builder: (context, ref, _) {
              WidgetsBinding.instance.addPostFrameCallback((_) {
                if (ref.read(quickActionsProvider).isEmpty) {
                  ref
                      .read(quickActionsProvider.notifier)
                      .pin(
                        const QuickAction(
                          id: "qa-restart",
                          label: "Restart office-laptop",
                          commandText: "restart office-laptop",
                          tier: 2,
                          targetLabel: "office-laptop",
                        ),
                      );
                }
              });
              return const QuickActionsRoute();
            },
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    expect(find.text("Tier 2 · Confirm · office-laptop"), findsOneWidget);

    await tester.tap(find.byKey(const Key("quick_action_tile_qa-restart")));
    await tester.pumpAndSettle();

    expect(bridge.lastTextSurfaceId, quickActionsSurfaceId);
    expect(find.text("Restart office-laptop?"), findsOneWidget);
    expect(bridge.lastConfirmedChallengeId, isNull);

    await tester.tap(find.byKey(const Key("quick_action_approve_confirm")));
    await tester.pumpAndSettle();

    expect(bridge.lastConfirmedChallengeId, "chal-1");
    expect(bridge.lastConfirmedApproved, isTrue);
  });

  testWidgets("target-only nodes disable Quick Actions with a calm notice", (tester) async {
    final bridge = StubOfoBridge.targetOnly();
    addTearDown(bridge.dispose);

    await tester.pumpWidget(
      ProviderScope(
        overrides: [
          ofoBridgeProvider.overrideWithValue(bridge),
          sharedPreferencesProvider.overrideWithValue(_FakeSharedPreferencesAsync()),
          peersProvider.overrideWith(_OfficeLaptopPeersNotifier.new),
        ],
        child: MaterialApp.router(
          theme: AppTheme.buildTheme(appDarkColorScheme),
          darkTheme: AppTheme.buildTheme(appDarkColorScheme),
          themeMode: ThemeMode.dark,
          routerConfig: GoRouter(
            routes: [GoRoute(path: "/", builder: (_, _) => const QuickActionsRoute())],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    expect(find.text("Quick Actions require Controller mode."), findsOneWidget);
    expect(find.byKey(const Key("quick_action_add_button")), findsNothing);
  });
}

class _OfficeLaptopPeersNotifier extends PeerNodesNotifier {
  @override
  List<PeerNode> build() => const [
    PeerNode(
      nodeId: "node-office-laptop",
      name: "office-laptop",
      platform: "linux",
      mode: NodeMode.dual,
      status: NodeStatus.online,
      isActiveTarget: false,
      lastSeenLabel: "just now",
      keyPrefix: "Kosi Nne Ofo Udo",
    ),
  ];
}
