# Ọfọ Capability Matrix

This document lists all 27 built-in **Ọfọ** Capabilities defined in [`crates/ofo-catalog/src/lib.rs`](../crates/ofo-catalog/src/lib.rs) and their current execution support across Target platforms in [`crates/ofo-target/src/adapters/`](../crates/ofo-target/src/adapters/).

- **`✅`** — Implemented on the platform (see footnotes for prerequisites, allowlists, and OS restrictions).
- **`—`** — Not yet implemented on the platform (fails closed with `ERROR_CODE_UNKNOWN_CAPABILITY`).

All **Tier** numbers map to the **Ọfọ** risk model: **0** Read, **1** Reversible, **2** Disruptive (Controller confirmation), **3** Destructive (Target Standard OTP), **4** Privileged (`ofo-elevate` Elevated OTP), and **9** Kill (explicit Kill Grant, bypasses freshness tokens and concurrency pools).

| Capability ID | Tier | Plane | Description | Command Templates | Linux | macOS | Windows | Android | iOS |
| --- | :---: | --- | --- | --- | :---: | :---: | :---: | :---: | :---: |
| `app.close` | 2 | `UserSession` | Gracefully close an allowlisted application. | `close {app_id}`, `quit {app_id}`, `close app {app_id}` | ✅ | — | — | — | — |
| `app.launch` | 1 | `UserSession` | Launch an allowlisted application. | `open {app_id}`, `launch {app_id}`, `start app {app_id}` | ✅ | — | — | — | — |
| `app.list` | 0 | `UserSession` | List allowlisted applications on the Target. | `list apps`, `available apps`, `show apps` | ✅ | — | — | ✅¹ | — |
| `audio.mute` | 1 | `UserSession` | Mute or unmute audio output. | `mute audio`, `unmute audio`, `set mute {muted}` | ✅ | — | — | ✅ | — |
| `audio.volume_set` | 1 | `UserSession` | Set audio output volume percentage. | `set volume to {percent}`, `volume {percent}`, `volume {percent} percent` | ✅ | — | — | ✅ | — |
| `audio.volume_step` | 1 | `UserSession` | Adjust audio output volume by a relative percentage step. | `louder`, `quieter`, `volume up`, `volume down`, `change volume by {delta}` | ✅ | — | — | ✅ | — |
| `control.kill` | 9 | `UserSession` | Stop active remote Actions and block further remote control. | `stop remote control`, `kill remote control`, `halt remote control` | ✅ | ✅² | ✅² | ✅² | ✅² |
| `device.battery` | 0 | `UserSession` | Read battery percentage and charging state. | `battery level`, `check battery`, `battery status` | ✅ | — | — | ✅³ | — |
| `device.ring` | 1 | `UserSession` | Play an audible find-my-device ring for up to 60 seconds. | `ring device`, `find device`, `ring once`, `ring for {seconds} seconds` | ✅ | — | — | ✅ | 🟡 |
| `device.status` | 0 | `UserSession` | Read storage, memory, and uptime summary. | `device status`, `system status`, `check status` | ✅ | — | — | ✅³ | — |
| `display.brightness_set` | 1 | `UserSession` | Set display brightness percentage. | `set brightness to {percent}`, `brightness {percent}`, `brightness {percent} percent` | ✅ | — | — | — | — |
| `files.delete` | 3 | `UserSession` | Permanently delete a single allowlisted file referenced by `file_ref`. | `permanently delete file`, `delete file permanently` | ✅ | — | — | ✅¹ | — |
| `files.search` | 0 | `UserSession` | Search allowlisted folders and issue short-lived single-use `file_ref` tokens. | `find file {query}`, `search files for {query}`, `search {folder_id} for {query}` | ✅ | — | — | ✅¹ | — |
| `files.trash` | 2 | `UserSession` | Move a single allowlisted file referenced by `file_ref` to Trash. | `move file to trash`, `trash file` | ✅ | — | — | — | — |
| `media.next` | 1 | `UserSession` | Skip to the next media track. | `next track`, `skip track`, `next song` | ✅ | — | — | ✅ | — |
| `media.pause` | 1 | `UserSession` | Pause active media playback. | `pause media`, `pause playback` | ✅ | — | — | ✅ | — |
| `media.previous` | 1 | `UserSession` | Return to the previous media track. | `previous track`, `previous song` | ✅ | — | — | ✅ | — |
| `media.resume` | 1 | `UserSession` | Resume paused media playback. | `resume media`, `resume playback`, `continue playback` | ✅ | — | — | ✅ | — |
| `net.check` | 0 | `UserSession` | Check reachability of an owner-defined host and port. | `check network {check_id}`, `network check {check_id}`, `test connection {check_id}` | ✅ | — | — | ✅¹ | — |
| `notify.show` | 1 | `UserSession` | Display a user notification treated strictly as inert data. | `show notification {text}`, `send notification {text}` | ✅ | — | — | — | — |
| `pkg.install` | 4 | `ElevatedRunner` | Install an allowlisted package from configured system repositories via `ofo-elevate`. | `install package {package_id}` | ✅⁴ | — | — | — | — |
| `power.restart` | 2 | `Polkit` | Restart the system using the narrow polkit power rule. | `restart device`, `reboot device` | ✅⁵ | — | — | — | — |
| `power.shutdown` | 2 | `Polkit` | Shut down the system using the narrow polkit power rule. | `shut down device`, `power off device` | ✅⁵ | — | — | — | — |
| `power.suspend` | 2 | `Polkit` | Suspend the system using the narrow polkit power rule. | `suspend device`, `put device to sleep` | ✅⁵ | — | — | — | — |
| `service.restart` | 4 | `ElevatedRunner` | Restart an allowlisted system service via `ofo-elevate`. | `restart service {service_id}` | ✅⁴ | — | — | — | — |
| `service.status` | 0 | `UserSession` | Inspect status of an allowlisted service. | `service status {service_id}`, `check service {service_id}`, `status of {service_id}` | ✅ | — | — | — | — |
| `session.lock` | 1 | `UserSession` | Lock the active user session without data loss. | `lock screen`, `lock session`, `lock device` | ✅ | — | — | — | — |

## Notes

1. **Android allowlists & app sandbox:** `app.list`, `net.check`, `files.search`, and `files.delete` operate purely on owner-configured allowlists and paths accessible within the Android app sandbox (in progress; not yet verified on device).
2. **Tier 9 `control.kill`:** Handled directly inside `TargetEngine` before platform adapter dispatch on every OS. Note that `ofo-catalog` currently declares `PlatformSet::LINUX_ANDROID` for manifest advertisement on non-desktop targets.
3. **Android SELinux restrictions:** Pure-Rust `device.battery` and `device.status` read sysfs/procfs paths where permitted; Android SELinux policy may restrict access to `/sys/class/power_supply` or `/proc/*` on unrooted devices (in progress; not yet verified on device).
4. **Linux `ElevatedRunner` (`ofo-elevate`):** `pkg.install` and `service.restart` are omitted from the Target manifest and denied unless the root-owned `ofo-elevate` runner is installed and available. `pkg.install` is non-interruptible and uses a 600 s timeout override (instead of the Tier 4 default 60 s).
5. **Linux `Polkit` power rule:** `power.suspend`, `power.restart`, and `power.shutdown` are omitted from the Target manifest and denied unless `/etc/polkit-1/rules.d/50-ofo-power.rules` or `/usr/share/polkit-1/rules.d/50-ofo-power.rules` is active.
6. **Untested platforms:** macOS and Windows adapters are fail-closed stubs and have not been implemented or verified on those operating systems. On iOS, only `device.ring` is wired in code (via `AVAudioSession.Category.playback`) and remains untested on hardware; all other iOS adapters remain fail-closed stubs. See [platforms.md](platforms.md) for the cross-platform build matrix.
7. **iOS audio & media restrictions:** Apple does not expose public, App Store-safe APIs for third-party apps to change system volume/mute or send global media transport commands to other apps, so `audio.mute`, `audio.volume_set`, `audio.volume_step`, and `media.{next,pause,previous,resume}` remain intentionally unimplemented on iOS.
8. **`device.ring` defaults & playback behavior:** Default duration is `20 s` (timeout override `65 s`, constants in [`crates/ofo-catalog/src/constants.rs`](../crates/ofo-catalog/src/constants.rs)). Passing `seconds = 0` (`ring once`) plays a sound file once to completion on file-backed players (Android `MediaPlayer`, Linux `canberra-gtk-play` / `pw-play` / `paplay`, capped at `60 s`); synthesized-sound paths (Linux `cpal-ring` / `speaker-test`, iOS `AVAudioPlayer` WAV) ignore `ring once` and use the `20 s` default. On Android, `USAGE_ALARM` playback verified on hardware with screen off, vibrate off, notifications revoked, and DND active; fails closed when `STREAM_ALARM` is `0` or muted and falls back across alarm → ringtone → notification URIs. On iOS, `OfoDeviceRinger` fails closed when `outputVolume <= 0` and interrupts other audio (no `.mixWithOthers`), pending hardware testing.
