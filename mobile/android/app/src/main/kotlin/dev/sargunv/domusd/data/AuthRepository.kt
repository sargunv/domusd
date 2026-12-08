package dev.sargunv.domusd.data

import android.os.Build
import dev.sargunv.domusd.api.client.ApiConfiguration
import dev.sargunv.domusd.api.client.ApiV1AuthOidcMobileExchangeClient
import dev.sargunv.domusd.api.client.ApiV1AuthStatusClient
import dev.sargunv.domusd.api.models.AuthStatusResponse
import dev.sargunv.domusd.api.models.MobileOidcExchangeRequest
import dev.sargunv.domusd.data.auth.Pkce
import io.ktor.client.HttpClient
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.withTimeoutOrNull

/** Whether the app has a server to talk to. */
sealed interface AuthState {
  data object Loading : AuthState

  data object SignedOut : AuthState

  data class SignedIn(val api: DomusdApi) : AuthState
}

/** Signs in and out, and hands out a [DomusdApi] for the current session. */
class AuthRepository(
  private val http: HttpClient,
  private val credentials: CredentialStore,
  scope: CoroutineScope,
) {
  val state: StateFlow<AuthState> =
    credentials.session
      .distinctUntilChanged()
      .map { session ->
        session?.let { AuthState.SignedIn(DomusdApi(it, http)) } ?: AuthState.SignedOut
      }
      .stateIn(scope, SharingStarted.Eagerly, AuthState.Loading)

  suspend fun lastServerUrl(): String? = credentials.lastServerUrl.first()

  /** The server's unauthenticated sign-in options; also proves the URL is a domusd. */
  suspend fun authStatus(serverUrl: String): AuthStatusResponse =
    ApiV1AuthStatusClient(http).getAuthStatus(ApiConfiguration(basePath = serverUrl)).getOrThrow()

  /**
   * Signs in with an API key, or with no key for servers that run without auth. The key is checked
   * against `/auth/me` before it is saved.
   */
  suspend fun signIn(serverUrl: String, token: String?) {
    val session = Session(serverUrl, token?.takeIf { it.isNotBlank() })
    DomusdApi(session, http).me()
    credentials.save(session)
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
   * Revokes the session's key on the server when it's one SSO issued to this device, then forgets
   * it. The server call is best effort so sign-out still works offline; it rejects admin-made keys,
   * which stay valid until revoked under API keys.
   */
  suspend fun signOut() {
    val api = (state.value as? AuthState.SignedIn)?.api
    if (api?.session?.token != null) {
      withTimeoutOrNull(LOGOUT_TIMEOUT_MS) { runCatching { api.logout() } }
    }
    credentials.signOut()
  }

  private companion object {
    const val LOGOUT_TIMEOUT_MS = 5_000L
  }
}

/**
 * Accepts what a user types as a server address: adds `http://` when no scheme is given (most homes
 * serve domusd on the LAN without TLS) and drops trailing slashes.
 */
fun normalizeServerUrl(input: String): String {
  val trimmed = input.trim().trimEnd('/')
  if (trimmed.isEmpty()) return trimmed
  return if (Regex("^[a-zA-Z][a-zA-Z0-9+.-]*://").containsMatchIn(trimmed)) trimmed
  else "http://$trimmed"
}
