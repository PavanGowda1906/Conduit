package com.conduit.companion;

import android.annotation.SuppressLint;
import android.content.AttributionSource;
import android.content.ContentResolver;
import android.content.Context;
import android.content.ContextWrapper;
import android.content.IContentProvider;
import android.os.Binder;
import android.os.Build;
import android.os.IBinder;

import java.lang.reflect.Field;
import java.lang.reflect.Method;

/**
 * Context for {@link ShellClipboardAgent}, which runs under {@code app_process} as the ADB shell user
 * (UID 2000) without an application registered with the activity manager. Mirrors scrcpy's
 * FakeContext:
 * <ul>
 *   <li>identifies as {@code com.android.shell} (package, op package and attribution), so
 *       ClipboardService matches the caller UID and grants {@code READ_CLIPBOARD_IN_BACKGROUND};</li>
 *   <li>serves content providers through {@code getContentProviderExternal}, because the normal
 *       path needs a registered app thread ("Unable to find app for caller"), which some ROMs
 *       (vivo) hit inside {@code ClipboardManager.getPrimaryClip()}.</li>
 * </ul>
 */
@SuppressLint({"PrivateApi", "DiscouragedPrivateApi", "SoonBlockedPrivateApi", "BlockedPrivateApi"})
final class ShellContext extends ContextWrapper {
    static final String SHELL_PACKAGE = "com.android.shell";
    private static final int SHELL_UID = 2000;
    private static final int USER_SYSTEM = 0;

    private final ContentResolver resolver = new ContentResolver(this) {
        // Hidden ContentResolver hooks (not visible in the SDK, so no @Override).
        @SuppressWarnings("unused")
        protected IContentProvider acquireProvider(Context c, String name) {
            return externalProvider(name);
        }

        @SuppressWarnings("unused")
        public boolean releaseProvider(IContentProvider icp) {
            return false;
        }

        @SuppressWarnings("unused")
        protected IContentProvider acquireUnstableProvider(Context c, String name) {
            // openInputStream() for image clips goes through the unstable path.
            return externalProvider(name);
        }

        @SuppressWarnings("unused")
        public boolean releaseUnstableProvider(IContentProvider icp) {
            return false;
        }

        @SuppressWarnings("unused")
        public void unstableProviderDied(IContentProvider icp) {
            // nothing to clean up
        }
    };

    ShellContext(Context base) {
        super(base);
    }

    @Override
    public String getPackageName() {
        return SHELL_PACKAGE;
    }

    @Override
    public String getOpPackageName() {
        return SHELL_PACKAGE;
    }

    @Override
    public AttributionSource getAttributionSource() {
        if (Build.VERSION.SDK_INT < 31) {
            return super.getAttributionSource();
        }
        return new AttributionSource.Builder(SHELL_UID).setPackageName(SHELL_PACKAGE).build();
    }

    /** Default device (hidden override on API 34+). */
    @SuppressWarnings("unused")
    public int getDeviceId() {
        return 0;
    }

    @Override
    public Context getApplicationContext() {
        return this;
    }

    @Override
    public Context createPackageContext(String packageName, int flags) {
        return this;
    }

    @Override
    public ContentResolver getContentResolver() {
        return resolver;
    }

    @Override
    public Object getSystemService(String name) {
        Object service = super.getSystemService(name);
        if (service != null && (CLIPBOARD_SERVICE.equals(name) || "semclipboard".equals(name))) {
            // The manager cached the system context; make it report the shell identity instead.
            try {
                Field f = service.getClass().getDeclaredField("mContext");
                f.setAccessible(true);
                f.set(service, this);
            } catch (ReflectiveOperationException e) {
                return null;
            }
        }
        return service;
    }

    private static IContentProvider externalProvider(String name) {
        try {
            Object am = Class.forName("android.app.ActivityManager").getMethod("getService").invoke(null);
            if (am == null) return null;
            Object holder;
            IBinder token = new Binder();
            try {
                Method m = am.getClass().getMethod("getContentProviderExternal", String.class, int.class, IBinder.class, String.class);
                holder = m.invoke(am, name, USER_SYSTEM, token, null);
            } catch (NoSuchMethodException e) {
                Method m = am.getClass().getMethod("getContentProviderExternal", String.class, int.class, IBinder.class);
                holder = m.invoke(am, name, USER_SYSTEM, token);
            }
            if (holder == null) return null;
            Field provider = holder.getClass().getDeclaredField("provider");
            provider.setAccessible(true);
            return (IContentProvider) provider.get(holder);
        } catch (ReflectiveOperationException | RuntimeException e) {
            return null;
        }
    }
}
