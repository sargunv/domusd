@file:OptIn(ExperimentalMaterial3ExpressiveApi::class)

package dev.sargunv.domusd.ui.steward

import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleStartEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mikepenz.markdown.m3.Markdown
import dev.sargunv.domusd.R
import dev.sargunv.domusd.api.models.ActiveToolStatus
import dev.sargunv.domusd.api.models.AgentMessagePart
import dev.sargunv.domusd.api.models.AgentReasoningPart
import dev.sargunv.domusd.api.models.AgentTextPart
import dev.sargunv.domusd.api.models.AgentToolCallPart
import dev.sargunv.domusd.data.agent.orderedParts
import dev.sargunv.domusd.ui.asString
import dev.sargunv.domusd.ui.designsystem.DomusdLayout
import dev.sargunv.domusd.ui.designsystem.DomusdShapes
import dev.sargunv.domusd.ui.designsystem.DomusdSpacing
import dev.sargunv.domusd.ui.designsystem.LoadingState

/** One conversation's transcript, the reply streaming in, and the composer. */
@Composable
fun ChatContent(viewModel: ChatViewModel, modifier: Modifier = Modifier) {
  val state by viewModel.uiState.collectAsStateWithLifecycle()
  // The stream runs only while the chat is on screen; coming back reloads and reattaches.
  LifecycleStartEffect(viewModel) {
    viewModel.onVisible()
    onStopOrDispose { viewModel.onHidden() }
  }
  // Follow new content, unless the user has scrolled up to read.
  val listState = rememberLazyListState()
  LaunchedEffect(state.messages.lastOrNull()?.id, state.running, state.liveParts.size) {
    if (listState.firstVisibleItemIndex <= 1) listState.animateScrollToItem(0)
  }
  Column(modifier.fillMaxSize()) {
    if (state.loading) {
      LoadingState(Modifier.weight(1f))
    } else {
      // Reverse layout keeps the newest content pinned above the composer.
      LazyColumn(
        modifier = Modifier.weight(1f).fillMaxWidth(),
        state = listState,
        reverseLayout = true,
        contentPadding = PaddingValues(horizontal = DomusdSpacing.lg, vertical = DomusdSpacing.md),
        verticalArrangement = Arrangement.spacedBy(DomusdSpacing.md, Alignment.Bottom),
        horizontalAlignment = Alignment.CenterHorizontally,
      ) {
        // A failed request (e.g. a send that didn't go through) stays until the next one.
        state.error?.let { error -> item(key = "request-error") { ErrorNote(error.asString()) } }
        state.lastError
          ?.takeIf { !state.running }
          ?.let { error ->
            item(key = "run-error") {
              ErrorNote(stringResource(R.string.steward_run_failed, error))
            }
          }
        if (state.running) item(key = "live") { LiveReply(state.liveParts) }
        items(state.messages.asReversed(), key = { "message:${it.id}" }) { message ->
          if (message.role == "user") UserMessage(message.content)
          else AssistantReply(message.orderedParts(), streaming = false)
        }
      }
    }
    Composer(
      draft = viewModel.composer,
      running = state.running,
      // Sending would cancel the first load; the draft stays editable meanwhile.
      canSend = !state.loading && !state.sending,
      onSend = viewModel::send,
      onCancel = viewModel::cancel,
    )
  }
}

/** The text field and its send or stop button, under the transcript. */
@Composable
fun Composer(
  draft: TextFieldState,
  running: Boolean,
  canSend: Boolean,
  onSend: () -> Unit,
  onCancel: () -> Unit,
) {
  Surface(color = MaterialTheme.colorScheme.surfaceContainer, modifier = Modifier.fillMaxWidth()) {
    Box(contentAlignment = Alignment.Center) {
      Row(
        modifier =
          Modifier.widthIn(max = DomusdLayout.maxConversationWidth)
            .fillMaxWidth()
            .padding(horizontal = DomusdSpacing.md, vertical = DomusdSpacing.sm),
        verticalAlignment = Alignment.Bottom,
        horizontalArrangement = Arrangement.spacedBy(DomusdSpacing.sm),
      ) {
        OutlinedTextField(
          state = draft,
          modifier = Modifier.weight(1f),
          placeholder = { Text(stringResource(R.string.message_placeholder)) },
          lineLimits = TextFieldLineLimits.MultiLine(maxHeightInLines = 5),
          keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
          shape = DomusdShapes.composerField,
        )
        if (running) {
          FilledIconButton(
            onClick = onCancel,
            modifier = Modifier.padding(bottom = 4.dp).size(48.dp),
            colors =
              IconButtonDefaults.filledIconButtonColors(
                containerColor = MaterialTheme.colorScheme.errorContainer,
                contentColor = MaterialTheme.colorScheme.onErrorContainer,
              ),
          ) {
            Icon(painterResource(R.drawable.ic_stop), stringResource(R.string.stop))
          }
        } else {
          FilledIconButton(
            onClick = onSend,
            enabled = canSend && draft.text.isNotBlank(),
            modifier = Modifier.padding(bottom = 4.dp).size(48.dp),
          ) {
            Icon(painterResource(R.drawable.ic_send), stringResource(R.string.send))
          }
        }
      }
    }
  }
}

@Composable
private fun UserMessage(text: String) {
  // The inset start padding keeps a long message from spanning the whole width.
  Box(
    Modifier.widthIn(max = DomusdLayout.maxConversationWidth).fillMaxWidth().padding(start = 56.dp),
    contentAlignment = Alignment.CenterEnd,
  ) {
    Surface(
      shape = DomusdShapes.userBubble,
      color = MaterialTheme.colorScheme.primaryContainer,
      contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
    ) {
      Text(
        text,
        style = MaterialTheme.typography.bodyLarge,
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 10.dp),
      )
    }
  }
}

/** The reply in progress: what the steward is doing now, then whatever it has said so far. */
@Composable
private fun LiveReply(parts: List<AgentMessagePart>) {
  val runningTool =
    (parts.lastOrNull() as? AgentToolCallPart)?.takeIf {
      it.status == ActiveToolStatus.RUNNING
    }
  val showsText = parts.lastOrNull() is AgentTextPart
  Column(
    Modifier.widthIn(max = DomusdLayout.maxConversationWidth).fillMaxWidth(),
    verticalArrangement = Arrangement.spacedBy(DomusdSpacing.sm),
  ) {
    if (parts.isNotEmpty()) AssistantReply(parts, streaming = true)
    if (!showsText) {
      Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        modifier =
          Modifier.padding(start = DomusdSpacing.xs).semantics {
            liveRegion = LiveRegionMode.Polite
          },
      ) {
        LoadingIndicator(Modifier.size(24.dp))
        Text(
          if (runningTool != null) stringResource(R.string.tool_running, runningTool.tool)
          else stringResource(R.string.steward_thinking),
          style = MaterialTheme.typography.labelLarge,
          color = MaterialTheme.colorScheme.primary,
        )
      }
    }
  }
}

/** Reasoning, tool calls and text, in the order the steward produced them. */
@Composable
private fun AssistantReply(parts: List<AgentMessagePart>, streaming: Boolean) {
  Column(
    Modifier.widthIn(max = DomusdLayout.maxConversationWidth).fillMaxWidth(),
    verticalArrangement = Arrangement.spacedBy(DomusdSpacing.sm),
  ) {
    parts.forEachIndexed { index, part ->
      when (part) {
        is AgentReasoningPart ->
          Reasoning(part.text, thinking = streaming && index == parts.lastIndex)
        is AgentToolCallPart -> ToolCall(part)
        is AgentTextPart ->
          if (part.text.isNotBlank()) {
            Markdown(part.text.trim(), modifier = Modifier.fillMaxWidth())
          }
      }
    }
  }
}

/** Collapsed to its label until tapped; "Thinking…" while it streams, "Thought" after. */
@Composable
private fun Reasoning(text: String, thinking: Boolean) {
  var expanded by rememberSaveable { mutableStateOf(false) }
  val stateLabel = stringResource(if (expanded) R.string.expanded else R.string.collapsed)
  Column(
    Modifier.fillMaxWidth()
      .heightIn(min = 40.dp)
      .clickable(
        onClickLabel = stringResource(if (expanded) R.string.collapse else R.string.expand),
      ) {
        expanded = !expanded
      }
      .semantics { stateDescription = stateLabel }
      .padding(vertical = DomusdSpacing.xs)
      .animateContentSize(),
    verticalArrangement = Arrangement.Center,
  ) {
    Row(verticalAlignment = Alignment.CenterVertically) {
      Icon(
        painterResource(R.drawable.ic_auto_awesome),
        contentDescription = null,
        tint = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.size(16.dp),
      )
      Text(
        stringResource(if (thinking) R.string.steward_thinking else R.string.steward_thought),
        style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(start = DomusdSpacing.sm),
      )
    }
    if (expanded) {
      Text(
        text.trim(),
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(start = 24.dp, top = DomusdSpacing.xs),
      )
    }
  }
}

@Composable
private fun ToolCall(part: AgentToolCallPart) {
  val (icon, label, color) =
    when (part.status) {
      ActiveToolStatus.ERROR ->
        Triple(R.drawable.ic_error, R.string.tool_error, MaterialTheme.colorScheme.error)
      ActiveToolStatus.RUNNING ->
        Triple(
          R.drawable.ic_tune,
          R.string.tool_running,
          MaterialTheme.colorScheme.onSurfaceVariant,
        )
      else ->
        Triple(
          R.drawable.ic_check_circle,
          R.string.tool_ok,
          MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
  Row(
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(DomusdSpacing.sm),
  ) {
    Icon(
      painterResource(icon),
      contentDescription = null,
      tint = color,
      modifier = Modifier.size(16.dp),
    )
    Text(
      stringResource(label, part.tool),
      style = MaterialTheme.typography.labelLarge,
      color = color,
      maxLines = 1,
      overflow = TextOverflow.Ellipsis,
    )
  }
}

@Composable
private fun ErrorNote(text: String) {
  Surface(
    color = MaterialTheme.colorScheme.errorContainer,
    contentColor = MaterialTheme.colorScheme.onErrorContainer,
    shape = DomusdShapes.messageBubble,
    modifier = Modifier.widthIn(max = DomusdLayout.maxConversationWidth).fillMaxWidth(),
  ) {
    Row(
      Modifier.padding(DomusdSpacing.lg),
      horizontalArrangement = Arrangement.spacedBy(DomusdSpacing.md),
    ) {
      Icon(painterResource(R.drawable.ic_error), contentDescription = null)
      Text(text, style = MaterialTheme.typography.bodyMedium)
    }
  }
}
