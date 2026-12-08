// Decides how an iPhone game's screen is turned and sized, from the orientation the game asks for.
// Used by IosGameActivity.kt. Uses nothing else (plain Kotlin, no Android calls).
// Main parts: Orientation and Request (the choices), Rules (what the game wants), and rules (reads them).

package dev.braxten.gamebridge

object IphoneScreen {
    enum class Orientation {
        PORTRAIT,
        PORTRAIT_UPSIDE_DOWN,
        LANDSCAPE_RIGHT,
        LANDSCAPE_LEFT,
    }

    enum class Request {
        FIXED_PORTRAIT,
        FIXED_PORTRAIT_UPSIDE_DOWN,
        SENSOR_PORTRAIT,
        FIXED_LANDSCAPE,
        FIXED_REVERSE_LANDSCAPE,
        SENSOR_LANDSCAPE,
    }

    data class Rules(
        val legacy: Boolean,
        val orientation: Orientation,
        val request: Request,
    ) {
        fun surfaceReady(
            width: Int,
            height: Int,
        ): Boolean =
            when (request) {
                Request.FIXED_PORTRAIT, Request.FIXED_PORTRAIT_UPSIDE_DOWN, Request.SENSOR_PORTRAIT -> height >= width
                Request.FIXED_LANDSCAPE, Request.FIXED_REVERSE_LANDSCAPE, Request.SENSOR_LANDSCAPE -> width >= height
            }
    }

    /**
     * Reads the orientations a game declares (`~iphone`, then the plain key, then `~ipad` for
     * iPad-only games, then `UIInterfaceOrientation`), for old and new games alike. Like iOS, a
     * game that declares none starts upright.
     */
    fun rules(info: Map<String, Any?>): Rules {
        val legacy = legacy(info)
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
        val selected = initial?.takeIf { it in supported } ?: supported.first()
        val portraits = setOf(Orientation.PORTRAIT, Orientation.PORTRAIT_UPSIDE_DOWN)
        // Android may only turn between the declared directions on the starting side.
        val sameSide = supported.filter { (it in portraits) == (selected in portraits) }.toSet()
        val upright = selected in portraits
        val request =
            when {
                upright && sameSide.size == 2 -> Request.SENSOR_PORTRAIT
                upright && Orientation.PORTRAIT_UPSIDE_DOWN in sameSide -> Request.FIXED_PORTRAIT_UPSIDE_DOWN
                upright -> Request.FIXED_PORTRAIT
                sameSide.size == 2 -> Request.SENSOR_LANDSCAPE
                Orientation.LANDSCAPE_LEFT in sameSide -> Request.FIXED_REVERSE_LANDSCAPE
                else -> Request.FIXED_LANDSCAPE
            }
        return Rules(legacy, selected, request)
    }

    private fun legacy(info: Map<String, Any?>): Boolean {
        val sdk =
            (info["DTSDKName"] as? String)?.let(::major)
                ?: (info["DTPlatformVersion"] as? String)?.let(::major)
        return sdk != null && sdk <= 7
    }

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
