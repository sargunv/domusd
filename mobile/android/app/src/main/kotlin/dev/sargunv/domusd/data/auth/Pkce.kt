package dev.sargunv.domusd.data.auth

import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64

/** An RFC 7636 PKCE verifier and its S256 challenge. */
data class Pkce(val verifier: String, val challenge: String) {
  companion object {
    private val base64Url = Base64.getUrlEncoder().withoutPadding()

    /** A fresh pair with a 256-bit verifier (43 base64url characters). */
    fun generate(random: SecureRandom = SecureRandom()): Pkce {
      val verifier = base64Url.encodeToString(ByteArray(32).also(random::nextBytes))
      return Pkce(verifier, challengeFor(verifier))
    }

    /** `BASE64URL(SHA256(ASCII(verifier)))`, without padding. */
    fun challengeFor(verifier: String): String =
      base64Url.encodeToString(
        MessageDigest.getInstance("SHA-256").digest(verifier.toByteArray(Charsets.US_ASCII)),
      )
  }
}
