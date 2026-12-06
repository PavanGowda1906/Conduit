# CLAUDE.md: Conduit for Windows and Linux

Flutter UI + Rust (flutter_rust_bridge 2.13) over the shared Conduit Rust crates in `../crates`
(path dependencies; one source of truth). Read `README.md`.
The rules of `../CLAUDE.md` apply here too; the ones that matter most:

1. **Privacy.** Zero telemetry; no network calls beyond the paired phone. Never log, print or write to
   disk notification text, OTPs, clipboard contents, file contents, session keys or credential
   payloads. Zeroize secrets. Windows toast notifications persist their text (Action Center
   database), so live alerts must be in-app overlay windows, never system toasts. Clipboard writes set
   the Windows exclusion formats so history/cloud clipboard never keep phone content.
2. **Paired-phone-only adb.** Every device command passes `-s <serial>`; serials only from
   `adb devices -l` (state `device`, `usb:` and `model:` fields, no `host:port`/mDNS/bridge serials);
   never plain `adb <cmd>`, never port 5555, never "the first device". Pin the serial learnt at
   pairing (`conduit_host::creds`). Every adb spawn uses `CREATE_NO_WINDOW` on Windows: Rust via `adb_command`; Dart `Process.start`/`run` gets it automatically in the default `ProcessStartMode.normal` (dart:io `process_win.cc`), so never use `detached`, `detachedWithStdio`, `inheritStdio` or `runInShell: true` for console tools.
3. **Rust.** No `.unwrap()`/`.expect()` in library code; never `panic = "abort"`. The client is a
   Rust-side singleton (`rust/src/core.rs`); async client calls run on the bridge runtime. Windows-only
   code goes in `rust/host` so `cargo check --target x86_64-pc-windows-msvc` covers it; Linux-only
   code goes in `rust/host/src/linux_*.rs` behind `cfg(target_os = "linux")`. Linux window management
   and hotkeys are X11 / XWayland (EWMH, key grabs); nothing on Linux may log clipboard contents,
   and every clipboard write keeps the `x-kde-passwordManagerHint` marker.
4. **Bridge API.** `rust/src/api/*` only; plain structs and fieldless enums (no `freezed`).
   Regenerate with `flutter_rust_bridge_codegen generate` and commit the generated files.
5. **Shared crates.** Changes to `../crates` follow the root `CLAUDE.md` (the macOS and Android gates
   must stay green too); ask before touching them.
6. **Git.** Never commit, push, amend, rebase or reset without explicit approval.
