# Nothing reflective; defaults are sufficient.

# Started by name through `app_process` (ShellClipboardAgent), never referenced from code.
-keep class com.conduit.companion.ShellClipboardAgent { public static void main(java.lang.String[]); }

# ShellContext's resolver overrides hidden ContentResolver methods that android.jar does not declare,
# so R8 sees them as unused and drops or renames them; the framework then throws AbstractMethodError
# and the clipboard agent dies on its first provider access. Keep them by their framework signatures.
-keepclassmembers class * extends android.content.ContentResolver {
    android.content.IContentProvider acquireProvider(android.content.Context, java.lang.String);
    android.content.IContentProvider acquireUnstableProvider(android.content.Context, java.lang.String);
    boolean releaseProvider(android.content.IContentProvider);
    boolean releaseUnstableProvider(android.content.IContentProvider);
    void unstableProviderDied(android.content.IContentProvider);
}

# Keep the whole agent context unshrunk and unoutlined (audit F-03): its resolver and helpers are
# reached only by the framework through hidden APIs, so any member R8 removes or outlines is a
# runtime AbstractMethodError/NoSuchMethodError in the clipboard agent. The build fails if
# usage.txt lists anything from ShellContext (see checkShellContextKept in build.gradle.kts).
-keep class com.conduit.companion.ShellContext { *; }
-keep class com.conduit.companion.ShellContext$* { *; }
