import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:flutter_test/flutter_test.dart";

import "package:ofo_ozi/bridge/stub_bridge.dart";
import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/platform/local_notifications.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/mini_hud.provider.dart";
import "package:ofo_ozi/routes/mini_hud.route.dart";
import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/utilities/sound_cues.dart";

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
  setUp(() {
    LocalNotificationsService.disabled = true;
    SoundCues.disabled = true;
  });

  tearDown(() {
    LocalNotificationsService.disabled = false;
    SoundCues.disabled = false;
  });

  testWidgets("mini-HUD isolates InteractionSession previews from home", (tester) async {
    final bridge = StubOfoBridge.dual();
    addTearDown(bridge.dispose);

    await tester.pumpWidget(_app(bridge, const MiniHudRoute()));
    await tester.pumpAndSettle();

    // Preview belonging to "home" MUST NOT appear in the mini-HUD.
    bridge.emitPreview(
      const VoicePreviewDto(
        surfaceId: "home",
        heardText: "home secret command",
        dispatchedMessage: "Muted home",
        otpRequired: false,
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text("home secret command"), findsNothing);
    expect(find.byKey(const Key("mini_hud_preview_card")), findsNothing);

    // Preview belonging to "mini_hud" DOES appear.
    bridge.emitPreview(
      const VoicePreviewDto(
        surfaceId: miniHudSurfaceId,
        heardText: "mute office-laptop",
        dispatchedMessage: "Muted office-laptop.",
        otpRequired: false,
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text("mute office-laptop"), findsOneWidget);
    expect(find.text("Muted office-laptop."), findsOneWidget);
  });

  testWidgets(
    "mini-HUD routes text and PTT through mini_hud surfaceId and Halt uses stark crimson",
    (tester) async {
      final bridge = StubOfoBridge.dual();
      addTearDown(bridge.dispose);

      await tester.pumpWidget(_app(bridge, const MiniHudRoute()));
      await tester.pumpAndSettle();

      // Verify Halt button uses stark crimson (scheme.error) + icon + explicit text label.
      final haltButton = tester.widget<FilledButton>(find.byKey(const Key("mini_hud_halt_button")));
      final bgColor = haltButton.style?.backgroundColor?.resolve({});
      expect(bgColor, appDarkColorScheme.error);
      expect(find.text("Halt"), findsOneWidget);

      // Submit text command -> uses miniHudSurfaceId.
      await tester.enterText(find.byKey(const Key("mini_hud_text_field")), "battery status");
      await tester.tap(find.byKey(const Key("mini_hud_send_button")));
      await tester.pumpAndSettle();
      expect(bridge.lastTextCommand, "battery status");
      expect(bridge.lastTextSurfaceId, miniHudSurfaceId);

      // Push-to-talk start -> cancel.
      await tester.tap(find.byKey(const Key("mini_hud_ptt_button")));
      await tester.pumpAndSettle();
      expect(bridge.voiceStartCount, 1);

      await tester.tap(find.byKey(const Key("mini_hud_cancel_voice_button")));
      await tester.pumpAndSettle();
      expect(bridge.voiceCancelCount, 1);

      // Persistent one-tap Tier 9 Halt.
      await tester.tap(find.byKey(const Key("mini_hud_halt_button")));
      await tester.pumpAndSettle();
      expect(bridge.haltCount, 1);
    },
  );
}
