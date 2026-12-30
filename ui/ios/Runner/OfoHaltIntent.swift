import Foundation

#if canImport(AppIntents)
import AppIntents

/// iOS App Intent (Shortcuts, Action Button, Control Center) triggering local Tier 9 Halt
/// directly against the static Rust symbol without waking the Flutter/Dart UI engine.
@available(iOS 16.0, *)
struct OfoOziHaltIntent: AppIntent {
    static var title: LocalizedStringResource = "Halt Ọfọ Remote Control"
    static var description = IntentDescription(
        "Immediately stops active remote control on this device without unlocking or opening Ọfọ Ozi."
    )
    static var openAppWhenRun: Bool = false

    func perform() async throws -> some IntentResult & ProvidesDialog {
        ofo_trigger_local_halt()
        return .result(dialog: "Remote control halted on this device.")
    }
}

@available(iOS 16.0, *)
struct OfoOziShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: OfoOziHaltIntent(),
            phrases: [
                "Halt \(.applicationName) remote control",
                "Stop \(.applicationName)"
            ],
            shortTitle: "Halt Ọfọ",
            systemImageName: "stop.circle"
        )
    }
}
#endif
