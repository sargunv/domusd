package dev.sargunv.domusd.data.agent

import dev.sargunv.domusd.api.models.AgentStreamEvent
import io.ktor.client.HttpClient
import io.ktor.client.plugins.HttpTimeoutConfig
import io.ktor.client.plugins.sse.sse
import io.ktor.client.plugins.timeout
import io.ktor.client.request.HttpRequestBuilder
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.channelFlow
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json

/**
 * Follows one connection to a session's Server-Sent Events stream (`streamAgentSession`; the
 * generated client can't stream). The flow completes when the server closes the stream and throws
 * if the connection fails; callers decide whether to reconnect (the server resends a snapshot each
 * time). The server sends a keep-alive every 15 s, so the read timeout only has to catch a dead
 * connection, not a quiet run.
 */
internal fun agentStream(
  http: HttpClient,
  url: String,
  authorize: HttpRequestBuilder.() -> Unit,
): Flow<AgentStreamEvent> = channelFlow {
  val request: HttpRequestBuilder.() -> Unit = {
    authorize()
    timeout {
      requestTimeoutMillis = HttpTimeoutConfig.INFINITE_TIMEOUT_MS
      socketTimeoutMillis = STREAM_READ_TIMEOUT_MS
    }
  }
  http.sse(urlString = url, request = request) {
    incoming.collect { event -> event.data?.let(::decodeAgentStreamEvent)?.let { send(it) } }
  }
}

private const val STREAM_READ_TIMEOUT_MS = 60_000L

private val streamJson = Json { ignoreUnknownKeys = true }

/** Decodes one frame's `data:`, or returns null for malformed or unrecognised payloads. */
fun decodeAgentStreamEvent(data: String): AgentStreamEvent? =
  try {
    streamJson.decodeFromString<AgentStreamEvent>(data)
  } catch (_: SerializationException) {
    null
  } catch (_: IllegalArgumentException) {
    null
  }
