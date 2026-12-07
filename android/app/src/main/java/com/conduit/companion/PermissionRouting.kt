package com.conduit.companion

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import android.widget.Toast
import androidx.annotation.StringRes
import androidx.core.app.ActivityCompat

/**
 * R-71: after a permanent denial Android returns "denied" at once with no dialog, so an "Allow"
 * button that only re-launches the request does nothing. Pure decision, JVM-testable.
 */
object PermissionDenialPolicy {
    /**
     * Route to App info when the request came back denied, Android offered no rationale both
     * before and after the request, and the app had already asked once. The "asked before" input
     * keeps a first-ever dismissal (tap outside the dialog, also no rationale either side) from
     * being mistaken for a permanent denial. An unknown "before" (activity recreated while the
     * dialog was up) is passed as null and never routes.
     */
    fun shouldOpenSettings(
        granted: Boolean,
        askedBefore: Boolean,
        rationaleBefore: Boolean?,
        rationaleAfter: Boolean,
    ): Boolean = !granted && askedBefore && rationaleBefore == false && !rationaleAfter
}

/**
 * Activity glue for [PermissionDenialPolicy]. Call [beforeLaunch] on a user tap, right before the
 * launcher, and [afterResult] in every callback. Requests the app makes on its own (e.g. on screen
 * entry) skip [beforeLaunch] and so never route, but their denials are still recorded as "asked".
 */
class PermissionRouter(private val activity: Activity) {
    private class Pending(val permission: String, val askedBefore: Boolean, val rationaleBefore: Boolean)

    private var pending: Pending? = null
    private val asked by lazy { activity.getSharedPreferences(PREFS, Context.MODE_PRIVATE) }

    fun beforeLaunch(permission: String) {
        pending = Pending(
            permission = permission,
            askedBefore = asked.getBoolean(permission, false),
            rationaleBefore = ActivityCompat.shouldShowRequestPermissionRationale(activity, permission),
        )
        asked.edit().putBoolean(permission, true).apply()
    }

    /**
     * Returns true when it sent the user to App info (with a short explanation [why]) because
     * [permission] looks permanently denied.
     */
    fun afterResult(permission: String, granted: Boolean, @StringRes why: Int): Boolean {
        val p = pending?.takeIf { it.permission == permission }
        pending = null
        val route = PermissionDenialPolicy.shouldOpenSettings(
            granted = granted,
            askedBefore = p?.askedBefore ?: false,
            rationaleBefore = p?.rationaleBefore,
            rationaleAfter = ActivityCompat.shouldShowRequestPermissionRationale(activity, permission),
        )
        // Any denial counts as "asked", including the request a screen makes on its own, so the
        // next tap after a permanent denial routes instead of doing nothing.
        if (!granted) asked.edit().putBoolean(permission, true).apply()
        if (!route) return false
        Toast.makeText(activity, why, Toast.LENGTH_LONG).show()
        val intent = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", activity.packageName, null))
        return runCatching { activity.startActivity(intent) }.isSuccess
    }

    private companion object {
        const val PREFS = "conduit_permission_asks"
    }
}
