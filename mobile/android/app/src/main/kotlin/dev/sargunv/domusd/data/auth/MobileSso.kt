package dev.sargunv.domusd.data.auth

import io.ktor.http.URLBuilder

/**
 * The server's mobile SSO handshake:
 * 1. Open [loginUrl] in a Custom Tab with a PKCE challenge.
 * 2. The server redirects to [REDIRECT_URI] with a one-time `code`.
 * 3. `POST /api/v1/auth/oidc/mobile/exchange` trades the code and verifier for a bearer token.
 */
object MobileSso {
  const val REDIRECT_URI = "domusd://auth/callback"

  /**
   * Adds the redirect and challenge to the server's `login_url` from `/auth/status`. That URL is on
   * the server's public origin, which can differ from the address the user typed; login must start
   * there so the transaction cookie lands on the host the IdP calls back to.
   */
  fun loginUrl(serverLoginUrl: String, pkce: Pkce): String =
    URLBuilder(serverLoginUrl)
      .apply {
        parameters.append("redirect_uri", REDIRECT_URI)
        parameters.append("code_challenge", pkce.challenge)
      }
      .buildString()
}
