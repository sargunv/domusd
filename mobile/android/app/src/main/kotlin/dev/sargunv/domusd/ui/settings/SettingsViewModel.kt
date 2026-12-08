package dev.sargunv.domusd.ui.settings

import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider.AndroidViewModelFactory.Companion.APPLICATION_KEY
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import dev.sargunv.domusd.DomusdApplication
import dev.sargunv.domusd.api.models.AuthPrincipal
import dev.sargunv.domusd.api.models.HealthResponse
import dev.sargunv.domusd.data.ApiException
import dev.sargunv.domusd.data.AuthRepository
import dev.sargunv.domusd.data.DomusdApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class SettingsUiState(
  val serverUrl: String,
  val user: AuthPrincipal? = null,
  val health: HealthResponse? = null,
)

class SettingsViewModel(private val api: DomusdApi, private val auth: AuthRepository) :
  ViewModel() {
  private val _uiState = MutableStateFlow(SettingsUiState(serverUrl = api.session.serverUrl))
  val uiState: StateFlow<SettingsUiState> = _uiState.asStateFlow()

  init {
    viewModelScope.launch {
      try {
        val me = api.me()
        _uiState.update { it.copy(user = me) }
      } catch (_: ApiException) {}
    }
    viewModelScope.launch {
      try {
        val health = api.health()
        _uiState.update { it.copy(health = health) }
      } catch (_: ApiException) {}
    }
  }

  fun signOut() = auth.signOut()

  companion object {
    fun factory(api: DomusdApi) = viewModelFactory {
      initializer {
        SettingsViewModel(
          api,
          (this[APPLICATION_KEY] as DomusdApplication).container.authRepository,
        )
      }
    }
  }
}
