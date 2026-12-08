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
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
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
import dev.sargunv.domusd.api.models.ActiveToolStatus
import dev.sargunv.domusd.api.models.AgentMessage
import dev.sargunv.domusd.api.models.AgentMessagePart
import dev.sargunv.domusd.api.models.AgentReasoningPart
import dev.sargunv.domusd.api.models.AgentTextPart
import dev.sargunv.domusd.api.models.AgentToolCallPart
import dev.sargunv.domusd.data.agent.orderedParts

@Composable
fun ChatScreen(viewModel: ChatViewModel, onBack: () -> Unit) {
  val state by viewModel.uiState.collectAsStateWithLifecycle()
  Scaffold(
    topBar = {
      TopAppBar(
        title = { Text(state.title, maxLines = 1) },
        navigationIcon = {
          IconButton(onClick = onBack) {
            Icon(painterResource(R.drawable.ic_arrow_back), stringResource(R.string.back))
          }
        },
      )
    },
    bottomBar = { Composer(viewModel, state) },
  ) { padding ->
    if (state.loading) {
      Box(Modifier.fillMaxSize().padding(padding), Alignment.Center) { CircularProgressIndicator() }
      return@Scaffold
    }
    // Reverse layout keeps the newest message pinned above the composer.
    LazyColumn(
      modifier = Modifier.fillMaxSize(),
      contentPadding =
        PaddingValues(
          top = padding.calculateTopPadding() + 8.dp,
          bottom = padding.calculateBottomPadding() + 8.dp,
          start = 16.dp,
          end = 16.dp,
        ),
      reverseLayout = true,
      verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.Bottom),
      horizontalAlignment = Alignment.CenterHorizontally,
    ) {
      // A failed request (e.g. no agent model configured) stays until the next send.
      state.error?.let { error -> item(key = "request-error") { ErrorCard(error) } }
      state.lastError
        ?.takeIf { !state.running }
        ?.let { error ->
          item(key = "error") { ErrorCard(stringResource(R.string.steward_run_failed, error)) }
        }
      if (state.running) {
        item(key = "live") { LiveReply(state.liveParts) }
      }
      items(state.messages.asReversed(), key = { it.id }) { message -> Message(message) }
    }
  }
}

@Composable
private fun Composer(viewModel: ChatViewModel, state: ChatUiState) {
  Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
    Row(
      modifier = Modifier.fillMaxWidth().navigationBarsPadding().imePadding().padding(12.dp),
      verticalAlignment = Alignment.CenterVertically,
      horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
      OutlinedTextField(
        state = viewModel.composer,
        modifier = Modifier.weight(1f),
        placeholder = { Text(stringResource(R.string.message_placeholder)) },
        lineLimits = TextFieldLineLimits.MultiLine(maxHeightInLines = 5),
        shape = RoundedCornerShape(28.dp),
      )
      if (state.running) {
        FilledIconButton(onClick = viewModel::cancel) {
          Icon(painterResource(R.drawable.ic_stop), stringResource(R.string.stop))
        }
      } else {
        FilledIconButton(onClick = viewModel::send, enabled = !state.sending) {
          Icon(painterResource(R.drawable.ic_send), stringResource(R.string.send))
        }
      }
    }
  }
}

@Composable
private fun Message(message: AgentMessage) {
  if (message.role == "user") {
    Box(Modifier.widthIn(max = 720.dp).fillMaxWidth(), contentAlignment = Alignment.CenterEnd) {
      Surface(
        shape = RoundedCornerShape(20.dp, 20.dp, 4.dp, 20.dp),
        color = MaterialTheme.colorScheme.primaryContainer,
        modifier = Modifier.widthIn(max = 560.dp),
      ) {
        Text(message.content, modifier = Modifier.padding(horizontal = 16.dp, vertical = 10.dp))
      }
    }
  } else {
    Parts(message.orderedParts())
  }
}

@Composable
private fun LiveReply(parts: List<AgentMessagePart>) {
  Column(
    Modifier.widthIn(max = 720.dp).fillMaxWidth(),
    verticalArrangement = Arrangement.spacedBy(8.dp),
  ) {
    if (parts.isNotEmpty()) Parts(parts)
    val label =
      if (parts.isEmpty() || parts.last() is AgentReasoningPart) R.string.steward_thinking
      else R.string.steward_working
    Text(
      stringResource(label),
      style = MaterialTheme.typography.labelMedium,
      color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    LinearProgressIndicator(Modifier.fillMaxWidth())
  }
}

@Composable
private fun Parts(parts: List<AgentMessagePart>) {
  Column(
    Modifier.widthIn(max = 720.dp).fillMaxWidth(),
    verticalArrangement = Arrangement.spacedBy(8.dp),
  ) {
    parts.forEach { part ->
      when (part) {
        is AgentReasoningPart -> Reasoning(part.text)
        is AgentToolCallPart -> ToolCall(part)
        is AgentTextPart -> Text(part.text, style = MaterialTheme.typography.bodyLarge)
      }
    }
  }
}

/** Collapsed to one line until tapped. */
@Composable
private fun Reasoning(text: String) {
  var expanded by rememberSaveable { mutableStateOf(false) }
  Column(Modifier.clickable { expanded = !expanded }.animateContentSize()) {
    Text(
      stringResource(R.string.steward_reasoning),
      style = MaterialTheme.typography.labelLarge,
      color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    Text(
      text.trim(),
      style = MaterialTheme.typography.bodyMedium,
      color = MaterialTheme.colorScheme.onSurfaceVariant,
      maxLines = if (expanded) Int.MAX_VALUE else 1,
    )
  }
}

@Composable
private fun ToolCall(part: AgentToolCallPart) {
  val (label, color) =
    when (part.status) {
      ActiveToolStatus.RUNNING ->
        R.string.tool_running to MaterialTheme.colorScheme.onSurfaceVariant
      ActiveToolStatus.ERROR -> R.string.tool_error to MaterialTheme.colorScheme.error
      else -> R.string.tool_ok to MaterialTheme.colorScheme.onSurfaceVariant
    }
  Row(
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(8.dp),
  ) {
    if (part.status == ActiveToolStatus.RUNNING) {
      CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
    } else {
      Icon(
        painterResource(R.drawable.ic_tune),
        contentDescription = null,
        tint = color,
        modifier = Modifier.size(16.dp),
      )
    }
    Text(
      stringResource(label, part.tool),
      style = MaterialTheme.typography.labelLarge,
      color = color,
    )
  }
}

@Composable
private fun ErrorCard(text: String) {
  Surface(
    color = MaterialTheme.colorScheme.errorContainer,
    contentColor = MaterialTheme.colorScheme.onErrorContainer,
    shape = MaterialTheme.shapes.large,
    modifier = Modifier.widthIn(max = 720.dp).fillMaxWidth(),
  ) {
    Row(Modifier.padding(16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
      Icon(painterResource(R.drawable.ic_error), contentDescription = null)
      Text(text, style = MaterialTheme.typography.bodyMedium)
    }
  }
}
