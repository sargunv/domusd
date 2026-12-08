package dev.sargunv.domusd.data

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.content.ContextCompat
import io.ktor.http.Url
import java.net.Inet6Address
import java.net.InetAddress
import java.net.UnknownHostException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * Android 17 blocks traffic to the local network for apps targeting it until the user grants
 * [PERMISSION] (part of "Nearby devices"); without it, connections to a LAN server time out.
 */
class LocalNetwork(context: Context) {
  private val context = context.applicationContext

  /** Whether every server is reachable: [PERMISSION] is granted, or Android doesn't need it. */
  fun isGranted(): Boolean =
    Build.VERSION.SDK_INT < Build.VERSION_CODES.CINNAMON_BUN ||
      ContextCompat.checkSelfPermission(context, PERMISSION) == PackageManager.PERMISSION_GRANTED

  /** Whether reaching [serverUrl] needs [PERMISSION] and it hasn't been granted. */
  suspend fun isBlocked(serverUrl: String): Boolean = !isGranted() && isLocal(serverUrl)

  companion object {
    const val PERMISSION = "android.permission.ACCESS_LOCAL_NETWORK"

    /**
     * Whether [serverUrl] names a `.local` host or resolves to a private (RFC 1918), link-local or
     * unique-local address. Resolving a name is allowed without the permission (DNS is exempt).
     */
    suspend fun isLocal(serverUrl: String): Boolean {
      val host = runCatching { Url(serverUrl).host }.getOrNull()?.trim('[', ']') ?: return false
      if (host.endsWith(".local", ignoreCase = true)) return true
      val addresses =
        withContext(Dispatchers.IO) {
          try {
            InetAddress.getAllByName(host).toList()
          } catch (_: UnknownHostException) {
            emptyList()
          }
        }
      return addresses.any {
        it.isSiteLocalAddress ||
          it.isLinkLocalAddress ||
          (it is Inet6Address && (it.address[0].toInt() and 0xfe) == 0xfc)
      }
    }
  }
}
