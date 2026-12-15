package dev.saganak.engine

import java.io.InputStream
import java.security.MessageDigest

enum class ChecksumType(val algorithm: String, val hexLength: Int) {
    MD5("MD5", 32), SHA1("SHA-1", 40), SHA256("SHA-256", 64), SHA512("SHA-512", 128);

    companion object {
        /** Guesses the algorithm from the length of the given hex string. */
        fun guess(hex: String): ChecksumType? = entries.firstOrNull { it.hexLength == hex.trim().length }
    }
}

object Checksums {
    fun compute(input: InputStream, type: ChecksumType, onProgress: (Long) -> Unit = {}): String {
        val md = MessageDigest.getInstance(type.algorithm)
        val buf = ByteArray(256 * 1024)
        var total = 0L
        input.use {
            while (true) {
                val n = it.read(buf)
                if (n < 0) break
                md.update(buf, 0, n)
                total += n
                onProgress(total)
            }
        }
        return md.digest().joinToString("") { "%02x".format(it) }
    }

    fun matches(expected: String, actual: String): Boolean =
        expected.trim().equals(actual.trim(), ignoreCase = true)
}
