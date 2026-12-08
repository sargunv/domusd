package dev.sargunv.domusd.ui

import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.adaptive.ExperimentalMaterial3AdaptiveApi
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.material3.adaptive.layout.calculatePaneScaffoldDirective
import androidx.compose.material3.adaptive.navigation3.ListDetailSceneStrategy
import androidx.compose.material3.adaptive.navigation3.rememberListDetailSceneStrategy
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffoldDefaults
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteType
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.navigation3.rememberViewModelStoreNavEntryDecorator
import androidx.navigation3.runtime.NavBackStack
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberDecoratedNavEntries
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
 * The signed-in app: a navigation bar, rail or drawer (by window size) over one saveable Navigation
 * 3 back stack per destination, so switching tabs keeps an open chat. Home sits under the others,
 * so Back from another tab's root returns there. Steward shows its conversations and the open chat
 * side by side on wide windows.
 */
@OptIn(ExperimentalMaterial3AdaptiveApi::class)
@Composable
fun MainScreen(api: DomusdApi) {
  var current by rememberSaveable { mutableStateOf(TopLevelDestination.Home) }
  val backStacks =
    TopLevelDestination.entries.associateWith { key(it) { rememberNavBackStack(it.route) } }
  val currentStack = backStacks.getValue(current)
  val adaptiveInfo = currentWindowAdaptiveInfoV2()
  val directive = calculatePaneScaffoldDirective(adaptiveInfo)
  // Entries outlive a recomposition, so they read these at call time rather than capture them.
  val listBesideDetail by rememberUpdatedState(directive.maxHorizontalPartitions > 1)
  val compact =
    !adaptiveInfo.windowSizeClass.isWidthAtLeastBreakpoint(
      WindowSizeClass.WIDTH_DP_MEDIUM_LOWER_BOUND,
    )
  // A chat needs the whole height for its composer on phones.
  val layoutType =
    if (compact && currentStack.lastOrNull() is ChatRoute) NavigationSuiteType.None
    else NavigationSuiteScaffoldDefaults.navigationSuiteType(adaptiveInfo)

  val goBack: () -> Unit = {
    val stack = backStacks.getValue(current)
    if (stack.size > 1) stack.removeAt(stack.lastIndex) else current = TopLevelDestination.Home
  }
  val entryProvider =
    entryProvider<NavKey> {
      entry<HomeRoute> { HomeScreen(viewModel(factory = HomeViewModel.factory(api))) }
      entry<StewardRoute>(
        metadata =
          ListDetailSceneStrategy.listPane(detailPlaceholder = { NoConversationSelected() }),
      ) {
        SessionsScreen(
          viewModel = viewModel(factory = SessionsViewModel.factory(api)),
          onOpen = { backStacks.getValue(TopLevelDestination.Steward).showChat(it) },
        )
      }
      entry<ChatRoute>(metadata = ListDetailSceneStrategy.detailPane()) { route ->
        ChatScreen(
          viewModel = viewModel(factory = ChatViewModel.factory(api, route.sessionId)),
          onBack = if (listBesideDetail) null else goBack,
        )
      }
      entry<SettingsRoute> { SettingsScreen(viewModel(factory = SettingsViewModel.factory(api))) }
    }
  // Every stack keeps its entries' saved state and ViewModels while another tab is showing.
  val entries = backStacks.mapValues { (destination, stack) ->
    key(destination) {
      rememberDecoratedNavEntries(
        backStack = stack,
        entryDecorators =
          listOf(
            rememberSaveableStateHolderNavEntryDecorator(),
            rememberViewModelStoreNavEntryDecorator(),
          ),
        entryProvider = entryProvider,
      )
    }
  }
  val home = entries.getValue(TopLevelDestination.Home)

  NavigationSuiteScaffold(
    layoutType = layoutType,
    navigationSuiteItems = {
      TopLevelDestination.entries.forEach { destination ->
        val isSelected = destination == current
        item(
          selected = isSelected,
          onClick = {
            // Choosing the open tab again goes back to its root.
            if (isSelected) backStacks.getValue(destination).popToRoot()
            current = destination
          },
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
      entries = if (current == TopLevelDestination.Home) home else home + entries.getValue(current),
      onBack = goBack,
      sceneStrategies = listOf(rememberListDetailSceneStrategy(directive = directive)),
    )
  }
}

private fun NavBackStack<NavKey>.popToRoot() {
  while (size > 1) removeAt(lastIndex)
}

/** Opens a chat, replacing whichever one is open so Back returns to the list. */
private fun NavBackStack<NavKey>.showChat(sessionId: String) {
  if (lastOrNull() is ChatRoute) removeAt(lastIndex)
  add(ChatRoute(sessionId))
}
