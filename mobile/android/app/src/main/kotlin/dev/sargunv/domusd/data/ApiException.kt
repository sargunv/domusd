package dev.sargunv.domusd.data

import dev.sargunv.domusd.api.client.NetworkError
import dev.sargunv.domusd.api.client.NetworkResult
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/** A failed API call, with the kernel's `{"error": …}` message when it sent one. */
class ApiException(message: String, val status: Int? = null, cause: Throwable? = null) :
  Exception(message, cause) {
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
        message = body?.let(::kernelMessage) ?: "$statusCode $statusDescription",
        status = statusCode,
      )
    is NetworkError.Network ->
      ApiException(cause?.message ?: "Couldn't reach the server", cause = cause)
    is NetworkError.Serialization ->
      ApiException("The server sent a response this app doesn't understand", cause = cause)
    is NetworkError.Unknown -> ApiException(cause?.message ?: "Something went wrong", cause = cause)
  }

private fun kernelMessage(body: String): String? =
  runCatching { Json.parseToJsonElement(body).jsonObject["error"]?.jsonPrimitive?.content }
    .getOrNull() ?: body.takeIf { it.length < 200 }
