# Rust Engine Rules

- Use `tokio` for async I/O and `thiserror` for typed domain/protocol errors. Avoid `.unwrap()` or `.expect()` in library/daemon code; propagate errors cleanly.
- Keep protocol framing (`conduit-protocol`), transport state machine (`conduit-transport`), VFS jail/cache (`conduit-vfs`), and WebDAV (`conduit-webdav`) modular and covered by unit/integration tests with `cargo test --workspace`.
- Keep `conduit-ffi` (`UniFFI`) types flat, serializable, and thread-safe (`Send + Sync`).
