package com.conduit.companion

/**
 * A validated request to open an app as a freeform window on the PC Mode display. The Mac sends
 * it to [DesktopLaunchActivity] as
 * `cmd activity start-activity --display <N> -n com.conduit.companion/.DesktopLaunchActivity
 * --es conduit.package <pkg> [--ei conduit.left <l> --ei conduit.top <t> --ei conduit.right <r>
 * --ei conduit.bottom <b>]`, with all four bounds or none.
 *
 * Pure Kotlin (no Android classes), so the checks are unit tested.
 */
data class DesktopLaunchRequest(
    val packageName: String,
    /** Requested window bounds in display pixels; `null` opens the window at the next cascade position. */
    val bounds: DesktopWindowBounds.Box?,
) {
    companion object {
        const val EXTRA_PACKAGE = "conduit.package"
        const val EXTRA_LEFT = "conduit.left"
        const val EXTRA_TOP = "conduit.top"
        const val EXTRA_RIGHT = "conduit.right"
        const val EXTRA_BOTTOM = "conduit.bottom"

        /** Bounds edges must lie within +-16384 px, the same limit as the Mac's `PixelRect`. */
        const val COORDINATE_LIMIT = 16_384

        private const val MAX_PACKAGE_BYTES = 255

        /** The Mac's `AndroidName.isValidPackage` grammar: >= 2 dot-separated `[A-Za-z][A-Za-z0-9_]*`. */
        private val PACKAGE = Regex("""[A-Za-z][A-Za-z0-9_]*(\.[A-Za-z][A-Za-z0-9_]*)+""")

        /**
         * Same rules as the Mac: at least two dot-separated segments of `[A-Za-z][A-Za-z0-9_]*`,
         * at most 255 UTF-8 bytes. A name that matches is ASCII, so its length is its byte count;
         * a longer string always has more than 255 bytes.
         */
        fun isValidPackage(name: String): Boolean =
            name.length <= MAX_PACKAGE_BYTES && PACKAGE.matches(name)

        /**
         * `null` when the package is missing or invalid, is [ownPackage], or when only some of the
         * four bounds are present or any of them is outside [COORDINATE_LIMIT].
         */
        fun parse(
            packageName: String?,
            left: Int?,
            top: Int?,
            right: Int?,
            bottom: Int?,
            ownPackage: String,
        ): DesktopLaunchRequest? {
            if (packageName == null || !isValidPackage(packageName) || packageName == ownPackage) return null
            if (left == null && top == null && right == null && bottom == null) {
                return DesktopLaunchRequest(packageName, null)
            }
            if (left == null || top == null || right == null || bottom == null) return null
            if (!inRange(left) || !inRange(top) || !inRange(right) || !inRange(bottom)) return null
            return DesktopLaunchRequest(packageName, DesktopWindowBounds.Box(left, top, right, bottom))
        }

        /**
         * The requested bounds fitted onto the desktop, or the cascade position [cascadeIndex] when
         * none were requested (or they were empty). The desktop must not be empty.
         */
        fun resolveBounds(
            request: DesktopLaunchRequest,
            desktopWidth: Int,
            desktopHeight: Int,
            cascadeIndex: Int,
            stepPx: Int,
        ): DesktopWindowBounds.Box {
            val requested = request.bounds?.let {
                DesktopWindowBounds.fit(it.left, it.top, it.right, it.bottom, desktopWidth, desktopHeight)
            }
            return requested ?: DesktopWindowBounds.next(desktopWidth, desktopHeight, cascadeIndex, stepPx)
        }

        private fun inRange(v: Int): Boolean = v in -COORDINATE_LIMIT..COORDINATE_LIMIT
    }
}
