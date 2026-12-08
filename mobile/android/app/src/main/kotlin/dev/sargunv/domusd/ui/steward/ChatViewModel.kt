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
import dev.sargunv.domusd.api.models.AgentMessage
import dev.sargunv.domusd.api.models.AgentMessagePart
import dev.sargunv.domusd.api.models.AgentSessionDetail
import dev.sargunv.domusd.api.models.AgentStreamEvent
import dev.sargunv.domusd.api.models.AgentStreamRunCancelled
import dev.sargunv.domusd.api.models.AgentStreamRunCompleted
import dev.sargunv.domusd.api.models.AgentStreamRunFailed
import dev.sargunv.domusd.api.models.AgentStreamSnapshot
import dev.sargunv.domusd.data.ApiException
import dev.sargunv.domusd.data.DomusdApi
import dev.sargunv.domusd.data.agent.apply
import dev.sargunv.domusd.data.agent.orderedParts
import dev.sargunv.domusd.ui.UiText
import dev.sargunv.domusd.ui.toUiText
import kotlin.coroutines.cancellation.CancellationException
import kotlin.math.min
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class ChatUiState(
  val title: String = "",
  val messages: List<AgentMessage> = emptyList(),
  /** Whether the steward is working on a reply. */
  val running: Boolean = false,
  /** The reply in flight: reasoning, tool calls and text, in order. */
  val liveParts: List<AgentMessagePart> = emptyList(),
  /** Why the last run stopped, if it failed. */
  val lastError: String? = null,
  val loading: Boolean = true,
  val sending: Boolean = false,
  /** A failed request (loading, sending, cancelling), shown until the next send or load. */
  val error: UiText? = null,
  /** Whether [error] came from loading the session, which reattaching to the run clears. */
  val errorFromReload: Boolean = false,
)

@OptIn(SavedStateHandleSaveableApi::class)
class ChatViewModel(
  private val api: DomusdApi,
  private val sessionId: String,
  savedState: SavedStateHandle,
) : ViewModel() {
  /** The draft; kept across process death. */
  val composer by savedState.saveable(saver = TextFieldState.Saver) { TextFieldState() }

  private val _uiState = MutableStateFlow(ChatUiState())
  val uiState: StateFlow<ChatUiState> = _uiState.asStateFlow()

  /** The chat is on screen; only then does it load and follow the run. */
  private var visible = false
  private var streamJob: Job? = null

  /** Loads the session again (it may have moved on while hidden) and follows its run. */
  fun onVisible() {
    visible = true
    restart { reload() }
  }

  fun onHidden() {
    visible = false
    streamJob?.cancel()
  }

  fun send() {
    val submitted = composer.text.toString()
    val content = submitted.trim()
    val state = _uiState.value
    // Sending while the first load is in flight would cancel it (see [restart]).
    if (content.isEmpty() || state.loading || state.running || state.sending) return
    _uiState.update { it.copy(sending = true, error = null) }
    viewModelScope.launch {
      try {
        val accepted = api.sendAgentMessage(sessionId, content)
        // Keep anything typed while the message was on its way.
        if (composer.text.toString() == submitted) composer.clearText()
        _uiState.update {
          it.copy(
            messages = it.messages.withMessage(accepted.userMessage),
            running = accepted.running,
            liveParts = emptyList(),
            lastError = null,
          )
        }
        api.agentSessionChanges.tryEmit(Unit)
        if (accepted.running && visible) restart { follow() }
      } catch (e: ApiException) {
        _uiState.update { it.copy(error = e.toUiText(), errorFromReload = false) }
      } finally {
        _uiState.update { it.copy(sending = false) }
      }
    }
  }

  fun cancel() {
    viewModelScope.launch {
      try {
        api.cancelAgentRun(sessionId)
      } catch (e: ApiException) {
        _uiState.update { it.copy(error = e.toUiText(), errorFromReload = false) }
      }
    }
  }

  private fun restart(block: suspend () -> Unit) {
    streamJob?.cancel()
    streamJob = viewModelScope.launch { block() }
  }

  /**
   * Fetches the session, then follows its run if one is going. If the fetch fails mid-run, [follow]
   * keeps retrying until the run ends.
   */
  private suspend fun reload() {
    try {
      apply(api.agentSession(sessionId))
    } catch (e: ApiException) {
      _uiState.update { it.copy(loading = false, error = e.toUiText(), errorFromReload = true) }
    }
    if (_uiState.value.running) follow()
  }

  private fun apply(session: AgentSessionDetail) {
    _uiState.update {
      it.copy(
        title = session.title,
        messages = session.messages,
        running = session.running,
        liveParts = session.activeRun?.orderedParts() ?: emptyList(),
        lastError = session.lastError,
        loading = false,
        error = null,
      )
    }
  }

  /**
   * Follows the run over SSE until it ends. Every connection opens with a snapshot, so a dropped
   * connection resumes where it left off; failures back off up to 10 s. A rejected key ends it (and
   * signs out).
   */
  private suspend fun follow() {
    var attempt = 0
    while (_uiState.value.running) {
      try {
        api.agentStream(sessionId).collect { event ->
          attempt = 0
          handle(event)
        }
      } catch (e: CancellationException) {
        throw e
      } catch (e: Exception) {
        if (e is ApiException && e.isUnauthorized) return
        attempt += 1
      }
      if (!_uiState.value.running) break
      delay(min(10_000L, 500L shl min(attempt, 5)))
      // The run may have ended while we were disconnected.
      try {
        val session = api.agentSession(sessionId)
        apply(session)
        if (!session.running) api.agentSessionChanges.tryEmit(Unit)
      } catch (e: ApiException) {
        if (e.isUnauthorized) return
      }
    }
  }

  private suspend fun handle(event: AgentStreamEvent) {
    when (event) {
      is AgentStreamSnapshot ->
        if (!event.running) {
          // The run ended before we attached; fetch how it finished.
          _uiState.update { it.copy(running = false, liveParts = emptyList()) }
          ended()
        } else {
          // Attached to the running reply again, so a reload error no longer applies (a failed
          // send or cancel still does).
          _uiState.update { state ->
            state.copy(
              error = state.error.takeUnless { state.errorFromReload },
              liveParts = event.activeRun?.orderedParts() ?: state.liveParts,
            )
          }
        }
      is AgentStreamRunCompleted -> {
        _uiState.update {
          it.copy(
            messages = it.messages.withMessage(event.message),
            running = false,
            liveParts = emptyList(),
            lastError = null,
          )
        }
        // Picks up the title the kernel writes after the first reply.
        ended()
      }
      is AgentStreamRunFailed -> {
        _uiState.update {
          it.copy(running = false, liveParts = emptyList(), lastError = event.error)
        }
        ended()
      }
      AgentStreamRunCancelled -> {
        _uiState.update { it.copy(running = false, liveParts = emptyList()) }
        ended()
      }
      else -> _uiState.update { it.copy(liveParts = it.liveParts.apply(event)) }
    }
  }

  /** A run ended: refresh this chat and the session list. */
  private suspend fun ended() {
    api.agentSessionChanges.tryEmit(Unit)
    try {
      apply(api.agentSession(sessionId))
    } catch (_: ApiException) {}
  }

  companion object {
    fun factory(api: DomusdApi, sessionId: String) = viewModelFactory {
      initializer { ChatViewModel(api, sessionId, createSavedStateHandle()) }
    }
  }
}

private fun List<AgentMessage>.withMessage(message: AgentMessage): List<AgentMessage> =
  if (any { it.id == message.id }) this else this + message
