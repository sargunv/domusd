package dev.sargunv.domusd.ui.steward

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import dev.sargunv.domusd.api.models.AgentSessionSummary
import dev.sargunv.domusd.data.ApiException
import dev.sargunv.domusd.data.DomusdApi
import dev.sargunv.domusd.ui.UiText
import dev.sargunv.domusd.ui.toUiText
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class SessionsUiState(
  val sessions: List<AgentSessionSummary> = emptyList(),
  /** Null until the server says; false when no agent model is configured. */
  val agentEnabled: Boolean? = null,
  val loading: Boolean = true,
  val creating: Boolean = false,
  /** The last failure; shown in place of an empty list, or once in a snackbar. */
  val error: UiText? = null,
  /** A conversation just created, to open; cleared by [SessionsViewModel.onCreatedOpened]. */
  val createdSessionId: String? = null,
)

class SessionsViewModel(private val api: DomusdApi) : ViewModel() {
  private val _uiState = MutableStateFlow(SessionsUiState())
  val uiState: StateFlow<SessionsUiState> = _uiState.asStateFlow()

  /** The newest refresh; an older one still in flight could land after it, so it's cancelled. */
  private var refreshJob: Job? = null

  init {
    viewModelScope.launch { api.agentSessionChanges.collect { refresh() } }
  }

  fun refresh() {
    refreshJob?.cancel()
    refreshJob = viewModelScope.launch {
      val status = async {
        try {
          api.agentStatus()
        } catch (_: ApiException) {
          null
        }
      }
      val sessions =
        try {
          api.agentSessions().sortedByDescending { it.updatedAt }
        } catch (e: ApiException) {
          val enabled = status.await()?.enabled
          _uiState.update {
            it.copy(
              loading = false,
              error = e.toUiText(),
              agentEnabled = enabled ?: it.agentEnabled,
            )
          }
          return@launch
        }
      // A failed status check keeps what the server said last.
      val enabled = status.await()?.enabled
      _uiState.update {
        it.copy(
          sessions = sessions,
          agentEnabled = enabled ?: it.agentEnabled,
          loading = false,
          error = null,
        )
      }
    }
  }

  /** Starts an empty conversation; [SessionsUiState.createdSessionId] says which to open. */
  fun newConversation() {
    if (_uiState.value.creating) return
    _uiState.update { it.copy(creating = true) }
    viewModelScope.launch {
      try {
        val id = api.createAgentSession().id
        _uiState.update { it.copy(createdSessionId = id) }
        refresh()
      } catch (e: ApiException) {
        _uiState.update { it.copy(error = e.toUiText()) }
      } finally {
        _uiState.update { it.copy(creating = false) }
      }
    }
  }

  fun onCreatedOpened() {
    _uiState.update { it.copy(createdSessionId = null) }
  }

  fun errorShown() {
    _uiState.update { it.copy(error = null) }
  }

  companion object {
    fun factory(api: DomusdApi) = viewModelFactory { initializer { SessionsViewModel(api) } }
  }
}
