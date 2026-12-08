package dev.sargunv.domusd.data.auth

import java.security.SecureRandom
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PkceTest {
  @Test
  fun `challenge matches RFC 7636 appendix B`() {
    assertEquals(
      "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
      Pkce.challengeFor("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
    )
  }

  @Test
  fun `generated verifier is 43 unpadded base64url characters`() {
    val pkce = Pkce.generate(SecureRandom())
    assertEquals(43, pkce.verifier.length)
    assertTrue(pkce.verifier.all { it.isLetterOrDigit() || it == '-' || it == '_' })
    assertEquals(Pkce.challengeFor(pkce.verifier), pkce.challenge)
    assertNotEquals(pkce.verifier, Pkce.generate().verifier)
  }

  @Test
  fun `login url extends the server's public login_url with the redirect and challenge`() {
    val url =
      MobileSso.loginUrl("https://home.example.test/api/v1/auth/oidc/login", Pkce("v", "abc-_"))
    assertEquals(
      "https://home.example.test/api/v1/auth/oidc/login?redirect_uri=domusd%3A%2F%2Fauth%2Fcallback&code_challenge=abc-_",
      url,
    )
  }
}
