package dev.sargunv.domusd.ui

import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalResources
import dev.sargunv.domusd.R
import dev.sargunv.domusd.data.ApiException
import java.io.IOException

/** Text for the user that ViewModels hand to the UI, which resolves it against resources. */
sealed interface UiText {
  /** Shown as is, e.g. the kernel's own error message. */
  data class Raw(val text: String) : UiText

  /** A string resource; [args] that are themselves [UiText] are resolved first. */
  data class Res(@StringRes val id: Int, val args: List<Any> = emptyList()) : UiText
}

@Composable
fun UiText.asString(): String {
  val resources = LocalResources.current
  return resolve { id, args -> resources.getString(id, *args) }
}

private fun UiText.resolve(getString: (Int, Array<Any>) -> String): String =
  when (this) {
    is UiText.Raw -> text
    is UiText.Res ->
      getString(id, args.map { if (it is UiText) it.resolve(getString) else it }.toTypedArray())
  }

/** What went wrong with a request, in words. */
fun Throwable.toUiText(): UiText =
  when {
    this is ApiException && kind == ApiException.Kind.Http ->
      serverMessage?.let(UiText::Raw) ?: UiText.Res(R.string.error_unknown)
    this is ApiException && kind == ApiException.Kind.Serialization ->
      UiText.Res(R.string.error_unexpected_response)
    this is ApiException && kind == ApiException.Kind.Network || this is IOException ->
      UiText.Res(R.string.error_network)
    else -> UiText.Res(R.string.error_unknown)
  }
