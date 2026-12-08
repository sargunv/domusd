package dev.sargunv.domusd.ui

import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.adaptive.ExperimentalMaterial3AdaptiveApi
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.material3.adaptive.navigation3.ListDetailSceneStrategy
import androidx.compose.material3.adaptive.navigation3.rememberListDetailSceneStrategy
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffoldDefaults
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteType
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.navigation3.rememberViewModelStoreNavEntryDecorator
import androidx.navigation3.runtime.NavBackStack
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.runtime.rememberSaveableStateHolderNavEntryDecorator
import androidx.navigation3.ui.NavDisplay
import androidx.window.core.layout.WindowSizeClass
import dev.sargunv.domusd.R
import dev.sargunv.domusd.data.DomusdApi
import dev.sargunv.domusd.ui.home.HomeScreen
import dev.sargunv.domusd.ui.home.HomeViewModel
import dev.sargunv.domusd.ui.settings.SettingsScreen
import dev.sargunv.domusd.ui.settings.SettingsViewModel
import dev.sargunv.domusd.ui.steward.ChatScreen
import dev.sargunv.domusd.ui.steward.ChatViewModel
import dev.sargunv.domusd.ui.steward.NoConversationSelected
import dev.sargunv.domusd.ui.steward.SessionsScreen
import dev.sargunv.domusd.ui.steward.SessionsViewModel
import kotlinx.serialization.Serializable

@Serializable data object HomeRoute : NavKey

@Serializable data object StewardRoute : NavKey

@Serializable data class ChatRoute(val sessionId: String) : NavKey

@Serializable data object SettingsRoute : NavKey

private enum class TopLevelDestination(
  val route: NavKey,
  @StringRes val label: Int,
  @DrawableRes val icon: Int,
  @DrawableRes val selectedIcon: Int,
) {
  Home(HomeRoute, R.string.nav_home, R.drawable.ic_home, R.drawable.ic_home_filled),
  Steward(
    StewardRoute,
    R.string.nav_steward,
    R.drawable.ic_auto_awesome,
    R.drawable.ic_auto_awesome_filled,
  ),
  Settings(
    SettingsRoute,
    R.string.nav_settings,
    R.drawable.ic_settings,
    R.drawable.ic_settings_filled,
  ),
}

/**
 * The signed-in app: a navigation bar, rail or drawer (by window size) over a single Navigation 3
 * back stack. Home always sits at the bottom of the stack, so Back from another tab returns there.
 * Steward shows its conversations and the open chat side by side on wide windows.
 */
@OptIn(ExperimentalMaterial3AdaptiveApi::class)
@Composable
fun MainScreen(api: DomusdApi) {
  val backStack = rememberNavBackStack(HomeRoute)
  val selected = TopLevelDestination.entries.lastOrNull { it.route in backStack }
  val adaptiveInfo = currentWindowAdaptiveInfoV2()
  val compact =
    !adaptiveInfo.windowSizeClass.isWidthAtLeastBreakpoint(
      WindowSizeClass.WIDTH_DP_MEDIUM_LOWER_BOUND,
    )
  // A chat needs the whole height for its composer on phones.
  val layoutType =
    if (compact && backStack.lastOrNull() is ChatRoute) NavigationSuiteType.None
    else NavigationSuiteScaffoldDefaults.navigationSuiteType(adaptiveInfo)

  NavigationSuiteScaffold(
    layoutType = layoutType,
    navigationSuiteItems = {
      TopLevelDestination.entries.forEach { destination ->
        val isSelected = destination == selected
        item(
          selected = isSelected,
          onClick = { backStack.showTopLevel(destination.route) },
          icon = {
            Icon(
              painterResource(if (isSelected) destination.selectedIcon else destination.icon),
              contentDescription = null,
            )
          },
          label = { Text(stringResource(destination.label)) },
        )
      }
    },
  ) {
    NavDisplay(
      backStack = backStack,
      onBack = { backStack.removeLastOrNull() },
      sceneStrategies = listOf(rememberListDetailSceneStrategy()),
      entryDecorators =
        listOf(
          rememberSaveableStateHolderNavEntryDecorator(),
          rememberViewModelStoreNavEntryDecorator(),
        ),
      entryProvider =
        entryProvider {
          entry<HomeRoute> { HomeScreen(viewModel(factory = HomeViewModel.factory(api))) }
          entry<StewardRoute>(
            metadata =
              ListDetailSceneStrategy.listPane(detailPlaceholder = { NoConversationSelected() }),
          ) {
            SessionsScreen(
              viewModel = viewModel(factory = SessionsViewModel.factory(api)),
              onOpen = { backStack.showChat(it) },
            )
          }
          entry<ChatRoute>(metadata = ListDetailSceneStrategy.detailPane()) { route ->
            ChatScreen(
              viewModel = viewModel(factory = ChatViewModel.factory(api, route.sessionId)),
              onBack = { backStack.removeLastOrNull() },
            )
          }
          entry<SettingsRoute> {
            SettingsScreen(viewModel(factory = SettingsViewModel.factory(api)))
          }
        },
    )
  }
}

private fun NavBackStack<NavKey>.showTopLevel(route: NavKey) {
  clear()
  add(HomeRoute)
  if (route != HomeRoute) add(route)
}

/** Opens a chat, replacing whichever one is open so Back returns to the list. */
private fun NavBackStack<NavKey>.showChat(sessionId: String) {
  if (lastOrNull() is ChatRoute) removeAt(lastIndex)
  add(ChatRoute(sessionId))
}
