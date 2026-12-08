package dev.sargunv.domusd.ui.steward

import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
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
  /** A failed request (loading, sending, cancelling), shown until the next send. */
  val error: String? = null,
)

class ChatViewModel(private val api: DomusdApi, private val sessionId: String) : ViewModel() {
  val composer = TextFieldState()

  private val _uiState = MutableStateFlow(ChatUiState())
  val uiState: StateFlow<ChatUiState> = _uiState.asStateFlow()

  private var streamJob: Job? = null

  init {
    viewModelScope.launch { reload() }
  }

  fun send() {
    val content = composer.text.toString().trim()
    if (content.isEmpty() || _uiState.value.running || _uiState.value.sending) return
    _uiState.update { it.copy(sending = true, error = null) }
    viewModelScope.launch {
      try {
        val accepted = api.sendAgentMessage(sessionId, content)
        composer.clearText()
        _uiState.update {
          it.copy(
            messages = it.messages.withMessage(accepted.userMessage),
            running = accepted.running,
            liveParts = emptyList(),
            lastError = null,
          )
        }
        if (accepted.running) follow()
      } catch (e: ApiException) {
        _uiState.update { it.copy(error = e.message) }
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
        _uiState.update { it.copy(error = e.message) }
      }
    }
  }

  private suspend fun reload() {
    try {
      apply(api.agentSession(sessionId))
    } catch (e: ApiException) {
      _uiState.update { it.copy(loading = false, error = e.message) }
    }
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
      )
    }
    if (session.running) follow()
  }

  /**
   * Follows the run over SSE until it ends. Every connection opens with a snapshot, so a dropped
   * connection resumes where it left off; failures back off up to 10 s.
   */
  private fun follow() {
    if (streamJob?.isActive == true) return
    streamJob = viewModelScope.launch {
      var attempt = 0
      while (_uiState.value.running) {
        try {
          api.agentStream(sessionId).collect { event ->
            attempt = 0
            handle(event)
          }
        } catch (e: CancellationException) {
          throw e
        } catch (_: Exception) {
          attempt += 1
        }
        if (!_uiState.value.running) break
        delay(min(10_000L, 500L shl min(attempt, 5)))
        // The run may have ended while we were disconnected.
        runCatching { api.agentSession(sessionId) }
          .onSuccess { session ->
            _uiState.update {
              it.copy(
                running = session.running,
                messages = session.messages,
                lastError = session.lastError,
              )
            }
          }
      }
    }
  }

  private suspend fun handle(event: AgentStreamEvent) {
    when (event) {
      is AgentStreamSnapshot ->
        if (!event.running) {
          // The run ended before we attached; fetch how it finished.
          _uiState.update { it.copy(running = false, liveParts = emptyList()) }
          reload()
        } else {
          event.activeRun?.let { run ->
            _uiState.update { it.copy(liveParts = run.orderedParts()) }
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
        reload()
      }
      is AgentStreamRunFailed ->
        _uiState.update {
          it.copy(running = false, liveParts = emptyList(), lastError = event.error)
        }
      AgentStreamRunCancelled ->
        _uiState.update { it.copy(running = false, liveParts = emptyList()) }
      else -> _uiState.update { it.copy(liveParts = it.liveParts.apply(event)) }
    }
  }

  companion object {
    fun factory(api: DomusdApi, sessionId: String) = viewModelFactory {
      initializer { ChatViewModel(api, sessionId) }
    }
  }
}

private fun List<AgentMessage>.withMessage(message: AgentMessage): List<AgentMessage> =
  if (any { it.id == message.id }) this else this + message
