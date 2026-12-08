package dev.sargunv.domusd

import android.content.Context
import dev.sargunv.domusd.data.AuthRepository
import dev.sargunv.domusd.data.CredentialStore
import dev.sargunv.domusd.data.LocalNetwork
import io.ktor.client.HttpClient
import io.ktor.client.engine.okhttp.OkHttp
import io.ktor.client.plugins.HttpTimeout
import io.ktor.client.plugins.contentnegotiation.ContentNegotiation
import io.ktor.client.plugins.sse.SSE
import io.ktor.client.plugins.websocket.WebSockets
import io.ktor.serialization.kotlinx.json.json
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.serialization.json.Json

/** App-wide dependencies, created once by [DomusdApplication] (manual DI). */
class AppContainer(
  context: Context,
  /** Outlives every screen; work here (sign-out, Keystore calls) stays off the main thread. */
  scope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.Default),
) {
  val json = Json {
    ignoreUnknownKeys = true
    explicitNulls = false
  }

  val httpClient =
    HttpClient(OkHttp) {
      // OkHttp sends the WebSocket pings itself (the plugin's interval is ignored on this engine),
      // so a silently dropped live connection fails and reconnects.
      engine { config { pingInterval(20, TimeUnit.SECONDS) } }
      install(ContentNegotiation) { json(json) }
      install(HttpTimeout) { connectTimeoutMillis = 10_000 }
      install(WebSockets)
      install(SSE)
    }

  val authRepository = AuthRepository(httpClient, CredentialStore(context), scope)

  val localNetwork = LocalNetwork(context)

  /** One-time codes from `domusd://auth/callback`, waiting for the sign-in screen. */
  val ssoCallbacks = MutableStateFlow<SsoCallback?>(null)
}

/** What the server sent back to `domusd://auth/callback`. */
data class SsoCallback(val code: String?, val error: String?)
