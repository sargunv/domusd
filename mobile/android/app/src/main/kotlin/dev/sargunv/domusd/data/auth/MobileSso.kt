package dev.sargunv.domusd.data.auth

import dev.sargunv.domusd.data.ApiException
import io.ktor.client.HttpClient
import io.ktor.client.call.body
import io.ktor.client.request.post
import io.ktor.client.request.setBody
import io.ktor.client.statement.bodyAsText
import io.ktor.http.ContentType
import io.ktor.http.URLBuilder
import io.ktor.http.contentType
import io.ktor.http.isSuccess
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/**
 * The server's mobile SSO handshake, mirrored from horologia:
 * 1. Open [loginUrl] in a Custom Tab with a PKCE challenge.
 * 2. The server redirects to [REDIRECT_URI] with a one-time `code`.
 * 3. [exchange] trades the code and verifier for a bearer token.
 *
 * Kept apart from the generated client until the endpoint lands in the TypeSpec contract.
 */
object MobileSso {
  const val REDIRECT_URI = "domusd://auth/callback"

  fun loginUrl(serverUrl: String, pkce: Pkce): String =
    URLBuilder("$serverUrl/api/v1/auth/oidc/login")
      .apply {
        parameters.append("redirect_uri", REDIRECT_URI)
        parameters.append("code_challenge", pkce.challenge)
      }
      .buildString()

  @Serializable
  data class ExchangeRequest(
    val code: String,
    @SerialName("code_verifier") val codeVerifier: String,
    @SerialName("device_name") val deviceName: String? = null,
  )

  /** Only the token matters here; the user is fetched from `/auth/me` afterwards. */
  @Serializable data class ExchangeResponse(val token: String)

  suspend fun exchange(
    http: HttpClient,
    serverUrl: String,
    request: ExchangeRequest,
  ): ExchangeResponse {
    val response =
      http.post("$serverUrl/api/v1/auth/oidc/mobile/exchange") {
        contentType(ContentType.Application.Json)
        setBody(request)
      }
    if (!response.status.isSuccess()) {
      throw ApiException(
        response.bodyAsText().ifBlank { response.status.description },
        response.status.value,
      )
    }
    return response.body()
  }
}
