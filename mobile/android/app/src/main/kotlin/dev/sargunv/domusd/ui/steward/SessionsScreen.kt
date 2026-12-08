package dev.sargunv.domusd.ui.steward

import android.text.format.DateUtils
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.OutlinedCard
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.sargunv.domusd.R
import dev.sargunv.domusd.api.models.AgentSessionSummary
import dev.sargunv.domusd.ui.asString
import dev.sargunv.domusd.ui.home.EmptyState

@Composable
fun SessionsScreen(viewModel: SessionsViewModel, onOpen: (String) -> Unit) {
  val state by viewModel.uiState.collectAsStateWithLifecycle()
  val snackbarHostState = remember { SnackbarHostState() }

  LifecycleResumeEffect(viewModel) {
    viewModel.refresh()
    onPauseOrDispose {}
  }
  LaunchedEffect(state.createdSessionId) {
    val id = state.createdSessionId ?: return@LaunchedEffect
    viewModel.onCreatedOpened()
    onOpen(id)
  }
  // An empty list shows the error in its place, with Retry.
  val error = state.error?.takeIf { state.sessions.isNotEmpty() }?.asString()
  LaunchedEffect(error) {
    if (error == null) return@LaunchedEffect
    snackbarHostState.showSnackbar(error)
    viewModel.errorShown()
  }

  Scaffold(
    topBar = { TopAppBar(title = { Text(stringResource(R.string.nav_steward)) }) },
    snackbarHost = { SnackbarHost(snackbarHostState) },
    floatingActionButton = {
      if (state.agentEnabled != false) {
        ExtendedFloatingActionButton(
          onClick = { if (!state.creating) viewModel.newConversation() },
          icon = {
            if (state.creating) {
              CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
            } else {
              Icon(painterResource(R.drawable.ic_add), contentDescription = null)
            }
          },
          text = { Text(stringResource(R.string.new_conversation)) },
        )
      }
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
            if (state.error != null) R.drawable.ic_cloud_off
            else if (state.agentEnabled == false) R.drawable.ic_error
            else R.drawable.ic_auto_awesome,
          title =
            state.error?.asString()
              ?: stringResource(
                if (state.agentEnabled == false) R.string.steward_disabled
                else R.string.steward_sessions_empty,
              ),
          body =
            if (state.error != null) null
            else
              stringResource(
                if (state.agentEnabled == false) R.string.steward_disabled_body
                else R.string.steward_sessions_empty_body,
              ),
          modifier = Modifier.padding(padding),
          action =
            if (state.error != null) {
              { Button(onClick = viewModel::refresh) { Text(stringResource(R.string.retry)) } }
            } else null,
        )
      else -> {
        val layoutDirection = LocalLayoutDirection.current
        SessionList(
          sessions = state.sessions,
          agentEnabled = state.agentEnabled,
          onOpen = onOpen,
          // Room below the last row for the floating button.
          contentPadding =
            PaddingValues(
              start = padding.calculateStartPadding(layoutDirection),
              top = padding.calculateTopPadding(),
              end = padding.calculateEndPadding(layoutDirection),
              bottom = padding.calculateBottomPadding() + 88.dp,
            ),
        )
      }
    }
  }
}

@Composable
private fun SessionList(
  sessions: List<AgentSessionSummary>,
  agentEnabled: Boolean?,
  onOpen: (String) -> Unit,
  contentPadding: PaddingValues,
) {
  LazyColumn(modifier = Modifier.fillMaxSize(), contentPadding = contentPadding) {
    if (agentEnabled == false) {
      item(key = "disabled") {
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
    items(sessions, key = { "session:${it.id}" }) { session ->
      ListItem(
        onClick = { onOpen(session.id) },
        supportingContent = {
          Text(
            DateUtils.getRelativeTimeSpanString(session.updatedAt.toEpochMilliseconds()).toString(),
          )
        },
        leadingContent = { Icon(painterResource(R.drawable.ic_chat), contentDescription = null) },
        trailingContent =
          if (session.running) {
            {
              val running = stringResource(R.string.steward_running)
              CircularProgressIndicator(
                Modifier.size(24.dp).semantics { contentDescription = running },
                strokeWidth = 2.dp,
              )
            }
          } else null,
      ) {
        Text(session.title, maxLines = 1, overflow = TextOverflow.Ellipsis)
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
