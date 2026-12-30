# Ọfọ Quickstart

How to set up and run compiled **Ọfọ** binaries and **Ọfọ Ozi** apps on each platform, plus key operational notes. To compile from source, see [building.md](building.md).

---

## 1. Choose a Node Mode

Every **Ọfọ** node runs in one of three modes:

| Mode | Role | Network & Hardware |
| --- | --- | --- |
| `dual` | Controller + Target | Default for personal devices. Sends and receives commands. |
| `controller` | Controller only | Binds no listening port and emits no mDNS or BLE advertisements. |
| `target` | Target only | Loads no microphone, voice pipeline, profile manager, or intent pipeline. |

---

## 2. Platform Setup

### Linux (`ofod`, `ofo-cli`, **Ọfọ Ozi**)
1. Place `ofod` and `ofo-cli` on your `PATH` (or run them from their release directory).
2. Create a private (`0700`) data directory and start the daemon:
   ```bash
   mkdir -p ~/.local/share/ofo && chmod 0700 ~/.local/share/ofo
   ofod --data-dir ~/.local/share/ofo --mode dual
   ```
3. In a second terminal, verify node health, IPC sockets, keyring status, and audit integrity:
   ```bash
   ofo-cli --data-dir ~/.local/share/ofo doctor
   ```
4. Launch the **Ọfọ Ozi** desktop app; it connects to `ofod` over the `0600` Unix domain socket.

### macOS (**Ọfọ Ozi** / `ofod` & `ofo-cli`)
- **App (`Ọfọ Ozi`):** Open the app bundle. On macOS, **Ọfọ Ozi** embeds the Rust node directly via `FrbOfoBridge` and stores keys/audit anchors in the macOS **Keychain**.
- **Daemon (`ofod` + `ofo-cli`):** Create a `0700` data directory (e.g., `~/Library/Application Support/ofo`) and start `ofod --data-dir <dir> --mode dual`, then verify with `ofo-cli --data-dir <dir> doctor`.
- Approve **Local Network** (and **Microphone**, if using voice) prompts when requested.

### Windows (**Ọfọ Ozi** / `ofod` & `ofo-cli`)
- **App (`Ọfọ Ozi`):** Launch the executable. On Windows, **Ọfọ Ozi** embeds the Rust node directly via `FrbOfoBridge` and stores keys/audit anchors in **Windows Credential Manager**.
- **Daemon (`ofod` + `ofo-cli`):** Start `ofod --data-dir <dir> --mode dual` with a user-only data directory and check status with `ofo-cli --data-dir <dir> doctor`.
- If Windows Defender Firewall prompts, allow access on **Private networks** only (never Public networks).

### Android (**Ọfọ Ozi**)
1. Install the compiled APK (`app-debug.apk` or `app-release.apk`).
2. Open **Ọfọ Ozi**. The app embeds the Rust node directly inside the APK and wraps keys/audit anchors in the **Android Keystore**.
3. Grant **Notifications** (for the foreground service and alert banners), **Local Network / Nearby Devices** (if prompted), and **Microphone** (only if using voice).
4. Optional: add the **Ọfọ Ozi** 4×3 home-screen widget for quick access to **Speak**, **Type/Cancel**, **KWS**, and **Halt**.

### iOS (**Ọfọ Ozi**)
1. Install the signed app bundle onto your device or simulator.
2. Open **Ọfọ Ozi**. The app embeds the Rust node directly and stores keys/audit anchors in the **iOS Keychain**.
3. Approve **Local Network** (required for LAN discovery/pairing) and **Microphone** (only if using voice).

### Web
Not yet available as a standalone compiled target.

---

## 3. Pairing & Connecting Your First Devices

1. Put both devices on the **same local LAN or hotspot** (AP/client isolation must be off; firewalls must allow direct local TCP on private networks).
2. On the receiving device (**Target** or **Dual** mode), open **Peers → Add peer** and keep the pairing sheet open while pairing (or run `ofo-cli pair`).
3. Choose one pairing method:
   - **QR (recommended):** Scan the receiving device's QR code directly — no 6-digit code step is required.
   - **Nearby:** Pick the discovered endpoint (mDNS/BLE) and confirm the matching 6-digit SAS code on both devices while unlocked.
   - **Manual:** Enter the receiving device's local `IP:port` and confirm the matching 6-digit SAS code on both devices while unlocked.
4. **Grant permissions:** Newly paired Controllers start **deny-all**. On the Target, open **Authority** to grant only the specific capabilities you want each Controller to run.
5. **Reachability:** Controllers probe paired Peers over the LAN while the app is in the foreground (configurable via `peer_probe_interval_secs`, default `10 s`, range `1–60 s`) and on pull-to-refresh in **Peers**. If a Peer stays unreachable after changing Wi-Fi or hotspot networks, ensure both devices are on the same subnet and refresh **Peers**.

---

## 4. Things to Note

- **Strictly local-only:** There are no cloud accounts, internet relays, or WAN traversal. Outbound connections to public IPs are rejected before opening a socket.
- **Owner-only data directory:** Keep `ofod`'s data directory at mode `0700` (files `0600`). Do not copy or edit `controller.db`, `target.db`, or `audit.db` while the node is running.
- **OS keyring & audit integrity:**
  - **Linux:** Secret Service must be available and unlocked in your desktop session. Headless hosts without Secret Service cannot persist the keyring-backed audit anchor.
  - **Unavailable vs. Failed:** If the keyring is locked or storage is unreadable, the node starts in restricted mode (**Unavailable** — unlock and click **Try again**). If tampering or rollback is detected (**Failed**), new commands and non-revocation grants stay blocked until you authenticate locally and start a new chain (archiving the old database as evidence). Local **Halt**, remote **Kill**, and `cancel` continue to work.
  - Audit anchors are scoped to the full 52-character Base32 `display_id`, so multiple nodes or data directories under one OS user do not overwrite each other.
- **Voice packs are offline and optional:** **Ọfọ** never auto-downloads model weights. Import or configure a verified local voice pack manually; see [voice-pack.md](voice-pack.md) for layout and BLAKE3 verification rules.
- **No sensitive persistence:** Raw audio, transcripts, OTP codes, passwords, and private keys are never written to disk, `audit.db`, logs, or telemetry.
- **Local auth & Kill:** Tiers 3, 4, and 9 require fresh local OS authentication. If you lose an authorized device, revoke it from the Target or trigger local **Halt**.
