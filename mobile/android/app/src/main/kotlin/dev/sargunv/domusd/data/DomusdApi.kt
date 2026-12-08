package dev.sargunv.domusd.data

import dev.sargunv.domusd.api.client.ApiConfiguration
import dev.sargunv.domusd.api.client.ApiV1AgentSessionsCancelClient
import dev.sargunv.domusd.api.client.ApiV1AgentSessionsClient
import dev.sargunv.domusd.api.client.ApiV1AgentSessionsMessagesClient
import dev.sargunv.domusd.api.client.ApiV1AgentStatusClient
import dev.sargunv.domusd.api.client.ApiV1AuthLogoutClient
import dev.sargunv.domusd.api.client.ApiV1AuthMeClient
import dev.sargunv.domusd.api.client.ApiV1EntitiesClient
import dev.sargunv.domusd.api.client.ApiV1EntitiesLeasesClient
import dev.sargunv.domusd.api.client.ApiV1HealthClient
import dev.sargunv.domusd.api.client.NetworkResult
import dev.sargunv.domusd.api.models.AcquireLeaseRequest
import dev.sargunv.domusd.api.models.AgentRunAcceptedResponse
import dev.sargunv.domusd.api.models.AgentSessionDetail
import dev.sargunv.domusd.api.models.AgentSessionSummary
import dev.sargunv.domusd.api.models.AgentStatusResponse
import dev.sargunv.domusd.api.models.AgentStreamEvent
import dev.sargunv.domusd.api.models.AuthPrincipal
import dev.sargunv.domusd.api.models.CreateAgentSessionRequest
import dev.sargunv.domusd.api.models.EntitiesResponse
import dev.sargunv.domusd.api.models.HealthResponse
import dev.sargunv.domusd.api.models.LeasePriority
import dev.sargunv.domusd.api.models.MutationResponse
import dev.sargunv.domusd.api.models.SendAgentMessageRequest
import dev.sargunv.domusd.data.agent.agentStream
import io.ktor.client.HttpClient
import io.ktor.client.plugins.sse.SSEClientException
import io.ktor.client.request.HttpRequestBuilder
import io.ktor.client.request.bearerAuth
import io.ktor.http.encodeURLPathPart
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.catch
import kotlinx.serialization.json.JsonElement

/**
 * The calls this app makes against one signed-in server, built on the Fabrikt-generated clients.
 * Every request carries the session's bearer token; a 401 calls [onUnauthorized] (and still
 * throws).
 */
class DomusdApi(
  val session: Session,
  private val http: HttpClient,
  private val onUnauthorized: () -> Unit = {},
) {
  private val config =
    ApiConfiguration(
      basePath = session.serverUrl,
      customHeaders = session.token?.let { mapOf("Authorization" to "Bearer $it") } ?: emptyMap(),
    )

  private val health = ApiV1HealthClient(http)
  private val me = ApiV1AuthMeClient(http)
  private val logout = ApiV1AuthLogoutClient(http)
  private val entities = ApiV1EntitiesClient(http)
  private val leases = ApiV1EntitiesLeasesClient(http)
  private val agentStatus = ApiV1AgentStatusClient(http)
  private val sessions = ApiV1AgentSessionsClient(http)
  private val messages = ApiV1AgentSessionsMessagesClient(http)
  private val cancel = ApiV1AgentSessionsCancelClient(http)

  suspend fun health(): HealthResponse = call { health.getHealth(config) }

  suspend fun me(): AuthPrincipal = call { me.getAuthMe(config) }

  /** Revokes this session's key when it's user-owned (issued by SSO); 400 for admin-made keys. */
  suspend fun logout() = call { logout.logout(config) }

  suspend fun entities(): EntitiesResponse = call { entities.listEntities(config) }

  /** Sets a manual override on one trait, as the web console's controls do. */
  suspend fun override(
    entityId: String,
    desired: Map<String, JsonElement>,
    reason: String,
    ttlSeconds: Long = OVERRIDE_TTL_SECONDS,
  ): MutationResponse = call {
    leases.acquireLease(
      AcquireLeaseRequest(
        owner = LEASE_OWNER,
        priority = LeasePriority.MANUAL,
        desired = desired,
        reason = reason,
        ttlSeconds = ttlSeconds,
      ),
      entityId,
      config,
    )
  }

  /** Drops this app's override so automations take over again. */
  suspend fun resumeAuto(entityId: String): MutationResponse = call {
    leases.releaseLease(entityId, LEASE_OWNER, config)
  }

  /**
   * Fires when a steward session changed here (a message was sent, a run ended), so the session
   * list can refetch.
   */
  val agentSessionChanges = MutableSharedFlow<Unit>(extraBufferCapacity = 16)

  suspend fun agentStatus(): AgentStatusResponse = call { agentStatus.getAgentStatus(config) }

  suspend fun agentSessions(): List<AgentSessionSummary> = call {
    sessions.listAgentSessions(config)
  }
    .sessions

  suspend fun createAgentSession(): AgentSessionDetail = call {
    sessions.createAgentSession(CreateAgentSessionRequest(), config)
  }

  suspend fun agentSession(id: String): AgentSessionDetail = call {
    sessions.getAgentSession(id, config)
  }

  suspend fun deleteAgentSession(id: String) {
    call { sessions.deleteAgentSession(id, config) }
  }

  suspend fun sendAgentMessage(sessionId: String, content: String): AgentRunAcceptedResponse =
    call {
      messages.sendAgentMessage(SendAgentMessageRequest(content = content), sessionId, config)
    }

  suspend fun cancelAgentRun(sessionId: String) {
    call { cancel.cancelAgentRun(sessionId, config) }
  }

  /** Kernel change notifications from `/api/v1/ws`; see [liveUpdates]. */
  fun liveUpdates(): Flow<LiveUpdate> = liveUpdates(http, session.serverUrl) { authorize() }

  /** Server-Sent Events for a session's run in flight; a rejected key throws [ApiException]. */
  fun agentStream(sessionId: String): Flow<AgentStreamEvent> =
    agentStream(
        http,
        "${session.serverUrl}/api/v1/agent/sessions/${sessionId.encodeURLPathPart()}/stream",
      ) {
        authorize()
      }
      .catch { e ->
        val status = (e as? SSEClientException)?.response?.status?.value
        if (status == 401) {
          onUnauthorized()
          throw ApiException(ApiException.Kind.Http, status = status, cause = e)
        }
        throw e
      }

  private fun HttpRequestBuilder.authorize() {
    session.token?.let { bearerAuth(it) }
  }

  private suspend fun <T> call(request: suspend () -> NetworkResult<T>): T =
    try {
      request().getOrThrow()
    } catch (e: ApiException) {
      if (e.isUnauthorized) onUnauthorized()
      throw e
    }

  companion object {
    /** The owner this app sets and clears its overrides as. */
    const val LEASE_OWNER = "android"

    /** How long a control holds its override, matching the web console. */
    const val OVERRIDE_TTL_SECONDS = 3600L
  }
}
