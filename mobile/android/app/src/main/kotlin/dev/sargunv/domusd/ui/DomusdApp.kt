package dev.sargunv.domusd.ui

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.sargunv.domusd.DomusdApplication
import dev.sargunv.domusd.data.AuthState
import dev.sargunv.domusd.ui.signin.SignInScreen

/** Shows sign-in until there is a session, then the signed-in app. */
@Composable
fun DomusdApp() {
  val container = (LocalContext.current.applicationContext as DomusdApplication).container
  val authState by container.authRepository.state.collectAsStateWithLifecycle()
  Surface(modifier = Modifier.fillMaxSize()) {
    when (val state = authState) {
      AuthState.Loading -> Unit
      AuthState.SignedOut -> SignInScreen()
      // Keyed so every screen and ViewModel starts fresh for a new session.
      is AuthState.SignedIn -> key(state.api.session) { MainScreen(api = state.api) }
    }
  }
}
