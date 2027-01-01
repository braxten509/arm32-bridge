// Decides how an iPhone game's screen is turned and sized, from the orientation the game asks for.
// Used by IosGameActivity.kt. Uses nothing else (plain Kotlin, no Android calls).
// Main parts: Orientation and Request (the choices), Rules (what the game wants), and rules (reads them).

package dev.braxten.gamebridge

object IphoneScreen {
    enum class Orientation(
        val number: Int,
    ) {
        PORTRAIT(1),
        PORTRAIT_UPSIDE_DOWN(2),
        LANDSCAPE_RIGHT(3),
        LANDSCAPE_LEFT(4),
    }

    fun orientationOf(number: Int): Orientation? = Orientation.entries.firstOrNull { it.number == number }

    enum class Request {
        FIXED_PORTRAIT,
        FIXED_PORTRAIT_UPSIDE_DOWN,
        SENSOR_PORTRAIT,
        FIXED_LANDSCAPE,
        FIXED_REVERSE_LANDSCAPE,
        SENSOR_LANDSCAPE,
        USER,
        FULL_USER,
    }

    data class Rules(
        val legacy: Boolean,
        val orientation: Orientation,
        val request: Request,
        val crossShape: Boolean = false,
        val supported: Set<Orientation> = setOf(orientation),
    ) {
        /** Whether [orientation] is among the app's declared supported orientations. */
        fun allows(orientation: Orientation): Boolean = orientation in supported

        /** Whether [width] x [height] has the long side on the game's declared side. */
        fun matchesSide(
            width: Int,
            height: Int,
        ): Boolean =
            when (request) {
                Request.USER, Request.FULL_USER -> true
                Request.FIXED_PORTRAIT, Request.FIXED_PORTRAIT_UPSIDE_DOWN, Request.SENSOR_PORTRAIT -> height >= width
                Request.FIXED_LANDSCAPE, Request.FIXED_REVERSE_LANDSCAPE, Request.SENSOR_LANDSCAPE -> width >= height
            }

        /**
         * Whether the game may start on a [width] x [height] surface.
         *
         * When [cannotTurn] is true (multi-window/freeform, desktop, or a large screen on Android
         * 16 where `requestedOrientation` is ignored), any non-empty surface is accepted and
         * letterboxed instead of waiting forever for a rotation that will not happen.
         */
        fun surfaceReady(
            width: Int,
            height: Int,
            cannotTurn: Boolean = false,
        ): Boolean = width > 0 && height > 0 && (cannotTurn || matchesSide(width, height))
    }

    /**
     * Whether Android is known not to rotate this window for `requestedOrientation`:
     * multi-window or freeform mode, a desktop/PC window, or a large screen (smallest width
     * 600 dp or more) on Android 16 (API 36+) where orientation requests are ignored.
     */
    fun cannotTurn(
        inMultiWindowMode: Boolean,
        isDesktop: Boolean,
        smallestScreenWidthDp: Int,
        sdkInt: Int,
    ): Boolean = inMultiWindowMode || isDesktop || (sdkInt >= 36 && smallestScreenWidthDp >= 600)

    /**
     * Maps Android's `Configuration.fontScale` to Apple's `UIContentSizeCategory` rank (`1..12`),
     * where `4` is `UIContentSizeCategoryLarge` (Android default `1.0f`).
     */
    fun contentSizeCategory(fontScale: Float): Int =
        when {
            fontScale < 0.85f -> 1
            fontScale < 0.90f -> 2
            fontScale < 0.95f -> 3
            fontScale < 1.075f -> 4
            fontScale < 1.20f -> 5
            fontScale < 1.35f -> 6
            fontScale < 1.50f -> 7
            fontScale < 1.65f -> 8
            fontScale < 1.80f -> 9
            fontScale < 1.95f -> 10
            fontScale < 2.10f -> 11
            else -> 12
        }

    /**
     * Plain-Kotlin request-code table kept across activity rebuilds for `startActivityForResult`
     * and `requestPermissions`.
     */
    class PendingRequests<T>(
        private val firstCode: Int,
        private val maxCodes: Int,
    ) {
        private val pending = mutableMapOf<Int, T>()
        private var count = 0

        /** Allocates the next code for [value], returning the code and any evicted older entry. */
        fun allocate(value: T): Pair<Int, T?> {
            val code = firstCode + count++ % maxCodes
            val evicted = pending.put(code, value)
            return code to evicted
        }

        fun take(code: Int): T? = pending.remove(code)

        fun remove(code: Int): T? = pending.remove(code)

        fun entries(): List<Pair<Int, T>> = pending.entries.map { it.key to it.value }

        fun drainAll(): List<Pair<Int, T>> {
            val all = entries()
            pending.clear()
            return all
        }
    }

    /**
     * Reads the orientations a game declares from its `Info.plist`.
     *
     * Checks `~iphone`, then the plain key, then `~ipad` (for iPad-only games), then
     * `UIInterfaceOrientation`. Only iOS 6+ apps without `UIInterfaceOrientation` that declare both
     * upright and sideways start in [held] (or upright first) and rotate across shapes; all others
     * keep list order and lock to their starting side.
     */
    fun rules(
        info: Map<String, Any?>,
        held: Orientation? = null,
    ): Rules {
        val sdk = sdkMajor(info)
        val legacy = sdk != null && sdk <= 7
        val hasInitialKey = info["UIInterfaceOrientation"] != null
        val initial = (info["UIInterfaceOrientation"] as? String)?.let(::orientation)
        // The first list naming a real orientation wins; empty or unknown-only lists are skipped.
        val supported =
            listOf(
                "UISupportedInterfaceOrientations~iphone",
                "UISupportedInterfaceOrientations",
                "UISupportedInterfaceOrientations~ipad",
            ).asSequence()
                .mapNotNull { key -> (info[key] as? List<*>)?.mapNotNull { (it as? String)?.let(::orientation) } }
                .firstOrNull { it.isNotEmpty() }
                .orEmpty()
                .ifEmpty { listOfNotNull(initial) }
                .ifEmpty { listOf(Orientation.PORTRAIT) }
        val portraits = setOf(Orientation.PORTRAIT, Orientation.PORTRAIT_UPSIDE_DOWN)
        val bothSides = supported.any { it in portraits } && supported.any { it !in portraits }
        val modernSdk = sdk == null || sdk >= 6
        val crossShape = bothSides && !hasInitialKey && modernSdk
        val selected =
            if (crossShape) {
                held?.takeIf { it in supported }
                    ?: if (Orientation.PORTRAIT in supported) {
                        Orientation.PORTRAIT
                    } else {
                        Orientation.PORTRAIT_UPSIDE_DOWN
                    }
            } else {
                initial?.takeIf { it in supported } ?: supported.first()
            }
        val request =
            if (crossShape && (held == null || held in supported)) {
                if (Orientation.PORTRAIT_UPSIDE_DOWN in supported) {
                    Request.FULL_USER
                } else {
                    Request.USER
                }
            } else {
                // Android may only turn between the declared directions on the starting side.
                val sameSide = supported.filter { (it in portraits) == (selected in portraits) }.toSet()
                val upright = selected in portraits
                when {
                    upright && sameSide.size == 2 -> Request.SENSOR_PORTRAIT
                    upright && Orientation.PORTRAIT_UPSIDE_DOWN in sameSide -> Request.FIXED_PORTRAIT_UPSIDE_DOWN
                    upright -> Request.FIXED_PORTRAIT
                    sameSide.size == 2 -> Request.SENSOR_LANDSCAPE
                    Orientation.LANDSCAPE_LEFT in sameSide -> Request.FIXED_REVERSE_LANDSCAPE
                    else -> Request.FIXED_LANDSCAPE
                }
            }
        return Rules(legacy, selected, request, crossShape, supported.toSet())
    }

    private fun sdkMajor(info: Map<String, Any?>): Int? =
        (info["DTSDKName"] as? String)?.let(::major)
            ?: (info["DTPlatformVersion"] as? String)?.let(::major)

    private fun major(text: String): Int? = text.removePrefix("iphoneos").substringBefore('.').toIntOrNull()

    private fun orientation(name: String): Orientation? =
        when (name) {
            "UIInterfaceOrientationPortrait" -> Orientation.PORTRAIT
            "UIInterfaceOrientationPortraitUpsideDown" -> Orientation.PORTRAIT_UPSIDE_DOWN
            "UIInterfaceOrientationLandscapeRight" -> Orientation.LANDSCAPE_RIGHT
            "UIInterfaceOrientationLandscapeLeft" -> Orientation.LANDSCAPE_LEFT
            else -> null
        }
}
