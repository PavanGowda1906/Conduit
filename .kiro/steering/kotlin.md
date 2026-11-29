# Android Companion Rules

- Target Kotlin with minimal dependencies (AndroidX core/lifecycle/Material3 only—no heavy third-party networking or reactive bloat).
- Keep `CompanionService` as a foreground service (`connectedDevice`) binding IPv4 `127.0.0.1:27777` with authenticated binary framing, heartbeat, and push event dispatch.
- Report missing `NotificationListenerService` or `MANAGE_EXTERNAL_STORAGE` honestly (including Android 15/16 Restricted Settings guidance) instead of assuming `settings put secure` succeeds.
