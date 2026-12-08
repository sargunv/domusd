package dev.sargunv.domusd.ui.steward

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import dev.sargunv.domusd.api.models.AgentSessionSummary
import dev.sargunv.domusd.data.ApiException
import dev.sargunv.domusd.data.DomusdApi
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.onStart
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class SessionsUiState(
  val sessions: List<AgentSessionSummary> = emptyList(),
  /** Null until the server says; false when no agent model is configured. */
  val agentEnabled: Boolean? = null,
  val loading: Boolean = true,
  val creating: Boolean = false,
  val error: String? = null,
)

class SessionsViewModel(private val api: DomusdApi) : ViewModel() {
  private val state = MutableStateFlow(SessionsUiState())

  /** Refetched whenever the list comes back into view. */
  val uiState: StateFlow<SessionsUiState> =
    state
      .onStart { refresh() }
      .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), state.value)

  fun refresh() {
    viewModelScope.launch {
      val status = async { runCatching { api.agentStatus() }.getOrNull() }
      try {
        val sessions = api.agentSessions().sortedByDescending { it.updatedAt }
        state.update {
          it.copy(
            sessions = sessions,
            agentEnabled = status.await()?.enabled,
            loading = false,
            error = null,
          )
        }
      } catch (e: ApiException) {
        state.update {
          it.copy(loading = false, error = e.message, agentEnabled = status.await()?.enabled)
        }
      }
    }
  }

  /** Starts an empty conversation and hands its id to [onCreated]. */
  fun newConversation(onCreated: (String) -> Unit) {
    if (state.value.creating) return
    state.update { it.copy(creating = true) }
    viewModelScope.launch {
      try {
        onCreated(api.createAgentSession().id)
      } catch (e: ApiException) {
        state.update { it.copy(error = e.message) }
      } finally {
        state.update { it.copy(creating = false) }
      }
    }
  }

  companion object {
    fun factory(api: DomusdApi) = viewModelFactory { initializer { SessionsViewModel(api) } }
  }
}
