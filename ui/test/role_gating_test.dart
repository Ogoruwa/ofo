import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:flutter_test/flutter_test.dart";

import "package:ofo_ozi/bridge/stub_bridge.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/routes/audit.route.dart";
import "package:ofo_ozi/routes/home.route.dart";
import "package:ofo_ozi/theme/theme.dart";

Widget _app(StubOfoBridge bridge, Widget home) {
  return ProviderScope(
    overrides: [ofoBridgeProvider.overrideWithValue(bridge)],
    child: MaterialApp(
      theme: AppTheme.buildTheme(appDarkColorScheme),
      darkTheme: AppTheme.buildTheme(appDarkColorScheme),
      themeMode: ThemeMode.dark,
      home: home,
    ),
  );
}

void main() {
  testWidgets("controller-only nodes keep Audit Ledger in the 2x2 grid with a calm notice", (
    tester,
  ) async {
    final bridge = StubOfoBridge.controllerOnly();
    addTearDown(bridge.dispose);

    await tester.pumpWidget(_app(bridge, const HomeRoute()));
    await tester.pumpAndSettle();

    expect(find.text("Quick Actions"), findsOneWidget);
    expect(find.text("Peers"), findsOneWidget);
    expect(find.text("Authority"), findsOneWidget);
    expect(find.text("Audit Ledger"), findsOneWidget);
    expect(find.text("See command history"), findsOneWidget);
    expect(find.text("Not available on controller-only Nodes."), findsOneWidget);
    expect(find.byKey(const Key("home_nav_card_audit")), findsOneWidget);

    final quick = find.byKey(const Key("home_nav_card_quick_actions"));
    final peers = find.byKey(const Key("home_nav_card_peers"));
    final authority = find.byKey(const Key("home_nav_card_authority"));
    final audit = find.byKey(const Key("home_nav_card_audit"));
    expect(tester.getTopLeft(quick).dx, lessThan(tester.getTopLeft(peers).dx));
    expect(tester.getTopLeft(authority).dx, lessThan(tester.getTopLeft(audit).dx));
    expect(tester.getTopLeft(quick).dy, lessThan(tester.getTopLeft(authority).dy));
  });

  testWidgets("Audit Ledger route shows the role-gated state on controller-only nodes", (
    tester,
  ) async {
    final bridge = StubOfoBridge.controllerOnly();
    addTearDown(bridge.dispose);

    await tester.pumpWidget(_app(bridge, const AuditRoute()));
    await tester.pumpAndSettle();

    expect(find.text("Audit Ledger"), findsOneWidget);
    expect(find.text("Not available on controller-only Nodes."), findsOneWidget);
    expect(find.textContaining("Hash chain"), findsNothing);
    expect(find.byType(AlertDialog), findsNothing);
  });
}
