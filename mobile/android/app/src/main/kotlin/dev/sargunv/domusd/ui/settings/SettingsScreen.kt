package dev.sargunv.domusd.ui.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.sargunv.domusd.R

@Composable
fun SettingsScreen(viewModel: SettingsViewModel) {
  val state by viewModel.uiState.collectAsStateWithLifecycle()
  var confirmSignOut by rememberSaveable { mutableStateOf(false) }
  val homeName = state.health?.homeName ?: state.serverUrl

  Scaffold(
    containerColor = MaterialTheme.colorScheme.surfaceContainer,
    topBar = {
      TopAppBar(
        title = { Text(stringResource(R.string.nav_settings)) },
        colors =
          TopAppBarDefaults.topAppBarColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainer,
          ),
      )
    },
  ) { padding ->
    Column(
      modifier =
        Modifier.fillMaxSize()
          .padding(padding)
          .verticalScroll(rememberScrollState())
          .padding(horizontal = 16.dp),
      horizontalAlignment = Alignment.CenterHorizontally,
    ) {
      Section(stringResource(R.string.settings_server)) {
        val rows =
          listOfNotNull<@Composable (Int, Int) -> Unit>(
            { index, count ->
              Row(index, count, R.drawable.ic_home, homeName, state.serverUrl)
            },
            state.health?.let { health ->
              { index, count ->
                Row(index, count, null, stringResource(R.string.settings_version), health.version)
              }
            },
          )
        rows.forEachIndexed { index, row -> row(index, rows.size) }
      }
      Section(stringResource(R.string.settings_account)) {
        val user = state.user
        val rows =
          buildList<@Composable (Int, Int) -> Unit> {
            if (user != null) {
              add { index, count ->
                Row(index, count, R.drawable.ic_key, user.displayName, user.email ?: user.username)
              }
              add { index, count ->
                Row(
                  index,
                  count,
                  null,
                  stringResource(R.string.settings_role),
                  user.role.value.replaceFirstChar(Char::uppercase),
                )
              }
            }
            add { index, count ->
              SegmentedListItem(
                onClick = { confirmSignOut = true },
                shapes = ListItemDefaults.segmentedShapes(index = index, count = count),
                colors = ListItemDefaults.segmentedColors(),
                leadingContent = {
                  Icon(
                    painterResource(R.drawable.ic_logout),
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.error,
                  )
                },
              ) {
                Text(stringResource(R.string.sign_out), color = MaterialTheme.colorScheme.error)
              }
            }
          }
        rows.forEachIndexed { index, row -> row(index, rows.size) }
      }
    }
  }

  if (confirmSignOut) {
    AlertDialog(
      onDismissRequest = { confirmSignOut = false },
      icon = { Icon(painterResource(R.drawable.ic_logout), contentDescription = null) },
      title = { Text(stringResource(R.string.sign_out_confirm, homeName)) },
      confirmButton = {
        TextButton(
          onClick = {
            confirmSignOut = false
            viewModel.signOut()
          },
        ) {
          Text(stringResource(R.string.sign_out))
        }
      },
      dismissButton = {
        TextButton(onClick = { confirmSignOut = false }) { Text(stringResource(R.string.cancel)) }
      },
    )
  }
}

@Composable
private fun Section(title: String, content: @Composable () -> Unit) {
  Column(
    modifier = Modifier.widthIn(max = 720.dp).fillMaxWidth(),
    verticalArrangement = Arrangement.spacedBy(ListItemDefaults.SegmentedGap),
  ) {
    Text(
      title,
      style = MaterialTheme.typography.titleSmall,
      color = MaterialTheme.colorScheme.primary,
      modifier = Modifier.padding(start = 16.dp, top = 24.dp, bottom = 8.dp),
    )
    content()
  }
}

@Composable
private fun Row(index: Int, count: Int, icon: Int?, headline: String, supporting: String) {
  SegmentedListItem(
    shapes = ListItemDefaults.segmentedShapes(index = index, count = count),
    colors = ListItemDefaults.segmentedColors(),
    leadingContent = icon?.let { { Icon(painterResource(it), contentDescription = null) } },
    supportingContent = { Text(supporting) },
  ) {
    Text(headline)
  }
}
