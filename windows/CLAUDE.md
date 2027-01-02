# CLAUDE.md: Conduit for Windows

Flutter UI + Rust (flutter_rust_bridge 2.13.0) over the shared Conduit Rust crates in `../crates` (path dependencies;
one source of truth). Read `README.md`, `docs/PORTING-STATUS.md` and `docs/SECURITY-WINDOWS.md`.
The rules of `../CLAUDE.md` apply here too; the ones that matter most:

1. **Privacy.** Zero telemetry; no network calls beyond the paired phone. Never log, print or write to disk notification
   text, OTPs, clipboard contents, file contents, session keys, pairing links or credential payloads. Zeroize secrets.
   Every clipboard write of phone content sets the three Windows exclusion formats, so history, cloud clipboard and
   monitors never keep it. PC-side listeners bind `127.0.0.1` only.
2. **Alerts are our own overlay windows**, never Windows toasts: the Action Center keeps toast text in a database. The one
   system toast allowed takes `GenericToastKind` and is off by default.
3. **Paired-phone-only adb.** Every device command passes `-s <serial>`; serials only from `adb devices -l` (state
   `device`, `usb:` and `model:` fields, no `host:port`, mDNS or bridge serials) with the companion installed. adb on Windows
   may leave out `usb:`: then Windows itself must report a USB device with exactly that serial as plugged in
   (`rust/host/src/usb_bus.rs`), else the phone is refused (user decision, 2027-01-02). Never plain
   `adb <cmd>`, never "the first device". Scripts get the serial from `scripts/phone-serial.ps1`. Every adb spawn uses
   `CREATE_NO_WINDOW`: Rust via `adb_command`; Dart `Process.start`/`run` gets it in the default
   `ProcessStartMode.normal`, so never use `detached`, `detachedWithStdio`, `inheritStdio` or `runInShell: true`.
4. **Port 5555 is shared with Shizuku** (root rule 3). Wireless scrcpy arms or reuses 5555, never moves adbd to another
   port and never closes 5555 on disarm. Never `adb connect <phone-ip>:5555`: only through the encrypted bridge,
   `127.0.0.1:<port>` on this PC.
5. **Rust.** No `.unwrap()`/`.expect()` in library code; never `panic = "abort"`. The client is a Rust-side singleton
   (`rust/src/core.rs`); async client calls run on the bridge runtime. Windows-only code goes in `rust/host`
   (`conduit_host`, no Flutter dependency). Windows crates never enter the root workspace.
6. **Contract boundary.** The UI talks to `ConduitApi` only. Only `lib/bridge/rust_conduit_api.dart`,
   `lib/bridge/rust_bridge.dart` and `lib/src/rust/**` may import generated code (`flutter test test/bridge` checks it;
   `test/bridge/boundary_allowlist.txt` only shrinks). `conduit_api.dart` and `models.dart` are add-only: every addition
   gets a changelog row in `docs/BRIDGE-CONTRACT.md` and the same member in `FakeConduitApi` in the same commit.
7. **Bridge API.** `rust/src/api/*` only; plain structs and fieldless enums (no `freezed`). Regenerate with
   `flutter_rust_bridge_codegen generate` (2.13.0) and commit the generated files; never edit them by hand.
8. **Ownership.** Track A (Manoj): `rust/`, `rust_builder/`, `scripts/`, `windows/`, the bridge files of rule 6, Windows CI,
   this file, `README.md`, `docs/PLATFORM.md`. Track B (Yashas): everything else in `lib/`, `test/`, `assets/`, `docs/UI.md`.
   Don't edit the other track's files: write the request down instead.
9. **Shared crates.** Changes to `../crates` are small `#[cfg(windows)]` pieces in their own commit, signed off by both
   developers and Pavan; the macOS, Linux and Android gates must stay green. Ask before touching them.
10. **Git.** Never commit, push, amend, rebase or reset without explicit approval. Work on `windows` only.
