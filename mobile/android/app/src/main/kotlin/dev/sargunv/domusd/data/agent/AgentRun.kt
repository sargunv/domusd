package dev.sargunv.domusd.data.agent

import dev.sargunv.domusd.api.models.ActiveAgentRun
import dev.sargunv.domusd.api.models.ActiveToolStatus
import dev.sargunv.domusd.api.models.AgentMessage
import dev.sargunv.domusd.api.models.AgentMessagePart
import dev.sargunv.domusd.api.models.ReasoningPart
import dev.sargunv.domusd.api.models.TextPart
import dev.sargunv.domusd.api.models.ToolCallPart

/** A message's reasoning, tool calls and reply, in the order they happened. */
fun AgentMessage.orderedParts(): List<AgentMessagePart> = parts.ifEmpty {
  // Turns recorded before the kernel kept parts: reasoning, tools, then the reply.
  buildList {
    if (thinking.isNotBlank()) add(ReasoningPart(thinking))
    toolCalls.forEachIndexed { index, call ->
      add(
        ToolCallPart(
          id = "$id:$index",
          tool = call.tool,
          arguments = call.arguments,
          status = if (call.ok) ActiveToolStatus.OK else ActiveToolStatus.ERROR,
          result = call.result,
        ),
      )
    }
    if (content.isNotEmpty()) add(TextPart(content))
  }
}

/** The parts of a run in flight, rebuilt from a server snapshot. */
fun ActiveAgentRun.orderedParts(): List<AgentMessagePart> = parts.ifEmpty {
  buildList {
    if (thinking.isNotBlank()) add(ReasoningPart(thinking))
    toolCalls.forEach {
      add(ToolCallPart(it.id, it.tool, it.arguments, it.status, it.result))
    }
    if (text.isNotEmpty()) add(TextPart(text))
  }
}

/**
 * Folds one incremental stream event into the parts of the run in flight. Deltas extend the
 * trailing part of the same kind; tool calls are matched by id. Events that don't change the parts
 * (snapshots, run lifecycle) return the list unchanged.
 */
fun List<AgentMessagePart>.apply(event: AgentStreamEvent): List<AgentMessagePart> =
  when (event) {
    is AgentStreamEvent.RunStarted -> emptyList()
    is AgentStreamEvent.ThinkingDelta ->
      when (val last = lastOrNull()) {
        is ReasoningPart -> dropLast(1) + ReasoningPart(last.text + event.text)
        else -> this + ReasoningPart(event.text)
      }
    is AgentStreamEvent.TextDelta ->
      when (val last = lastOrNull()) {
        is TextPart -> dropLast(1) + TextPart(last.text + event.text)
        else -> this + TextPart(event.text)
      }
    is AgentStreamEvent.ToolCallStarted -> {
      val call = ToolCallPart(event.id, event.tool, event.arguments, ActiveToolStatus.RUNNING, null)
      replaceToolCall(event.id) { call } ?: (this + call)
    }
    is AgentStreamEvent.ToolCallFinished -> {
      val status = if (event.ok) ActiveToolStatus.OK else ActiveToolStatus.ERROR
      replaceToolCall(event.id) { it.copy(status = status, result = event.result) }
        ?: (this + ToolCallPart(event.id, event.tool, emptyMap(), status, event.result))
    }
    is AgentStreamEvent.Snapshot,
    is AgentStreamEvent.RunCompleted,
    is AgentStreamEvent.RunFailed,
    AgentStreamEvent.RunCancelled -> this
  }

private fun List<AgentMessagePart>.replaceToolCall(
  id: String,
  transform: (ToolCallPart) -> ToolCallPart,
): List<AgentMessagePart>? {
  val index = indexOfFirst { it is ToolCallPart && it.id == id }
  if (index == -1) return null
  return toMutableList().also { it[index] = transform(it[index] as ToolCallPart) }
}
