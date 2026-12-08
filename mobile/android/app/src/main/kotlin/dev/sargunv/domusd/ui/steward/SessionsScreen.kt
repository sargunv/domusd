package dev.sargunv.domusd.ui.steward

import android.text.format.DateUtils
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.OutlinedCard
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.sargunv.domusd.R
import dev.sargunv.domusd.ui.home.EmptyState

@Composable
fun SessionsScreen(viewModel: SessionsViewModel, onOpen: (String) -> Unit) {
  val state by viewModel.uiState.collectAsStateWithLifecycle()
  Scaffold(
    topBar = { TopAppBar(title = { Text(stringResource(R.string.nav_steward)) }) },
    floatingActionButton = {
      ExtendedFloatingActionButton(
        onClick = { viewModel.newConversation(onOpen) },
        icon = { Icon(painterResource(R.drawable.ic_add), contentDescription = null) },
        text = { Text(stringResource(R.string.new_conversation)) },
      )
    },
  ) { padding ->
    when {
      state.loading ->
        Box(Modifier.fillMaxSize().padding(padding), Alignment.Center) {
          CircularProgressIndicator()
        }
      state.sessions.isEmpty() ->
        EmptyState(
          icon =
            if (state.agentEnabled == false) R.drawable.ic_error else R.drawable.ic_auto_awesome,
          title =
            state.error
              ?: stringResource(
                if (state.agentEnabled == false) R.string.steward_disabled
                else R.string.steward_sessions_empty,
              ),
          body =
            stringResource(
              if (state.agentEnabled == false) R.string.steward_disabled_body
              else R.string.steward_sessions_empty_body,
            ),
          modifier = Modifier.padding(padding),
        )
      else ->
        LazyColumn(modifier = Modifier.fillMaxSize(), contentPadding = padding) {
          if (state.agentEnabled == false) {
            item {
              OutlinedCard(modifier = Modifier.padding(16.dp)) {
                ListItem(
                  supportingContent = { Text(stringResource(R.string.steward_disabled_body)) },
                  leadingContent = {
                    Icon(painterResource(R.drawable.ic_error), contentDescription = null)
                  },
                ) {
                  Text(stringResource(R.string.steward_disabled))
                }
              }
            }
          }
          items(state.sessions, key = { it.id }) { session ->
            ListItem(
              onClick = { onOpen(session.id) },
              supportingContent = {
                Text(
                  DateUtils.getRelativeTimeSpanString(session.updatedAt.toEpochMilliseconds())
                    .toString(),
                )
              },
              leadingContent = {
                Icon(painterResource(R.drawable.ic_chat), contentDescription = null)
              },
              trailingContent =
                if (session.running) {
                  { CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp) }
                } else null,
            ) {
              Text(session.title, maxLines = 1)
            }
          }
        }
    }
  }
}

/** Fills the detail pane on wide windows until a conversation is picked. */
@Composable
fun NoConversationSelected() {
  EmptyState(
    icon = R.drawable.ic_chat,
    title = stringResource(R.string.select_conversation),
    modifier = Modifier.padding(PaddingValues(24.dp)),
  )
}
