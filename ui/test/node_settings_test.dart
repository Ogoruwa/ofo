import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:flutter_test/flutter_test.dart";
import "package:go_router/go_router.dart";

import "package:ofo_ozi/bridge/stub_bridge.dart";
import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/routes/node_settings.route.dart";
import "package:ofo_ozi/widgets/node_settings.widget.dart";

Future<void> _pumpNodeSettings(WidgetTester tester, StubOfoBridge bridge) async {
  final router = GoRouter(
    routes: [GoRoute(path: "/", builder: (_, _) => const NodeSettingsRoute())],
  );
  addTearDown(router.dispose);
  await tester.pumpWidget(
    ProviderScope(
      overrides: [ofoBridgeProvider.overrideWithValue(bridge)],
      child: MaterialApp.router(
        theme: ThemeData(splashFactory: InkRipple.splashFactory),
        routerConfig: router,
      ),
    ),
  );
  await tester.pumpAndSettle();
}

void main() {
  testWidgets("NodeModeSelector calls onChanged with selected mode", (tester) async {
    NodeMode? selected;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: NodeModeSelector(
            value: NodeMode.controller,
            enabled: true,
            onChanged: (mode) => selected = mode,
          ),
        ),
      ),
    );

    await tester.tap(find.text("Target"));
    await tester.pump();
    expect(selected, NodeMode.target);
  });

  testWidgets("Controller-only NodeSettingsRoute gates Target tab", (tester) async {
    final bridge = StubOfoBridge.controllerOnly();
    addTearDown(bridge.dispose);
    await _pumpNodeSettings(tester, bridge);

    expect(find.byKey(const ValueKey("controller_settings")), findsOneWidget);
    expect(find.byKey(const Key("lan_discoverability_switch")), findsNothing);
  });

  testWidgets("Target-only NodeSettingsRoute shows Target tab and toggles visibility", (
    tester,
  ) async {
    final bridge = StubOfoBridge.targetOnly();
    addTearDown(bridge.dispose);
    await _pumpNodeSettings(tester, bridge);

    expect(find.byKey(const ValueKey("target_settings")), findsOneWidget);
    expect(find.byKey(const Key("lan_discoverability_switch")), findsOneWidget);

    await tester.tap(find.byKey(const Key("lan_discoverability_switch")));
    await tester.pumpAndSettle();

    expect(bridge.currentStatus.visibility, "hidden");
    expect(
      ProviderScope.containerOf(tester.element(find.byType(NodeSettingsRoute)))
          .read(nodeStatusProvider)
          .visibility,
      "hidden",
    );
  });
}
