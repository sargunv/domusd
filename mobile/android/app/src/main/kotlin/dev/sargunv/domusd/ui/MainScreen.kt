package dev.sargunv.domusd.ui

import androidx.activity.compose.BackHandler
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.animation.AnimatedContent
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.navigation3.rememberViewModelStoreNavEntryDecorator
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.runtime.rememberSaveableStateHolderNavEntryDecorator
import androidx.navigation3.ui.NavDisplay
import dev.sargunv.domusd.R
import dev.sargunv.domusd.data.DomusdApi
import dev.sargunv.domusd.ui.designsystem.DomusdMotion
import dev.sargunv.domusd.ui.home.HomeScreen
import dev.sargunv.domusd.ui.home.HomeViewModel
import dev.sargunv.domusd.ui.settings.SettingsScreen
import dev.sargunv.domusd.ui.settings.SettingsViewModel
import dev.sargunv.domusd.ui.steward.StewardScreen
import dev.sargunv.domusd.ui.steward.StewardViewModel
import kotlinx.serialization.Serializable

@Serializable data object TabsRoute : NavKey

@Serializable data object SettingsRoute : NavKey

private enum class Tab(
  @StringRes val label: Int,
  @DrawableRes val icon: Int,
  @DrawableRes val selectedIcon: Int,
) {
  Home(R.string.nav_home, R.drawable.ic_home, R.drawable.ic_home_filled),
  Steward(R.string.nav_steward, R.drawable.ic_auto_awesome, R.drawable.ic_auto_awesome_filled),
}

/**
 * The signed-in app: Home and Steward tabs, with Settings pushed over them. Push, Back and
 * predictive Back share one motion.
 */
@Composable
fun MainScreen(api: DomusdApi) {
  val backStack = rememberNavBackStack(TabsRoute)
  NavDisplay(
    backStack = backStack,
    onBack = { backStack.removeLastOrNull() },
    entryDecorators =
      listOf(
        rememberSaveableStateHolderNavEntryDecorator(),
        rememberViewModelStoreNavEntryDecorator(),
      ),
    transitionSpec = { DomusdMotion.forward() },
    popTransitionSpec = { DomusdMotion.pop() },
    predictivePopTransitionSpec = { DomusdMotion.pop() },
    entryProvider =
      entryProvider {
        entry<TabsRoute> { Tabs(api, onOpenSettings = { backStack.add(SettingsRoute) }) }
        entry<SettingsRoute> {
          SettingsScreen(
            viewModel(factory = SettingsViewModel.factory(api)),
            onBack = { backStack.removeLastOrNull() },
          )
        }
      },
  )
}

/**
 * A navigation bar, rail or drawer (by window size) over the tabs. Each tab keeps its scroll
 * position and ViewModel while the other shows; Back from Steward returns Home.
 */
@Composable
private fun Tabs(api: DomusdApi, onOpenSettings: () -> Unit) {
  var current by rememberSaveable { mutableStateOf(Tab.Home) }
  val home: HomeViewModel = viewModel(factory = HomeViewModel.factory(api))
  val steward: StewardViewModel = viewModel(factory = StewardViewModel.factory(api))
  val saveableState = rememberSaveableStateHolder()
  BackHandler(enabled = current != Tab.Home) { current = Tab.Home }

  NavigationSuiteScaffold(
    navigationSuiteItems = {
      Tab.entries.forEach { tab ->
        val selected = tab == current
        item(
          selected = selected,
          onClick = { current = tab },
          icon = {
            Icon(
              painterResource(if (selected) tab.selectedIcon else tab.icon),
              contentDescription = null,
            )
          },
          label = { Text(stringResource(tab.label)) },
        )
      }
    },
  ) {
    AnimatedContent(
      targetState = current,
      transitionSpec = { DomusdMotion.fadeThrough() },
      label = "tab",
    ) { tab ->
      saveableState.SaveableStateProvider(tab.name) {
        when (tab) {
          Tab.Home -> HomeScreen(home, onOpenSettings = onOpenSettings)
          Tab.Steward -> StewardScreen(steward, api)
        }
      }
    }
  }
}
