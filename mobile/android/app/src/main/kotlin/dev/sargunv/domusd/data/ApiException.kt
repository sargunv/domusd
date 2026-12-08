package dev.sargunv.domusd.data

import dev.sargunv.domusd.api.client.NetworkError
import dev.sargunv.domusd.api.client.NetworkResult
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/**
 * A failed API call. [serverMessage] is the kernel's `{"error": …}` message (or the status line)
 * for HTTP failures; the UI words the other kinds itself.
 */
class ApiException(
  val kind: Kind,
  val status: Int? = null,
  val serverMessage: String? = null,
  cause: Throwable? = null,
) : Exception(serverMessage ?: kind.name, cause) {
  enum class Kind {
    Http,
    Network,
    Serialization,
    Unknown,
  }

  val isUnauthorized: Boolean
    get() = status == 401
}

/** Unwraps a generated client's result, turning failures into [ApiException]. */
fun <T> NetworkResult<T>.getOrThrow(): T =
  when (this) {
    is NetworkResult.Success -> data
    is NetworkResult.Failure -> throw error.toException()
  }

private fun NetworkError.toException(): ApiException =
  when (this) {
    is NetworkError.Http ->
      ApiException(
        ApiException.Kind.Http,
        status = statusCode,
        serverMessage = body?.let(::kernelMessage) ?: "$statusCode $statusDescription",
      )
    is NetworkError.Network -> ApiException(ApiException.Kind.Network, cause = cause)
    is NetworkError.Serialization -> ApiException(ApiException.Kind.Serialization, cause = cause)
    is NetworkError.Unknown -> ApiException(ApiException.Kind.Unknown, cause = cause)
  }

private fun kernelMessage(body: String): String? =
  try {
    Json.parseToJsonElement(body).jsonObject["error"]?.jsonPrimitive?.content
  } catch (_: IllegalArgumentException) {
    null
  } ?: body.takeIf { it.length < 200 }
