# Conduit v2 Core Rules

- Build **Conduit v2**: 100% local, zero-account, zero-telemetry macOS + Android continuity suite. Never output "AndroLaunch" in user-facing strings or new UI/docs.
- Keep changes strictly scoped to the requested vertical slice. Do not refactor unrelated modules or invent unrequested abstractions.
- Security invariants:
  - Bind network sockets strictly to `127.0.0.1` (loopback). Zero telemetry or outbound network calls.
  - Never interpolate untrusted strings into shell commands; prefer typed binary RPCs, `execFile`/argument arrays, POSIX single-quoting, and strict package-name validation.
  - Canonicalize and jail all remote file paths under `/sdcard`; hard-block deletion/mutation of `/`, `/sdcard`, `/storage`, `/storage/emulated/0`.
  - Never write notification text, OTPs, or clipboard contents to logs or disk.
- Run automated tests (`cargo test --workspace`, `./gradlew test`, `xcodebuild ... CODE_SIGNING_ALLOWED=NO`) before reporting completion.
