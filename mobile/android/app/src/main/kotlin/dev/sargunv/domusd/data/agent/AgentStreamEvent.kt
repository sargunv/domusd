package dev.sargunv.domusd.data.agent

import dev.sargunv.domusd.api.models.ActiveAgentRun
import dev.sargunv.domusd.api.models.AgentMessage
import kotlin.time.Instant
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement

/**
 * One `data:` payload from `GET /api/v1/agent/sessions/{id}/stream`.
 *
 * Hand-typed from the server (mirroring `web/src/lib/agent-stream.ts`) until the stream's event
 * union lands in the TypeSpec contract; then this file can give way to the generated models. Nested
 * payloads already use the generated types.
 */
@Serializable
sealed interface AgentStreamEvent {
  /** Sent first on every connection: the run so far, or how it ended. */
  @Serializable
  @SerialName("snapshot")
  data class Snapshot(
    val running: Boolean = false,
    @SerialName("active_run") val activeRun: ActiveAgentRun? = null,
    @SerialName("last_error") val lastError: String? = null,
  ) : AgentStreamEvent

  @Serializable
  @SerialName("run_started")
  data class RunStarted(
    @SerialName("session_id") val sessionId: String = "",
    @SerialName("started_at") val startedAt: Instant? = null,
  ) : AgentStreamEvent

  @Serializable
  @SerialName("thinking_delta")
  data class ThinkingDelta(val text: String) : AgentStreamEvent

  @Serializable
  @SerialName("tool_call_started")
  data class ToolCallStarted(
    val id: String,
    val tool: String,
    val arguments: Map<String, JsonElement> = emptyMap(),
  ) : AgentStreamEvent

  @Serializable
  @SerialName("tool_call_finished")
  data class ToolCallFinished(
    val id: String,
    val tool: String,
    val ok: Boolean = false,
    val result: String = "",
  ) : AgentStreamEvent

  @Serializable @SerialName("text_delta") data class TextDelta(val text: String) : AgentStreamEvent

  @Serializable
  @SerialName("run_completed")
  data class RunCompleted(val message: AgentMessage) : AgentStreamEvent

  @Serializable
  @SerialName("run_failed")
  data class RunFailed(val error: String = "The steward stopped unexpectedly.") : AgentStreamEvent

  @Serializable @SerialName("run_cancelled") data object RunCancelled : AgentStreamEvent

  companion object {
    private val json = Json { ignoreUnknownKeys = true }

    /** Parses one event, or returns null for malformed or unrecognised payloads. */
    fun parse(data: String): AgentStreamEvent? =
      try {
        json.decodeFromString(serializer(), data)
      } catch (_: SerializationException) {
        null
      } catch (_: IllegalArgumentException) {
        null
      }
  }
}
