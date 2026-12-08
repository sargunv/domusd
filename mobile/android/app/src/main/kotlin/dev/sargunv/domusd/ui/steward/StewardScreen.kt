@file:OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)

package dev.sargunv.domusd.ui.steward

import android.text.format.DateUtils
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SuggestionChip
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringArrayResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import dev.sargunv.domusd.R
import dev.sargunv.domusd.api.models.AgentSessionSummary
import dev.sargunv.domusd.data.DomusdApi
import dev.sargunv.domusd.ui.asString
import dev.sargunv.domusd.ui.designsystem.DomusdLayout
import dev.sargunv.domusd.ui.designsystem.DomusdSpacing
import dev.sargunv.domusd.ui.designsystem.EmptyState
import dev.sargunv.domusd.ui.designsystem.ErrorState
import dev.sargunv.domusd.ui.designsystem.LoadingState
import kotlin.time.Clock

/**
 * The steward tab: one conversation at a time, with past ones in a history sheet and a fresh one a
 * tap away.
 */
@Composable
fun StewardScreen(viewModel: StewardViewModel, api: DomusdApi) {
  val state by viewModel.uiState.collectAsStateWithLifecycle()
  val snackbarHostState = remember { SnackbarHostState() }
  var historyOpen by rememberSaveable { mutableStateOf(false) }
  val selectedId = state.selectedId
  val chat = selectedId?.let { id ->
    viewModel<ChatViewModel>(key = "chat:$id", factory = ChatViewModel.factory(api, id))
  }
  val chatTitle = chat?.uiState?.collectAsStateWithLifecycle()?.value?.title

  val message = state.message?.asString()
  LaunchedEffect(message) {
    if (message == null) return@LaunchedEffect
    snackbarHostState.showSnackbar(message)
    viewModel.messageShown()
  }

  Scaffold(
    topBar = {
      TopAppBar(
        title = {
          Text(
            chatTitle?.takeUnless { selectedId == null || it.isBlank() }
              ?: stringResource(R.string.nav_steward),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
          )
        },
        actions = {
          if (state.agentEnabled != false) {
            IconButton(onClick = { historyOpen = true }) {
              Icon(
                painterResource(R.drawable.ic_history),
                stringResource(R.string.conversations),
              )
            }
            IconButton(onClick = viewModel::newConversation, enabled = selectedId != null) {
              Icon(
                painterResource(R.drawable.ic_edit_square),
                stringResource(R.string.new_conversation),
              )
            }
          }
        },
      )
    },
    snackbarHost = { SnackbarHost(snackbarHostState) },
  ) { padding ->
    val content = Modifier.fillMaxSize().padding(padding)
    when {
      state.agentEnabled == false ->
        EmptyState(
          icon = R.drawable.ic_auto_awesome,
          title = stringResource(R.string.steward_disabled),
          description = stringResource(R.string.steward_disabled_body),
          modifier = content,
        )
      chat != null -> ChatContent(chat, modifier = content)
      state.loading -> LoadingState(content)
      state.loadError != null ->
        ErrorState(state.loadError!!.asString(), onRetry = viewModel::refresh, modifier = content)
      else ->
        NewConversation(
          viewModel = viewModel,
          starting = state.starting,
          modifier = content,
        )
    }
  }

  if (historyOpen) {
    ModalBottomSheet(onDismissRequest = { historyOpen = false }) {
      History(
        sessions = state.sessions,
        selectedId = selectedId,
        onSelect = {
          historyOpen = false
          viewModel.select(it)
        },
        onDelete = viewModel::delete,
      )
    }
  }
}

/** A blank conversation: what the steward can do, a few prompts to start from, and the composer. */
@Composable
private fun NewConversation(
  viewModel: StewardViewModel,
  starting: Boolean,
  modifier: Modifier = Modifier,
) {
  Column(modifier) {
    Box(
      Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()),
      contentAlignment = Alignment.BottomCenter,
    ) {
      Column(
        modifier =
          Modifier.widthIn(max = DomusdLayout.maxConversationWidth)
            .fillMaxWidth()
            .padding(horizontal = DomusdSpacing.xl, vertical = DomusdSpacing.xxl),
        verticalArrangement = Arrangement.spacedBy(DomusdSpacing.md),
      ) {
        Box(
          Modifier.size(56.dp)
            .background(MaterialTheme.colorScheme.primaryContainer, MaterialTheme.shapes.large),
          contentAlignment = Alignment.Center,
        ) {
          Icon(
            painterResource(R.drawable.ic_auto_awesome_filled),
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onPrimaryContainer,
            modifier = Modifier.size(28.dp),
          )
        }
        Text(
          stringResource(R.string.steward_greeting),
          style = MaterialTheme.typography.headlineSmall,
        )
        Text(
          stringResource(R.string.steward_greeting_body),
          style = MaterialTheme.typography.bodyMedium,
          color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (starting) {
          Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
          ) {
            LoadingIndicator(Modifier.size(24.dp))
            Text(
              stringResource(R.string.steward_starting),
              style = MaterialTheme.typography.labelLarge,
              color = MaterialTheme.colorScheme.primary,
            )
          }
        } else {
          Column(verticalArrangement = Arrangement.spacedBy(DomusdSpacing.xs)) {
            stringArrayResource(R.array.steward_starters).forEach { prompt ->
              SuggestionChip(onClick = { viewModel.start(prompt) }, label = { Text(prompt) })
            }
          }
        }
      }
    }
    Composer(
      draft = viewModel.newDraft,
      running = false,
      canSend = !starting,
      onSend = { viewModel.start() },
      onCancel = {},
    )
  }
}

@Composable
private fun History(
  sessions: List<AgentSessionSummary>,
  selectedId: String?,
  onSelect: (String) -> Unit,
  onDelete: (String) -> Unit,
) {
  Column(Modifier.fillMaxWidth().padding(bottom = DomusdSpacing.xxl)) {
    Text(
      stringResource(R.string.conversations),
      style = MaterialTheme.typography.titleMedium,
      modifier = Modifier.padding(horizontal = DomusdSpacing.xl, vertical = DomusdSpacing.sm),
    )
    HorizontalDivider()
    if (sessions.isEmpty()) {
      Text(
        stringResource(R.string.steward_sessions_empty),
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(DomusdSpacing.xl),
      )
      return@Column
    }
    val now = Clock.System.now().toEpochMilliseconds()
    LazyColumn {
      items(sessions, key = { it.id }) { session ->
        HistoryRow(
          session = session,
          selected = session.id == selectedId,
          now = now,
          onClick = { onSelect(session.id) },
          onDelete = { onDelete(session.id) },
          modifier = Modifier.animateItem(),
        )
      }
    }
  }
}

/** Swipe either way to delete; TalkBack offers the same as an action. */
@Composable
private fun HistoryRow(
  session: AgentSessionSummary,
  selected: Boolean,
  now: Long,
  onClick: () -> Unit,
  onDelete: () -> Unit,
  modifier: Modifier = Modifier,
) {
  val dismiss = rememberSwipeToDismissBoxState()
  val deleteLabel = stringResource(R.string.delete)
  val runningLabel = stringResource(R.string.steward_running)
  SwipeToDismissBox(
    state = dismiss,
    modifier = modifier,
    onDismiss = { if (it != SwipeToDismissBoxValue.Settled) onDelete() },
    backgroundContent = {
      Box(
        Modifier.fillMaxSize()
          .background(MaterialTheme.colorScheme.errorContainer)
          .padding(horizontal = DomusdSpacing.xl),
        contentAlignment =
          if (dismiss.dismissDirection == SwipeToDismissBoxValue.StartToEnd) Alignment.CenterStart
          else Alignment.CenterEnd,
      ) {
        Icon(
          painterResource(R.drawable.ic_delete),
          contentDescription = null,
          tint = MaterialTheme.colorScheme.onErrorContainer,
        )
      }
    },
  ) {
    ListItem(
      onClick = onClick,
      // The sheet's own surface shows through, so the row reads as part of it.
      colors =
        ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
      modifier =
        Modifier.semantics {
          customActions = listOf(CustomAccessibilityAction(deleteLabel) { onDelete().let { true } })
        },
      supportingContent = { Text(relativeTime(session.updatedAt.toEpochMilliseconds(), now)) },
      trailingContent =
        if (session.running) {
          {
            LoadingIndicator(Modifier.size(24.dp).semantics { contentDescription = runningLabel })
          }
        } else null,
    ) {
      Text(
        session.title,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
      )
    }
  }
}

/**
 * "5 minutes ago". A time a little ahead of this device's clock (the server's runs fast) reads as
 * now rather than "in 0 minutes".
 */
@Composable
private fun relativeTime(time: Long, now: Long): String =
  if (now - time < DateUtils.MINUTE_IN_MILLIS) stringResource(R.string.just_now)
  else DateUtils.getRelativeTimeSpanString(time, now, DateUtils.MINUTE_IN_MILLIS).toString()
