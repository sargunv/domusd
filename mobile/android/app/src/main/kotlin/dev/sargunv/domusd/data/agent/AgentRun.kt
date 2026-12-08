package dev.sargunv.domusd.data.agent

import dev.sargunv.domusd.api.models.ActiveAgentRun
import dev.sargunv.domusd.api.models.ActiveToolStatus
import dev.sargunv.domusd.api.models.AgentMessage
import dev.sargunv.domusd.api.models.AgentMessagePart
import dev.sargunv.domusd.api.models.AgentReasoningPart
import dev.sargunv.domusd.api.models.AgentStreamEvent
import dev.sargunv.domusd.api.models.AgentStreamRunCancelled
import dev.sargunv.domusd.api.models.AgentStreamRunCompleted
import dev.sargunv.domusd.api.models.AgentStreamRunFailed
import dev.sargunv.domusd.api.models.AgentStreamRunStarted
import dev.sargunv.domusd.api.models.AgentStreamSnapshot
import dev.sargunv.domusd.api.models.AgentStreamTextDelta
import dev.sargunv.domusd.api.models.AgentStreamThinkingDelta
import dev.sargunv.domusd.api.models.AgentStreamToolCallFinished
import dev.sargunv.domusd.api.models.AgentStreamToolCallStarted
import dev.sargunv.domusd.api.models.AgentTextPart
import dev.sargunv.domusd.api.models.AgentToolCallPart

/** A message's reasoning, tool calls and reply, in the order they happened. */
fun AgentMessage.orderedParts(): List<AgentMessagePart> = parts.ifEmpty {
  // Turns recorded before the kernel kept parts: reasoning, tools, then the reply.
  buildList {
    if (thinking.isNotBlank()) add(AgentReasoningPart(thinking))
    toolCalls.forEachIndexed { index, call ->
      add(
        AgentToolCallPart(
          id = "$id:$index",
          tool = call.tool,
          arguments = call.arguments,
          status = if (call.ok) ActiveToolStatus.OK else ActiveToolStatus.ERROR,
          result = call.result,
        ),
      )
    }
    if (content.isNotEmpty()) add(AgentTextPart(content))
  }
}

/** The parts of a run in flight, rebuilt from a server snapshot. */
fun ActiveAgentRun.orderedParts(): List<AgentMessagePart> = parts.ifEmpty {
  buildList {
    if (thinking.isNotBlank()) add(AgentReasoningPart(thinking))
    toolCalls.forEach {
      add(AgentToolCallPart(it.id, it.tool, it.arguments, it.status, it.result))
    }
    if (text.isNotEmpty()) add(AgentTextPart(text))
  }
}

/**
 * Folds one incremental stream event into the parts of the run in flight. Deltas extend the
 * trailing part of the same kind; tool calls are matched by id. Events that don't change the parts
 * (snapshots, run lifecycle) return the list unchanged.
 */
fun List<AgentMessagePart>.apply(event: AgentStreamEvent): List<AgentMessagePart> =
  when (event) {
    is AgentStreamRunStarted -> emptyList()
    is AgentStreamThinkingDelta ->
      when (val last = lastOrNull()) {
        is AgentReasoningPart -> dropLast(1) + AgentReasoningPart(last.text + event.text)
        else -> this + AgentReasoningPart(event.text)
      }
    is AgentStreamTextDelta ->
      when (val last = lastOrNull()) {
        is AgentTextPart -> dropLast(1) + AgentTextPart(last.text + event.text)
        else -> this + AgentTextPart(event.text)
      }
    is AgentStreamToolCallStarted -> {
      val call =
        AgentToolCallPart(event.id, event.tool, event.arguments, ActiveToolStatus.RUNNING, null)
      replaceToolCall(event.id) { call } ?: (this + call)
    }
    is AgentStreamToolCallFinished -> {
      val status = if (event.ok) ActiveToolStatus.OK else ActiveToolStatus.ERROR
      replaceToolCall(event.id) { it.copy(status = status, result = event.result) }
        ?: (this + AgentToolCallPart(event.id, event.tool, emptyMap(), status, event.result))
    }
    is AgentStreamSnapshot,
    is AgentStreamRunCompleted,
    is AgentStreamRunFailed,
    AgentStreamRunCancelled -> this
  }

private fun List<AgentMessagePart>.replaceToolCall(
  id: String,
  transform: (AgentToolCallPart) -> AgentToolCallPart,
): List<AgentMessagePart>? {
  val index = indexOfFirst { it is AgentToolCallPart && it.id == id }
  if (index == -1) return null
  return toMutableList().also { it[index] = transform(it[index] as AgentToolCallPart) }
}
