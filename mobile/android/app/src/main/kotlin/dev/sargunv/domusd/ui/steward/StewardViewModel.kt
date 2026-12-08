package dev.sargunv.domusd.ui.steward

import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.createSavedStateHandle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.SavedStateHandleSaveableApi
import androidx.lifecycle.viewmodel.compose.saveable
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import dev.sargunv.domusd.R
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

data class StewardUiState(
  val sessions: List<AgentSessionSummary> = emptyList(),
  /** Null until the server says; false when no agent model is configured. */
  val agentEnabled: Boolean? = null,
  val loading: Boolean = true,
  /** Why the conversations couldn't load; shown in place of the steward when there are none. */
  val loadError: UiText? = null,
  /** A transient failure for a snackbar; cleared by [StewardViewModel.messageShown]. */
  val message: UiText? = null,
  /** The open conversation, or null for a new one. */
  val selectedId: String? = null,
  /** Creating a conversation for the first message typed into a new one. */
  val starting: Boolean = false,
)

/**
 * The steward tab: which conversation is open, the history of past ones, and starting new ones.
 * Each open conversation has its own [ChatViewModel].
 */
@OptIn(SavedStateHandleSaveableApi::class)
class StewardViewModel(private val api: DomusdApi, private val savedState: SavedStateHandle) :
  ViewModel() {
  /** The draft of a conversation that doesn't exist yet; kept across process death. */
  val newDraft by savedState.saveable(saver = TextFieldState.Saver) { TextFieldState() }

  private val _uiState = MutableStateFlow(StewardUiState(selectedId = savedState[KEY_SELECTED]))
  val uiState: StateFlow<StewardUiState> = _uiState.asStateFlow()

  /** The newest refresh; an older one still in flight could land after it, so it's cancelled. */
  private var refreshJob: Job? = null

  init {
    refresh()
    viewModelScope.launch { api.agentSessionChanges.collect { refresh() } }
  }

  fun refresh() {
    refreshJob?.cancel()
    refreshJob = viewModelScope.launch {
      val status = async {
        try {
          api.agentStatus().enabled
        } catch (_: ApiException) {
          null
        }
      }
      try {
        val sessions = api.agentSessions().sortedByDescending { it.updatedAt }
        // A failed status check keeps what the server said last.
        val enabled = status.await()
        _uiState.update {
          it.copy(
            sessions = sessions,
            agentEnabled = enabled ?: it.agentEnabled,
            loading = false,
            loadError = null,
          )
        }
      } catch (e: ApiException) {
        val enabled = status.await()
        _uiState.update {
          it.copy(
            loading = false,
            loadError = e.toUiText(),
            agentEnabled = enabled ?: it.agentEnabled,
          )
        }
      }
    }
  }

  fun select(id: String) {
    savedState[KEY_SELECTED] = id
    _uiState.update { it.copy(selectedId = id) }
  }

  /** Back to a blank conversation; it's created on the first message. */
  fun newConversation() {
    savedState.remove<String>(KEY_SELECTED)
    _uiState.update { it.copy(selectedId = null) }
  }

  /** Creates a conversation, sends [content] (or the draft) as its first message, and opens it. */
  fun start(content: String? = null) {
    val text = (content ?: newDraft.text.toString()).trim()
    if (text.isEmpty() || _uiState.value.starting) return
    _uiState.update { it.copy(starting = true) }
    viewModelScope.launch {
      try {
        val session = api.createAgentSession()
        api.sendAgentMessage(session.id, text)
        if (content == null) newDraft.clearText()
        select(session.id)
        api.agentSessionChanges.tryEmit(Unit)
      } catch (e: ApiException) {
        _uiState.update { it.copy(message = e.toUiText()) }
      } finally {
        _uiState.update { it.copy(starting = false) }
      }
    }
  }

  fun delete(id: String) {
    val removed = _uiState.value.sessions.firstOrNull { it.id == id } ?: return
    _uiState.update { state -> state.copy(sessions = state.sessions.filterNot { it.id == id }) }
    if (_uiState.value.selectedId == id) newConversation()
    viewModelScope.launch {
      try {
        api.deleteAgentSession(id)
      } catch (e: ApiException) {
        _uiState.update {
          it.copy(
            sessions = (it.sessions + removed).sortedByDescending { s -> s.updatedAt },
            message = UiText.Res(R.string.delete_failed, listOf(e.toUiText())),
          )
        }
      }
    }
  }

  fun messageShown() {
    _uiState.update { it.copy(message = null) }
  }

  companion object {
    private const val KEY_SELECTED = "selected"

    fun factory(api: DomusdApi) = viewModelFactory {
      initializer { StewardViewModel(api, createSavedStateHandle()) }
    }
  }
}
