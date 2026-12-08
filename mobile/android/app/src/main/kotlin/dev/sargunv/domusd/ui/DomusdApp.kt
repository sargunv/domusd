package dev.sargunv.domusd.ui

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.navigation3.rememberViewModelStoreNavEntryDecorator
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberDecoratedNavEntries
import androidx.navigation3.runtime.rememberSaveableStateHolderNavEntryDecorator
import dev.sargunv.domusd.DomusdApplication
import dev.sargunv.domusd.data.AuthState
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
    val entries =
      rememberDecoratedNavEntries(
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
              // Keyed so every screen and ViewModel starts fresh for a new session.
              key(api.session) { MainScreen(api) }
            }
          },
      )
    entries.last().Content()
  }
}
