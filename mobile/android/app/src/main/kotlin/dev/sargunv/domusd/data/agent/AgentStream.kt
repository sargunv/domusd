package dev.sargunv.domusd.data.agent

import io.ktor.client.HttpClient
import io.ktor.client.plugins.sse.sse
import io.ktor.client.request.HttpRequestBuilder
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.channelFlow

/**
 * Follows one connection to a session's Server-Sent Events stream. The flow completes when the
 * server closes the stream and throws if the connection fails; callers decide whether to reconnect
 * (the server resends a snapshot each time).
 */
internal fun agentStream(
  http: HttpClient,
  url: String,
  authorize: HttpRequestBuilder.() -> Unit,
): Flow<AgentStreamEvent> = channelFlow {
  http.sse(urlString = url, request = authorize) {
    incoming.collect { event ->
      event.data?.let(AgentStreamEvent::parse)?.let { send(it) }
    }
  }
}
