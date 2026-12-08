package dev.sargunv.domusd.data

import io.ktor.client.HttpClient
import io.ktor.client.plugins.websocket.webSocket
import io.ktor.client.request.HttpRequestBuilder
import kotlin.coroutines.cancellation.CancellationException
import kotlin.math.min
import kotlinx.coroutines.channels.consumeEach
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.channelFlow

/** What `/api/v1/ws` is telling us. */
sealed interface LiveUpdate {
  /** The socket (re)connected; anything may have changed while it was down. */
  data object Connected : LiveUpdate

  /** The kernel recorded an event. */
  data object Changed : LiveUpdate

  /** The socket dropped; a reconnect is scheduled. */
  data object Disconnected : LiveUpdate
}

/**
 * Connects to the kernel's event socket and reports changes, reconnecting with exponential backoff
 * (capped at 30 s) for as long as the flow is collected.
 */
internal fun liveUpdates(
  http: HttpClient,
  serverUrl: String,
  authorize: HttpRequestBuilder.() -> Unit,
): Flow<LiveUpdate> = channelFlow {
  val url = serverUrl.replaceFirst(Regex("^http", RegexOption.IGNORE_CASE), "ws") + "/api/v1/ws"
  var attempt = 0
  while (true) {
    try {
      http.webSocket(urlString = url, request = authorize) {
        attempt = 0
        send(LiveUpdate.Connected)
        incoming.consumeEach { send(LiveUpdate.Changed) }
      }
    } catch (e: CancellationException) {
      throw e
    } catch (_: Exception) {
      // Fall through to the retry below.
    }
    send(LiveUpdate.Disconnected)
    delay(min(30_000L, 1_000L shl min(attempt, 5)))
    attempt += 1
  }
}
