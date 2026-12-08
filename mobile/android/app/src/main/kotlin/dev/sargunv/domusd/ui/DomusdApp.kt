package dev.sargunv.domusd.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.navigation3.rememberViewModelStoreNavEntryDecorator
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberSaveableStateHolderNavEntryDecorator
import androidx.navigation3.ui.NavDisplay
import dev.sargunv.domusd.DomusdApplication
import dev.sargunv.domusd.R
import dev.sargunv.domusd.data.AuthState
import dev.sargunv.domusd.data.LocalNetwork
import dev.sargunv.domusd.ui.home.EmptyState
import dev.sargunv.domusd.ui.signin.SignInScreen
import dev.sargunv.domusd.ui.signin.SignInViewModel

private data object SignInEntry

private data object MainEntry

/**
 * Shows sign-in until there is a session, then the signed-in app. Each is a Navigation 3 entry with
 * its own ViewModels and saved state, dropped once the auth state moves on, so nothing typed while
 * signed out survives signing in and out again.
 */
@Composable
fun DomusdApp() {
  val container = (LocalContext.current.applicationContext as DomusdApplication).container
  val authState by container.authRepository.state.collectAsStateWithLifecycle()
  Surface(modifier = Modifier.fillMaxSize()) {
    val route =
      when (authState) {
        AuthState.Loading -> return@Surface
        AuthState.SignedOut -> SignInEntry
        is AuthState.SignedIn -> MainEntry
      }
    NavDisplay(
      backStack = listOf(route),
      entryDecorators =
        listOf(
          rememberSaveableStateHolderNavEntryDecorator(),
          rememberViewModelStoreNavEntryDecorator(),
        ),
      entryProvider =
        entryProvider {
          entry<SignInEntry> { SignInScreen(viewModel(factory = SignInViewModel.Factory)) }
          entry<MainEntry> {
            val api = (authState as? AuthState.SignedIn)?.api ?: return@entry
            LocalNetworkGate(
              serverUrl = api.session.serverUrl,
              localNetwork = container.localNetwork,
              onSignOut = container.authRepository::signOut,
            ) {
              MainScreen(api)
            }
          }
        },
    )
  }
}

/**
 * Shows [content] once Android lets the app reach [serverUrl]. The local network permission granted
 * at sign-in may since have been revoked, or be newly required after an OS upgrade; asks for it,
 * and keeps the session if it's denied, offering a retry or signing out to pick another server.
 */
@Composable
private fun LocalNetworkGate(
  serverUrl: String,
  localNetwork: LocalNetwork,
  onSignOut: () -> Unit,
  content: @Composable () -> Unit,
) {
  // Null while checking; most launches already have the permission and skip the check.
  var blocked by remember { mutableStateOf(if (localNetwork.isGranted()) false else null) }
  // Saved so a rotation during the prompt doesn't ask again.
  var asked by rememberSaveable { mutableStateOf(false) }
  val permission =
    rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
      blocked = !granted
    }
  LaunchedEffect(Unit) {
    if (blocked != null) return@LaunchedEffect
    val isBlocked = localNetwork.isBlocked(serverUrl)
    blocked = isBlocked
    if (isBlocked && !asked) {
      asked = true
      permission.launch(LocalNetwork.PERMISSION)
    }
  }
  when (blocked) {
    false -> content()
    true ->
      EmptyState(
        icon = R.drawable.ic_cloud_off,
        title = stringResource(R.string.local_network_denied),
        modifier = Modifier.safeDrawingPadding(),
        action = {
          Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Button(onClick = { permission.launch(LocalNetwork.PERMISSION) }) {
              Text(stringResource(R.string.retry))
            }
            TextButton(onClick = onSignOut) { Text(stringResource(R.string.sign_out)) }
          }
        },
      )
    null ->
      Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        CircularProgressIndicator()
      }
  }
}
