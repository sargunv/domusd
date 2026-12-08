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
import io.ktor.client.request.HttpRequestBuilder
import io.ktor.client.request.bearerAuth
import io.ktor.http.encodeURLPathPart
import kotlinx.coroutines.flow.Flow
import kotlinx.serialization.json.JsonElement

/**
 * The calls this app makes against one signed-in server, built on the Fabrikt-generated clients.
 * Every request carries the session's bearer token.
 */
class DomusdApi(val session: Session, private val http: HttpClient) {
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

  suspend fun health(): HealthResponse = health.getHealth(config).getOrThrow()

  suspend fun me(): AuthPrincipal = me.getAuthMe(config).getOrThrow()

  /** Revokes this session's key when it's user-owned (issued by SSO); 400 for admin-made keys. */
  suspend fun logout() = logout.logout(config).getOrThrow()

  suspend fun entities(): EntitiesResponse = entities.listEntities(config).getOrThrow()

  /** Sets a manual override on one trait, as the web console's controls do. */
  suspend fun override(
    entityId: String,
    desired: Map<String, JsonElement>,
    reason: String,
    ttlSeconds: Long = OVERRIDE_TTL_SECONDS,
  ): MutationResponse =
    leases
      .acquireLease(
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
      .getOrThrow()

  /** Drops this app's override so automations take over again. */
  suspend fun resumeAuto(entityId: String): MutationResponse =
    leases.releaseLease(entityId, LEASE_OWNER, config).getOrThrow()

  suspend fun agentStatus(): AgentStatusResponse = agentStatus.getAgentStatus(config).getOrThrow()

  suspend fun agentSessions(): List<AgentSessionSummary> =
    sessions.listAgentSessions(config).getOrThrow().sessions

  suspend fun createAgentSession(): AgentSessionDetail =
    sessions.createAgentSession(CreateAgentSessionRequest(), config).getOrThrow()

  suspend fun agentSession(id: String): AgentSessionDetail =
    sessions.getAgentSession(id, config).getOrThrow()

  suspend fun sendAgentMessage(sessionId: String, content: String): AgentRunAcceptedResponse =
    messages
      .sendAgentMessage(SendAgentMessageRequest(content = content), sessionId, config)
      .getOrThrow()

  suspend fun cancelAgentRun(sessionId: String) {
    cancel.cancelAgentRun(sessionId, config).getOrThrow()
  }

  /** Kernel change notifications from `/api/v1/ws`; see [liveUpdates]. */
  fun liveUpdates(): Flow<LiveUpdate> = liveUpdates(http, session.serverUrl) { authorize() }

  /** Server-Sent Events for a session's run in flight. */
  fun agentStream(sessionId: String): Flow<AgentStreamEvent> =
    agentStream(
      http,
      "${session.serverUrl}/api/v1/agent/sessions/${sessionId.encodeURLPathPart()}/stream",
    ) {
      authorize()
    }

  private fun HttpRequestBuilder.authorize() {
    session.token?.let { bearerAuth(it) }
  }

  companion object {
    /** The owner this app sets and clears its overrides as. */
    const val LEASE_OWNER = "android"

    /** How long a control holds its override, matching the web console. */
    const val OVERRIDE_TTL_SECONDS = 3600L
  }
}
