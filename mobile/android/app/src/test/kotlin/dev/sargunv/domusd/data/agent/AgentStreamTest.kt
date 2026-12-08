package dev.sargunv.domusd.data.agent

import dev.sargunv.domusd.api.models.ActiveToolStatus
import dev.sargunv.domusd.api.models.AgentMessagePart
import dev.sargunv.domusd.api.models.AgentReasoningPart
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
import kotlin.time.Instant
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AgentStreamTest {
  @Test
  fun `decodes events with the generated union`() {
    assertEquals(
      AgentStreamTextDelta("Hi"),
      decodeAgentStreamEvent("""{"type":"text_delta","text":"Hi"}"""),
    )
    assertEquals(
      AgentStreamToolCallStarted("t1", "set_entity", mapOf("on" to JsonPrimitive(true))),
      decodeAgentStreamEvent(
        """{"type":"tool_call_started","id":"t1","tool":"set_entity","arguments":{"on":true}}""",
      ),
    )
    assertEquals(
      AgentStreamToolCallFinished("t1", "set_entity", ok = true, result = "done"),
      decodeAgentStreamEvent(
        """{"type":"tool_call_finished","id":"t1","tool":"set_entity","ok":true,"result":"done"}""",
      ),
    )
    assertEquals(
      AgentStreamRunFailed("no model"),
      decodeAgentStreamEvent("""{"type":"run_failed","error":"no model"}"""),
    )
    assertEquals(
      AgentStreamRunCancelled,
      decodeAgentStreamEvent("""{"type":"run_cancelled"}"""),
    )
  }

  @Test
  fun `snapshot carries the run so far with typed parts`() {
    val event =
      decodeAgentStreamEvent(
        """
        {"type":"snapshot","running":true,"last_error":null,"active_run":{
          "session_id":"s1","started_at":"2026-12-08T10:00:00Z","thinking":"","text":"",
          "tool_calls":[],
          "parts":[{"type":"reasoning","text":"Let me look"},
                   {"type":"tool_call","id":"t1","tool":"get_entity","arguments":{},"status":"running"}]}}
        """,
      )
        as AgentStreamSnapshot
    assertTrue(event.running)
    assertEquals(
      listOf(
        AgentReasoningPart("Let me look"),
        AgentToolCallPart("t1", "get_entity", emptyMap(), ActiveToolStatus.RUNNING, null),
      ),
      event.activeRun?.orderedParts(),
    )
  }

  @Test
  fun `run completed decodes the finished message`() {
    val event =
      decodeAgentStreamEvent(
        """
        {"type":"run_completed","message":{"id":"m2","role":"assistant","content":"Done.",
          "thinking":"","tool_calls":[],"parts":[{"type":"text","text":"Done."}],
          "created_at":"2026-12-08T10:00:05Z"}}
        """,
      )
        as AgentStreamRunCompleted
    assertEquals(listOf(AgentTextPart("Done.")), event.message.orderedParts())
  }

  @Test
  fun `ignores malformed and unknown payloads`() {
    assertNull(decodeAgentStreamEvent("not json"))
    assertNull(decodeAgentStreamEvent("""{"type":"something_new","x":1}"""))
    assertNull(decodeAgentStreamEvent("""{"type":"text_delta"}"""))
  }

  @Test
  fun `deltas and tool calls fold into ordered parts`() {
    val events =
      listOf(
        AgentStreamRunStarted("s1", Instant.parse("2026-12-08T10:00:00Z")),
        AgentStreamThinkingDelta("Check "),
        AgentStreamThinkingDelta("the lamp"),
        AgentStreamToolCallStarted("t1", "set_entity", emptyMap()),
        AgentStreamTextDelta("Turning "),
        AgentStreamToolCallFinished("t1", "set_entity", ok = false, result = "offline"),
        AgentStreamTextDelta("it on."),
      )
    val parts =
      events.fold(emptyList<AgentMessagePart>()) { acc, e ->
        acc.apply(e)
      }
    assertEquals(
      listOf(
        AgentReasoningPart("Check the lamp"),
        AgentToolCallPart("t1", "set_entity", emptyMap(), ActiveToolStatus.ERROR, "offline"),
        AgentTextPart("Turning it on."),
      ),
      parts,
    )
  }

  @Test
  fun `a finished call the stream never saw start is appended`() {
    val parts =
      listOf(AgentTextPart("x"))
        .apply(AgentStreamToolCallFinished("t9", "reload", ok = true, result = "ok"))
    assertEquals(
      AgentToolCallPart("t9", "reload", emptyMap(), ActiveToolStatus.OK, "ok"),
      parts.last(),
    )
  }
}
