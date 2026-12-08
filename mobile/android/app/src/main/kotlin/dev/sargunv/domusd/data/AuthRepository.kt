package dev.sargunv.domusd.data

import android.os.Build
import dev.sargunv.domusd.api.client.ApiConfiguration
import dev.sargunv.domusd.api.client.ApiV1AuthOidcMobileExchangeClient
import dev.sargunv.domusd.api.client.ApiV1AuthStatusClient
import dev.sargunv.domusd.api.models.AuthStatusResponse
import dev.sargunv.domusd.api.models.MobileOidcExchangeRequest
import dev.sargunv.domusd.data.auth.Pkce
import io.ktor.client.HttpClient
import io.ktor.http.Url
import java.net.InetAddress
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/** Whether the app has a server to talk to. */
sealed interface AuthState {
  data object Loading : AuthState

  data object SignedOut : AuthState

  data class SignedIn(val api: DomusdApi) : AuthState
}

/**
 * Signs in and out, and hands out a [DomusdApi] for the current session. [scope] is the app's: work
 * started here outlives any screen.
 */
class AuthRepository(
  private val http: HttpClient,
  private val credentials: CredentialStore,
  private val scope: CoroutineScope,
) {
  val state: StateFlow<AuthState> =
    credentials.session
      .distinctUntilChanged()
      .map { session ->
        session?.let { AuthState.SignedIn(DomusdApi(it, http, onUnauthorized = { expire(it) })) }
          ?: AuthState.SignedOut
      }
      .stateIn(scope, SharingStarted.Eagerly, AuthState.Loading)

  suspend fun lastServerUrl(): String? = credentials.lastServerUrl.first()

  /** The server's unauthenticated sign-in options; also proves the URL is a domusd. */
  suspend fun authStatus(serverUrl: String): AuthStatusResponse =
    ApiV1AuthStatusClient(http).getAuthStatus(ApiConfiguration(basePath = serverUrl)).getOrThrow()

  /**
   * Signs in to a server that runs without auth, where `/auth/me` answers without a token. Returns
   * false when the server wants credentials.
   */
  suspend fun trySignInWithoutAuth(serverUrl: String): Boolean {
    val session = Session(serverUrl, token = null)
    try {
      DomusdApi(session, http).me()
    } catch (e: ApiException) {
      if (e.status == 401 || e.status == 403) return false
      throw e
    }
    credentials.save(session)
    return true
  }

  /** Completes SSO: trades the callback's one-time code for a bearer token owned by the user. */
  suspend fun completeSso(serverUrl: String, code: String, pkce: Pkce) {
    val response =
      ApiV1AuthOidcMobileExchangeClient(http)
        .exchangeMobileOidc(
          MobileOidcExchangeRequest(
            code = code,
            codeVerifier = pkce.verifier,
            deviceName = Build.MODEL,
          ),
          ApiConfiguration(basePath = serverUrl),
        )
        .getOrThrow()
    credentials.save(Session(serverUrl, response.token))
  }

  /**
   * Forgets the session at once, then revokes its key on the server when it's one SSO issued to
   * this device. The server call is best effort so sign-out still works offline; it rejects
   * admin-made keys, which stay valid until revoked under API keys.
   */
  fun signOut() {
    val session = (state.value as? AuthState.SignedIn)?.api?.session
    scope.launch { credentials.signOut() }
    if (session?.token != null) {
      scope.launch {
        withTimeoutOrNull(LOGOUT_TIMEOUT_MS) {
          try {
            DomusdApi(session, http).logout()
          } catch (_: ApiException) {}
        }
      }
    }
  }

  /** The server rejected [session]'s key: sign out locally, unless it's already been replaced. */
  private fun expire(session: Session) {
    if ((state.value as? AuthState.SignedIn)?.api?.session == session) {
      scope.launch { credentials.signOut() }
    }
  }

  private companion object {
    const val LOGOUT_TIMEOUT_MS = 5_000L
  }
}

/**
 * Accepts what a user types as a server address and drops trailing slashes. Without a scheme it
 * picks `https://`, except for hosts that can only be on the LAN (`localhost`, loopback, private
 * and link-local IP literals, `.local` and single-label names), which homes usually serve over
 * plain `http://`. An explicit scheme is kept as typed.
 */
fun normalizeServerUrl(input: String): String {
  val trimmed = input.trim().trimEnd('/')
  if (trimmed.isEmpty()) return trimmed
  if (Regex("^[a-zA-Z][a-zA-Z0-9+.-]*://").containsMatchIn(trimmed)) return trimmed
  val scheme = if (isLanOnlyHost(hostOf(trimmed))) "http" else "https"
  return "$scheme://$trimmed"
}

/** The host of a scheme-less address, parsed the way the client will connect to it. */
private fun hostOf(address: String): String = runCatching {
  Url("http://$address").host
}
  .getOrDefault("")
  .trim('[', ']')
  .trimEnd('.')

private fun isLanOnlyHost(rawHost: String): Boolean {
  val host = rawHost.lowercase()
  if (host == "localhost" || host.endsWith(".local")) return true
  // Single-label names (no dots) that start with a letter, so numeric spellings like
  // `134744072` or `0x08080808` still get https.
  if (Regex("^[a-z][a-z0-9-]*$").matches(host)) return true
  if (host.contains(':')) {
    // An IPv6 literal, which parses without a DNS lookup.
    val address = runCatching { InetAddress.getByName(host) }.getOrNull() ?: return false
    val first = address.address[0].toInt() and 0xff
    return address.isLoopbackAddress || address.isLinkLocalAddress || first and 0xfe == 0xfc
  }
  val octets =
    Regex("^(\\d{1,3})\\.(\\d{1,3})\\.(\\d{1,3})\\.(\\d{1,3})$")
      .find(host)
      ?.groupValues
      ?.drop(1)
      ?.map { it.toInt() } ?: return false
  if (octets.any { it > 255 }) return false
  val (a, b) = octets
  return a == 10 ||
    a == 127 ||
    (a == 172 && b in 16..31) ||
    (a == 192 && b == 168) ||
    (a == 169 && b == 254)
}
