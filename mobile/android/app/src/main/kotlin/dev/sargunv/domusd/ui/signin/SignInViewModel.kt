package dev.sargunv.domusd.ui.signin

import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.createSavedStateHandle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import dev.sargunv.domusd.DomusdApplication
import dev.sargunv.domusd.SsoCallback
import dev.sargunv.domusd.data.ApiException
import dev.sargunv.domusd.data.AuthRepository
import dev.sargunv.domusd.data.auth.MobileSso
import dev.sargunv.domusd.data.auth.Pkce
import dev.sargunv.domusd.data.normalizeServerUrl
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
  val error: String? = null,
  /** A login page to open in a Custom Tab; cleared by [SignInViewModel.onBrowserOpened]. */
  val browserUrl: String? = null,
) {
  enum class Step {
    Server,
    Credentials,
  }
}

class SignInViewModel(
  private val auth: AuthRepository,
  private val ssoCallbacks: MutableStateFlow<SsoCallback?>,
  private val savedState: SavedStateHandle,
) : ViewModel() {
  val serverUrlField = TextFieldState()
  val apiKeyField = TextFieldState()

  private val _uiState = MutableStateFlow(SignInUiState())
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
    run {
      val status = auth.authStatus(url)
      if (!status.oidcEnabled && trySignInWithoutKey(url)) return@run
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

  fun changeServer() {
    _uiState.update { SignInUiState(step = SignInUiState.Step.Server) }
  }

  fun signInWithApiKey() {
    val key = apiKeyField.text.toString().trim()
    if (key.isEmpty()) return
    run { auth.signIn(_uiState.value.serverUrl, key) }
  }

  /** Starts SSO; the PKCE verifier survives process death while the browser is open. */
  fun signInWithSso() {
    val serverUrl = _uiState.value.serverUrl
    val loginUrl = _uiState.value.loginUrl
    if (loginUrl == null) {
      _uiState.update { it.copy(error = "This server didn't say where to sign in.") }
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

  private fun completeSso(callback: SsoCallback) {
    val serverUrl = savedState.get<String>(KEY_SSO_SERVER)
    val verifier = savedState.get<String>(KEY_SSO_VERIFIER)
    savedState.remove<String>(KEY_SSO_SERVER)
    savedState.remove<String>(KEY_SSO_VERIFIER)
    _uiState.update { it.copy(awaitingBrowser = false) }
    when {
      callback.error != null ->
        _uiState.update { it.copy(error = "Sign-in failed: ${callback.error}") }
      callback.code == null || serverUrl == null || verifier == null ->
        _uiState.update { it.copy(error = "Sign-in was interrupted. Try again.") }
      else ->
        run {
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

  private fun run(block: suspend () -> Unit) {
    viewModelScope.launch {
      _uiState.update { it.copy(busy = true, error = null) }
      try {
        block()
      } catch (e: ApiException) {
        val message =
          if (e.isUnauthorized) "That key wasn't accepted. Check it and try again." else e.message
        _uiState.update { it.copy(error = message) }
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
        SignInViewModel(container.authRepository, container.ssoCallbacks, createSavedStateHandle())
      }
    }
  }
}
