package dev.saganak.engine

enum class ChecksumType(val algorithm: String, val hexLength: Int) {
    MD5("MD5", 32), SHA1("SHA-1", 40), SHA256("SHA-256", 64), SHA512("SHA-512", 128);

    companion object {
        /** Guesses the algorithm from the length of the given hex string. */
        fun guess(hex: String): ChecksumType? = entries.firstOrNull { it.hexLength == hex.trim().length }
    }
}
