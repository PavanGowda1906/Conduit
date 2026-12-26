package com.conduit.companion;

import android.content.AttributionSource;

import androidx.annotation.RequiresApi;

/**
 * API 31+ attribution for {@link ShellContext}. Kept in its own class so R8's API-level outlining
 * of these calls never synthesizes classes inside ShellContext, whose usage.txt entries the build
 * requires to be empty (audit F-03).
 */
@RequiresApi(31)
final class ShellAttribution {
    private ShellAttribution() {}

    static AttributionSource shell(int uid, String packageName) {
        return new AttributionSource.Builder(uid).setPackageName(packageName).build();
    }
}
