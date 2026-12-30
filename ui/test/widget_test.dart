import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:flutter_test/flutter_test.dart";

import "package:ofo_ozi/routes/home.route.dart";

void main() {
  testWidgets("Home route renders", (WidgetTester tester) async {
    await tester.pumpWidget(const ProviderScope(child: MaterialApp(home: HomeRoute())));

    expect(find.byType(HomeRoute), findsOneWidget);
  });
}
