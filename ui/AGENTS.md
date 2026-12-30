# AGENTS.md — Flutter Client (`ofo_ozi`) Rules

Inherits all rules from [../AGENTS.md](../AGENTS.md) and [../docs/architecture.md](../docs/architecture.md).

## UI-Specific Rules

- **App name in UI & platform manifests:** Use **Ọfọ Ozi** (with underdots) — not `Ofo` or bare `Ọfọ` — in app labels, Android XML / widget labels, and launcher-facing UI strings. Reserve ASCII `ofo_ozi` for Dart package names and code identifiers.
- **Terminology:** Use **node mode** (not "node role") in UI copy.
- **Single bridge abstraction:** Route all Rust/daemon calls through `OfoBridge` (`FrbOfoBridge` on mobile, `UnixSocketOfoBridge` on Linux desktop, `StubOfoBridge` in tests). Keep `InteractionSession` surface IDs strictly isolated (`"home"`, `"quick_actions"`, `"mini_hud"`).
- **Accessibility & palette:** Follow *Measured Authority* in [../docs/architecture.md](../docs/architecture.md) — pair every color with an icon/shape and explicit text label, and reserve stark crimson strictly for Tier 9 Halt/Kill, revocations, and audit integrity alerts.
- **Before finishing:** Run `flutter analyze` and `flutter test` from `ui/` (see [README.md](README.md#verification)).
