package com.conduit.companion

/**
 * Pure facts the onboarding screen and the desktop app share: how this APK was installed, whether
 * Android's "Restricted settings" is likely to block Notification access and Accessibility, and
 * the exact adb commands a paired computer can run over USB to grant what Android allows granting
 * that way. Nothing here reads or changes device state; the screen checks every result itself.
 */
object PhoneSetup {
    const val PACKAGE = "com.conduit.companion"

    /** `ComponentName.flattenToString()` of the notification listener. */
    const val NOTIFICATION_LISTENER = "$PACKAGE/$PACKAGE.NotificationRelayService"

    /** `ComponentName.flattenToString()` of the opt-in input accessibility service. */
    const val ACCESSIBILITY_SERVICE = "$PACKAGE/$PACKAGE.ConduitInputAccessibilityService"

    /** Installers whose installs Android does not treat as "unknown source" for Restricted settings. */
    private val STORES = setOf(
        "com.android.vending", // Google Play
        "com.bbk.appstore", // vivo App Store
        "com.vivo.appstore",
        "org.fdroid.fdroid",
    )

    /** Installs made by `adb install` / `pm install` report no installer or the shell. */
    private val SHELL = setOf("com.android.shell", "shell", "root")

    enum class InstallSource { Usb, Store, Sideloaded, Unknown }

    /**
     * Classifies `InstallSourceInfo.installingPackageName`. [known] is false when the platform
     * could not be asked (Android 10), which is reported as [InstallSource.Unknown].
     */
    fun classifyInstaller(installer: String?, known: Boolean = true): InstallSource = when {
        !known -> InstallSource.Unknown
        installer == null || installer.isBlank() || installer in SHELL -> InstallSource.Usb
        installer in STORES -> InstallSource.Store
        else -> InstallSource.Sideloaded
    }

    /** What Android reports for `android:access_restricted_settings` on this app. */
    enum class RestrictedState { Allowed, Blocked, Unknown }

    /**
     * Maps an AppOps mode (`MODE_ALLOWED` 0, `MODE_IGNORED` 1, `MODE_ERRORED` 2, `MODE_DEFAULT` 3)
     * to [RestrictedState]. `MODE_DEFAULT` means Android decides from the install source.
     */
    fun restrictedFromMode(mode: Int?, source: InstallSource): RestrictedState = when (mode) {
        0 -> RestrictedState.Allowed
        1, 2 -> RestrictedState.Blocked
        3 -> if (source == InstallSource.Sideloaded) RestrictedState.Blocked else RestrictedState.Unknown
        else -> RestrictedState.Unknown
    }

    /**
     * One adb grant: what it enables, the argv after `adb -s <serial> shell`, and the read-only
     * command that shows whether it took. [optIn] steps are only run when the user turned the
     * feature on (call awareness, remote input).
     */
    data class AdbGrant(
        val id: String,
        val title: String,
        val command: List<String>,
        val verify: List<String>,
        val optIn: Boolean = false,
        val note: String? = null,
    ) {
        /** Display form, e.g. `adb -s <serial> shell cmd notification allow_listener …`. */
        fun display(serial: String = "<serial>"): String = (listOf("adb", "-s", serial, "shell") + command).joinToString(" ")
    }

    /**
     * Every grant Android allows over adb for this app, in the order the desktop app should run
     * them. Run each over USB with `adb -s <serial> shell <argv>`, then the verify command, and
     * trust only the companion's own Access screen for the final state.
     */
    val ADB_GRANTS: List<AdbGrant> = listOf(
        AdbGrant(
            "restricted_settings", "Allow restricted settings",
            listOf("appops", "set", PACKAGE, "ACCESS_RESTRICTED_SETTINGS", "allow"),
            listOf("appops", "get", PACKAGE, "ACCESS_RESTRICTED_SETTINGS"),
            note = "Lifts Android 13+ Restricted settings so the user can also enable access by hand.",
        ),
        AdbGrant(
            "notification_listener", "Notification access",
            listOf("cmd", "notification", "allow_listener", NOTIFICATION_LISTENER),
            listOf("settings", "get", "secure", "enabled_notification_listeners"),
        ),
        AdbGrant(
            "post_notifications", "Show notifications",
            listOf("pm", "grant", PACKAGE, "android.permission.POST_NOTIFICATIONS"),
            listOf("dumpsys", "package", PACKAGE),
            note = "Android 13+ only. Verify: the line android.permission.POST_NOTIFICATIONS: granted=true.",
        ),
        AdbGrant(
            "all_files", "All files access",
            listOf("appops", "set", "--uid", PACKAGE, "MANAGE_EXTERNAL_STORAGE", "allow"),
            listOf("appops", "get", "--uid", PACKAGE, "MANAGE_EXTERNAL_STORAGE"),
        ),
        AdbGrant(
            "battery", "Unrestricted battery",
            listOf("cmd", "deviceidle", "whitelist", "+$PACKAGE"),
            listOf("cmd", "deviceidle", "whitelist"),
            note = "OriginOS keeps its own background limits; the user may still need Settings > Battery > Background power consumption management > Conduit > Allow.",
        ),
        AdbGrant(
            "background", "Run in background",
            listOf("cmd", "appops", "set", PACKAGE, "RUN_ANY_IN_BACKGROUND", "allow"),
            listOf("cmd", "appops", "get", PACKAGE, "RUN_ANY_IN_BACKGROUND"),
        ),
        AdbGrant(
            "camera", "Camera",
            listOf("pm", "grant", PACKAGE, "android.permission.CAMERA"),
            listOf("dumpsys", "package", PACKAGE),
            note = "Verify: android.permission.CAMERA: granted=true.",
        ),
        AdbGrant(
            "media_images", "Photos",
            listOf("pm", "grant", PACKAGE, "android.permission.READ_MEDIA_IMAGES"),
            listOf("dumpsys", "package", PACKAGE),
            note = "Android 13+ only.",
        ),
        AdbGrant(
            "media_video", "Videos",
            listOf("pm", "grant", PACKAGE, "android.permission.READ_MEDIA_VIDEO"),
            listOf("dumpsys", "package", PACKAGE),
            note = "Android 13+ only.",
        ),
        AdbGrant(
            "media_audio", "Audio",
            listOf("pm", "grant", PACKAGE, "android.permission.READ_MEDIA_AUDIO"),
            listOf("dumpsys", "package", PACKAGE),
            note = "Android 13+ only.",
        ),
        AdbGrant(
            "accessibility_input", "Conduit Input (remote control)",
            listOf("settings", "put", "secure", "enabled_accessibility_services", "<existing>:$ACCESSIBILITY_SERVICE"),
            listOf("settings", "get", "secure", "enabled_accessibility_services"),
            optIn = true,
            note = "Read the current value first and append with ':' (never overwrite other services), then " +
                "`settings put secure accessibility_enabled 1`. OEMs may reset it; confirm on the Access screen.",
        ),
        AdbGrant(
            "phone_state", "Call awareness (phone state)",
            listOf("pm", "grant", PACKAGE, "android.permission.READ_PHONE_STATE"),
            listOf("dumpsys", "package", PACKAGE),
            optIn = true,
        ),
        AdbGrant(
            "answer_calls", "Call awareness (answer / end)",
            listOf("pm", "grant", PACKAGE, "android.permission.ANSWER_PHONE_CALLS"),
            listOf("dumpsys", "package", PACKAGE),
            optIn = true,
        ),
    )
}
