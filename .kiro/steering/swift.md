# macOS Swift 6 Rules

- Target unsigned local builds (`CODE_SIGNING_ALLOWED=NO`) with `LSUIElement = true`. `ScrcpySessionManager.environment()` **removes** `SDL_MAC_BACKGROUND_APP` from scrcpy 5.0.1's environment: setting it to `1` hides scrcpy windows and blocks their focus (HANDOFF section 10.1, decision 1, which supersedes the old `=1` rule).
- Never run blocking `Process` or file/ADB I/O on the main thread; isolate `@MainActor` / `ObservableObject` state per feature so rapid clicks never drop.
- Use at most one window-level `NSVisualEffectView` blur; avoid nested `.glassEffect` or `.hoverGlass` `.scaleEffect` jitter on inner controls.
- Use non-activating `NSPanel` floating toasts rather than `UNUserNotificationCenter` banners for live phone alerts.
