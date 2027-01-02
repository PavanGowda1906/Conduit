package com.conduit.companion

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Build

/**
 * The maker's own battery saver. It closes apps that Android itself leaves alone, and no permission tells whether it
 * will: [way] says where the user keeps it from closing Conduit, in that maker's words, and [pages] may open the page.
 *
 * It counts only when its app is on the phone, so a Samsung with another Android on it is not sent to a page it doesn't
 * have. The computer apps name the same ways (`PhoneMaker.swift`, `phone_maker.rs`).
 */
enum class MakersSaver(private val makers: Set<String>, val way: String, val pages: List<Page>) {
    Samsung(
        setOf("samsung"),
        "Settings › Battery › Background usage limits: add Conduit to Never sleeping apps.",
        listOf(
            Page("com.samsung.android.lool", action = "com.samsung.android.sm.ACTION_OPEN_CHECKABLE_LISTACTIVITY", type = 2),
            Page("com.samsung.android.sm_cn", action = "com.samsung.android.sm.ACTION_OPEN_CHECKABLE_LISTACTIVITY", type = 2),
        ),
    ),
    Xiaomi(
        setOf("xiaomi", "redmi", "poco"),
        "Settings › Apps › Manage apps › Conduit: switch on Autostart.",
        listOf(Page("com.miui.securitycenter", "com.miui.permcenter.autostart.AutoStartManagementActivity")),
    ),
    Vivo(
        setOf("vivo", "iqoo"),
        "Settings › Battery › Background power consumption management: allow Conduit.",
        listOf(
            Page("com.vivo.permissionmanager", "com.vivo.permissionmanager.activity.BgStartUpManagerActivity"),
            Page("com.iqoo.secure", "com.iqoo.secure.ui.phoneoptimize.BgStartUpManager"),
        ),
    ),
    Oppo(
        setOf("oppo", "realme", "oneplus"),
        "Settings › Battery › App battery management › Conduit: allow auto launch and background activity.",
        listOf(
            Page("com.coloros.safecenter", "com.coloros.safecenter.permission.startup.StartupAppListActivity"),
            Page("com.oplus.safecenter", "com.oplus.safecenter.permission.startup.StartupAppListActivity"),
            Page("com.oplus.battery"),
            Page("com.oneplus.security", "com.oneplus.security.chainlaunch.view.ChainLaunchAppListActivity"),
        ),
    ),
    Huawei(
        setOf("huawei", "honor"),
        "Settings › Battery › App launch: set Conduit to Manage manually and leave all three switches on.",
        listOf(
            Page("com.huawei.systemmanager", "com.huawei.systemmanager.startupmgr.ui.StartupNormalAppListActivity"),
            Page("com.hihonor.systemmanager", "com.hihonor.systemmanager.startupmgr.ui.StartupNormalAppListActivity"),
        ),
    ),
    Asus(
        setOf("asus"),
        "Mobile Manager › PowerMaster › Auto-start manager: allow Conduit.",
        listOf(Page("com.asus.mobilemanager", "com.asus.mobilemanager.autostart.AutoStartActivity")),
    ),
    Transsion(
        setOf("tecno", "infinix", "itel", "transsion"),
        "Phone Master › Toolbox › Auto-start management: allow Conduit.",
        listOf(Page("com.transsion.phonemaster", opensApp = true)),
    ),
    ;

    /** A page in [pkg]: by its name, by an action, or just the app. Without any of them it only shows who is there. */
    data class Page(
        val pkg: String,
        val cls: String? = null,
        val action: String? = null,
        val type: Int? = null,
        val opensApp: Boolean = false,
    )

    /** What may open its page, best first. */
    fun intents(context: Context): List<Intent> = pages.mapNotNull { page ->
        when {
            page.cls != null -> Intent().setComponent(ComponentName(page.pkg, page.cls))
            page.action != null -> Intent(page.action).setPackage(page.pkg).also { i -> page.type?.let { i.putExtra("activity_type", it) } }
            page.opensApp -> context.packageManager.getLaunchIntentForPackage(page.pkg)
            else -> null
        }
    }

    companion object {
        /** `null`: this phone has none that is known. */
        fun of(context: Context): MakersSaver? = of(Build.MANUFACTURER) { pkg ->
            // Declared under <queries>, so Android 11 and newer answer truthfully.
            runCatching { context.packageManager.getApplicationInfo(pkg, 0).enabled }.getOrDefault(false)
        }

        fun of(manufacturer: String, isInstalled: (String) -> Boolean): MakersSaver? {
            val maker = manufacturer.trim().lowercase(java.util.Locale.ROOT).substringBefore(' ')
            return entries.firstOrNull { maker in it.makers }?.takeIf { saver -> saver.pages.any { isInstalled(it.pkg) } }
        }
    }
}
