package dev.sargunv.domusd

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import dev.sargunv.domusd.data.auth.MobileSso
import dev.sargunv.domusd.ui.DomusdApp
import dev.sargunv.domusd.ui.theme.DomusdTheme

class MainActivity : ComponentActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    if (savedInstanceState == null) handleIntent(intent)
    setContent { DomusdTheme { DomusdApp() } }
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    handleIntent(intent)
  }

  /** Routes `domusd://auth/callback?code=…` back to the sign-in screen. */
  private fun handleIntent(intent: Intent) {
    val uri = intent.data ?: return
    if (uri.toString().substringBefore('?') != MobileSso.REDIRECT_URI) return
    val container = (application as DomusdApplication).container
    container.ssoCallbacks.value =
      SsoCallback(code = uri.getQueryParameter("code"), error = uri.getQueryParameter("error"))
  }
}
