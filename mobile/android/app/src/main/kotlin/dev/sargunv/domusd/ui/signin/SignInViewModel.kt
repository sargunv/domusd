package dev.sargunv.domusd.ui.signin

import androidx.compose.foundation.text.input.TextFieldState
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
  /** Checking the server or trading the SSO code for a token. */
  val busy: Boolean = false,
  /** The login page is open in the browser; sign-in finishes when it calls back. */
  val awaitingBrowser: Boolean = false,
  val error: UiText? = null,
  /** A login page to open in a Custom Tab; cleared by [SignInViewModel.onBrowserOpened]. */
  val browserUrl: String? = null,
  /** The server is on the local network, which Android won't let us reach without permission. */
  val requestLocalNetwork: Boolean = false,
)

/**
 * Signs in with the server's SSO. Scoped to the sign-in screen, so nothing typed here outlives it;
 * the address and the PKCE verifier survive process death while the browser is open.
 */
@OptIn(SavedStateHandleSaveableApi::class)
class SignInViewModel(
  private val auth: AuthRepository,
  private val localNetwork: LocalNetwork,
  private val ssoCallbacks: MutableStateFlow<SsoCallback?>,
  private val savedState: SavedStateHandle,
) : ViewModel() {
  val serverUrlField by savedState.saveable(saver = TextFieldState.Saver) { TextFieldState() }

  private val _uiState =
    MutableStateFlow(SignInUiState(awaitingBrowser = savedState.contains(KEY_SSO_VERIFIER)))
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

  /**
   * Checks the server, then opens its SSO login page. A server running without any auth signs in
   * straight away; one with auth but no SSO can't be used from the app.
   */
  fun signIn() {
    val url = normalizeServerUrl(serverUrlField.text.toString())
    val state = _uiState.value
    // A second tap would replace the verifier the open login page was started with.
    if (url.isEmpty() || state.busy || state.awaitingBrowser) return
    submit {
      if (localNetwork.isBlocked(url)) {
        _uiState.update { it.copy(requestLocalNetwork = true) }
        return@submit
      }
      val status = auth.authStatus(url)
      val loginUrl = status.loginUrl
      when {
        status.oidcEnabled && loginUrl != null -> openLogin(url, loginUrl)
        auth.trySignInWithoutAuth(url) -> Unit
        else -> _uiState.update { it.copy(error = UiText.Res(R.string.sso_not_configured)) }
      }
    }
  }

  /** Stops waiting for the browser; a callback that still arrives is ignored. */
  fun cancelSso() {
    savedState.remove<String>(KEY_SSO_SERVER)
    savedState.remove<String>(KEY_SSO_VERIFIER)
    _uiState.update { it.copy(awaitingBrowser = false, browserUrl = null) }
  }

  /** The prompt is showing; cleared so a recomposition (e.g. rotation) doesn't show it again. */
  fun onLocalNetworkRequested() {
    _uiState.update { it.copy(requestLocalNetwork = false) }
  }

  /** The answer to the local network permission prompt; signs in again once it's granted. */
  fun onLocalNetworkResult(granted: Boolean) {
    _uiState.update {
      it.copy(
        requestLocalNetwork = false,
        error = if (granted) null else UiText.Res(R.string.local_network_denied),
      )
    }
    if (granted) signIn()
  }

  fun onBrowserOpened() {
    _uiState.update { it.copy(browserUrl = null) }
  }

  fun onNoBrowser() {
    cancelSso()
    _uiState.update { it.copy(error = UiText.Res(R.string.sso_no_browser)) }
  }

  private fun openLogin(serverUrl: String, loginUrl: String) {
    val pkce = Pkce.generate()
    savedState[KEY_SSO_SERVER] = serverUrl
    savedState[KEY_SSO_VERIFIER] = pkce.verifier
    _uiState.update {
      it.copy(browserUrl = MobileSso.loginUrl(loginUrl, pkce), awaitingBrowser = true)
    }
  }

  private fun completeSso(callback: SsoCallback) {
    val serverUrl = savedState.get<String>(KEY_SSO_SERVER)
    val verifier = savedState.get<String>(KEY_SSO_VERIFIER)
    // Not waiting (cancelled, or a stale link): nothing to finish.
    if (serverUrl == null || verifier == null) return
    savedState.remove<String>(KEY_SSO_SERVER)
    savedState.remove<String>(KEY_SSO_VERIFIER)
    _uiState.update { it.copy(awaitingBrowser = false) }
    when {
      callback.error != null ->
        _uiState.update {
          it.copy(error = UiText.Res(R.string.sso_failed, listOf(callback.error)))
        }
      callback.code == null ->
        _uiState.update { it.copy(error = UiText.Res(R.string.sso_interrupted)) }
      else ->
        submit {
          auth.completeSso(serverUrl, callback.code, Pkce(verifier, Pkce.challengeFor(verifier)))
        }
    }
  }

  /** Runs one request at a time, showing progress and its error. */
  private fun submit(block: suspend () -> Unit) {
    if (_uiState.value.busy) return
    _uiState.update { it.copy(busy = true, error = null) }
    viewModelScope.launch {
      try {
        block()
      } catch (e: ApiException) {
        _uiState.update { it.copy(error = e.toUiText()) }
      } finally {
        _uiState.update { it.copy(busy = false) }
      }
    }
  }

  companion object {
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
