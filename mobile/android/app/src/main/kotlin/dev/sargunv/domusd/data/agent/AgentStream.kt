package dev.sargunv.domusd.data.agent

import dev.sargunv.domusd.api.models.AgentStreamEvent
import io.ktor.client.HttpClient
import io.ktor.client.plugins.sse.sse
import io.ktor.client.request.HttpRequestBuilder
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.channelFlow
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json

/**
 * Follows one connection to a session's Server-Sent Events stream (`streamAgentSession`; the
 * generated client can't stream). The flow completes when the server closes the stream and throws
 * if the connection fails; callers decide whether to reconnect (the server resends a snapshot each
 * time).
 */
internal fun agentStream(
  http: HttpClient,
  url: String,
  authorize: HttpRequestBuilder.() -> Unit,
): Flow<AgentStreamEvent> = channelFlow {
  http.sse(urlString = url, request = authorize) {
    incoming.collect { event -> event.data?.let(::decodeAgentStreamEvent)?.let { send(it) } }
  }
}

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
