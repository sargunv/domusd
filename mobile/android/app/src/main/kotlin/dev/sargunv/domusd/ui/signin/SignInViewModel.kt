package dev.sargunv.domusd.ui.signin

import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.createSavedStateHandle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.SavedStateHandleSaveableApi
import androidx.lifecycle.viewmodel.compose.saveable
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import dev.sargunv.domusd.DomusdApplication
import dev.sargunv.domusd.R
import dev.sargunv.domusd.SsoCallback
import dev.sargunv.domusd.data.ApiException
import dev.sargunv.domusd.data.AuthRepository
import dev.sargunv.domusd.data.LocalNetwork
import dev.sargunv.domusd.data.auth.MobileSso
import dev.sargunv.domusd.data.auth.Pkce
import dev.sargunv.domusd.data.normalizeServerUrl
import dev.sargunv.domusd.ui.UiText
import dev.sargunv.domusd.ui.toUiText
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class SignInUiState(
  val step: Step = Step.Server,
  /** The server being signed in to, once [Step.Credentials] is reached. */
  val serverUrl: String = "",
  val oidcEnabled: Boolean = false,
  /** The server's absolute `login_url` on its public origin, when SSO is configured. */
  val loginUrl: String? = null,
  val busy: Boolean = false,
  val awaitingBrowser: Boolean = false,
  val error: UiText? = null,
  /** A login page to open in a Custom Tab; cleared by [SignInViewModel.onBrowserOpened]. */
  val browserUrl: String? = null,
  /** The server is on the local network, which Android won't let us reach without permission. */
  val requestLocalNetwork: Boolean = false,
) {
  enum class Step {
    Server,
    Credentials,
  }
}

/**
 * Scoped to the sign-in screen, so nothing typed here outlives it. The step and server survive
 * process death (e.g. while the SSO browser is open); the API key never leaves memory.
 */
@OptIn(SavedStateHandleSaveableApi::class)
class SignInViewModel(
  private val auth: AuthRepository,
  private val localNetwork: LocalNetwork,
  private val ssoCallbacks: MutableStateFlow<SsoCallback?>,
  private val savedState: SavedStateHandle,
) : ViewModel() {
  val serverUrlField by savedState.saveable(saver = TextFieldState.Saver) { TextFieldState() }
  val apiKeyField = TextFieldState()

  private val _uiState =
    MutableStateFlow(
      savedState.get<String>(KEY_SERVER)?.let { server ->
        SignInUiState(
          step = SignInUiState.Step.Credentials,
          serverUrl = server,
          oidcEnabled = savedState[KEY_OIDC] ?: false,
          loginUrl = savedState[KEY_LOGIN_URL],
        )
      } ?: SignInUiState(),
    )
  val uiState: StateFlow<SignInUiState> = _uiState.asStateFlow()

  init {
    viewModelScope.launch {
      auth.lastServerUrl()?.let {
        if (serverUrlField.text.isEmpty()) serverUrlField.setTextAndPlaceCursorAtEnd(it)
      }
    }
    viewModelScope.launch {
      ssoCallbacks.filterNotNull().collect { callback ->
        ssoCallbacks.value = null
        completeSso(callback)
      }
    }
  }

  /** Checks the address and learns how this server signs people in. */
  fun connect() {
    val url = normalizeServerUrl(serverUrlField.text.toString())
    if (url.isEmpty()) return
    submit {
      if (localNetwork.isBlocked(url)) {
        _uiState.update { it.copy(requestLocalNetwork = true) }
        return@submit
      }
      val status = auth.authStatus(url)
      if (!status.oidcEnabled && trySignInWithoutKey(url)) return@submit
      savedState[KEY_SERVER] = url
      savedState[KEY_OIDC] = status.oidcEnabled
      savedState[KEY_LOGIN_URL] = status.loginUrl
      _uiState.update {
        it.copy(
          step = SignInUiState.Step.Credentials,
          serverUrl = url,
          oidcEnabled = status.oidcEnabled,
          loginUrl = status.loginUrl,
        )
      }
    }
  }

  /** The prompt is showing; cleared so a recomposition (e.g. rotation) doesn't show it again. */
  fun onLocalNetworkRequested() {
    _uiState.update { it.copy(requestLocalNetwork = false) }
  }

  /** The answer to the local network permission prompt; connects again once it's granted. */
  fun onLocalNetworkResult(granted: Boolean) {
    _uiState.update {
      it.copy(
        requestLocalNetwork = false,
        error = if (granted) null else UiText.Res(R.string.local_network_denied),
      )
    }
    if (granted) connect()
  }

  /** Back to the address; forgets the key and any SSO sign-in in progress. */
  fun changeServer() {
    listOf(KEY_SERVER, KEY_OIDC, KEY_LOGIN_URL, KEY_SSO_SERVER, KEY_SSO_VERIFIER).forEach {
      savedState.remove<Any>(it)
    }
    apiKeyField.clearText()
    _uiState.value = SignInUiState()
  }

  fun signInWithApiKey() {
    val key = apiKeyField.text.toString().trim()
    if (key.isEmpty()) return
    submit { auth.signIn(_uiState.value.serverUrl, key) }
  }

  /** Starts SSO; the PKCE verifier survives process death while the browser is open. */
  fun signInWithSso() {
    // A second tap would replace the verifier the open login page was started with.
    if (_uiState.value.busy || _uiState.value.browserUrl != null) return
    val serverUrl = _uiState.value.serverUrl
    val loginUrl = _uiState.value.loginUrl
    if (loginUrl == null) {
      _uiState.update { it.copy(error = UiText.Res(R.string.sso_no_login_url)) }
      return
    }
    val pkce = Pkce.generate()
    savedState[KEY_SSO_SERVER] = serverUrl
    savedState[KEY_SSO_VERIFIER] = pkce.verifier
    _uiState.update {
      it.copy(
        browserUrl = MobileSso.loginUrl(loginUrl, pkce),
        awaitingBrowser = true,
        error = null,
      )
    }
  }

  fun onBrowserOpened() {
    _uiState.update { it.copy(browserUrl = null) }
  }

  fun onNoBrowser() {
    savedState.remove<String>(KEY_SSO_SERVER)
    savedState.remove<String>(KEY_SSO_VERIFIER)
    _uiState.update {
      it.copy(
        browserUrl = null,
        awaitingBrowser = false,
        error = UiText.Res(R.string.sso_no_browser),
      )
    }
  }

  /** Back from the browser without a callback: stop waiting (a late callback still completes). */
  fun onResume() {
    if (_uiState.value.browserUrl == null) _uiState.update { it.copy(awaitingBrowser = false) }
  }

  private fun completeSso(callback: SsoCallback) {
    val serverUrl = savedState.get<String>(KEY_SSO_SERVER)
    val verifier = savedState.get<String>(KEY_SSO_VERIFIER)
    savedState.remove<String>(KEY_SSO_SERVER)
    savedState.remove<String>(KEY_SSO_VERIFIER)
    _uiState.update { it.copy(awaitingBrowser = false) }
    when {
      callback.error != null ->
        _uiState.update {
          it.copy(error = UiText.Res(R.string.sso_failed, listOf(callback.error)))
        }
      callback.code == null || serverUrl == null || verifier == null ->
        _uiState.update { it.copy(error = UiText.Res(R.string.sso_interrupted)) }
      else ->
        submit {
          auth.completeSso(serverUrl, callback.code, Pkce(verifier, Pkce.challengeFor(verifier)))
        }
    }
  }

  /** Servers with no auth configured answer `/auth/me` without a token. */
  private suspend fun trySignInWithoutKey(url: String): Boolean =
    try {
      auth.signIn(url, token = null)
      true
    } catch (e: ApiException) {
      if (e.status == 401 || e.status == 403) false else throw e
    }

  /** Runs one request at a time, showing progress and its error. */
  private fun submit(block: suspend () -> Unit) {
    if (_uiState.value.busy) return
    _uiState.update { it.copy(busy = true, error = null) }
    viewModelScope.launch {
      try {
        block()
      } catch (e: ApiException) {
        val error = if (e.isUnauthorized) UiText.Res(R.string.key_rejected) else e.toUiText()
        _uiState.update { it.copy(error = error) }
      } finally {
        _uiState.update { it.copy(busy = false) }
      }
    }
  }

  companion object {
    private const val KEY_SERVER = "server"
    private const val KEY_OIDC = "oidc"
    private const val KEY_LOGIN_URL = "login_url"
    private const val KEY_SSO_SERVER = "sso_server"
    private const val KEY_SSO_VERIFIER = "sso_verifier"

    val Factory = viewModelFactory {
      initializer {
        val container = (this[APPLICATION_KEY] as DomusdApplication).container
        SignInViewModel(
          container.authRepository,
          container.localNetwork,
          container.ssoCallbacks,
          createSavedStateHandle(),
        )
      }
    }
  }
}
