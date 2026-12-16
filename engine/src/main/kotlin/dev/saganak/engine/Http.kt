package dev.saganak.engine

/** Browser identities offered in settings. */
object Http {
    const val ANDROID_USER_AGENT =
        "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Mobile Safari/537.36"
    const val WINDOWS_USER_AGENT =
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36"

    /** For servers that cut connections carrying a browser identity but not shaking hands like a browser. */
    const val NEUTRAL_USER_AGENT = "Saganak"

    /** Used when no default is chosen in settings; on desktop it becomes the Windows identity. */
    @Volatile var platformUserAgent = ANDROID_USER_AGENT
}
