package dev.sargunv.domusd.data.agent

import dev.sargunv.domusd.api.models.ActiveToolStatus
import dev.sargunv.domusd.api.models.AgentReasoningPart
import dev.sargunv.domusd.api.models.AgentTextPart
import dev.sargunv.domusd.api.models.AgentToolCallPart
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AgentStreamTest {
  @Test
  fun `parses every event the server sends`() {
    assertEquals(
      AgentStreamEvent.TextDelta("Hi"),
      AgentStreamEvent.parse("""{"type":"text_delta","text":"Hi"}"""),
    )
    assertEquals(
      AgentStreamEvent.ToolCallStarted("t1", "set_entity", mapOf("on" to JsonPrimitive(true))),
      AgentStreamEvent.parse(
        """{"type":"tool_call_started","id":"t1","tool":"set_entity","arguments":{"on":true}}""",
      ),
    )
    assertEquals(
      AgentStreamEvent.ToolCallFinished("t1", "set_entity", ok = true, result = "done"),
      AgentStreamEvent.parse(
        """{"type":"tool_call_finished","id":"t1","tool":"set_entity","ok":true,"result":"done"}""",
      ),
    )
    assertEquals(
      AgentStreamEvent.RunFailed("no model"),
      AgentStreamEvent.parse("""{"type":"run_failed","error":"no model"}"""),
    )
    assertEquals(
      AgentStreamEvent.RunCancelled,
      AgentStreamEvent.parse("""{"type":"run_cancelled"}"""),
    )
  }

  @Test
  fun `snapshot carries the run so far with typed parts`() {
    val event =
      AgentStreamEvent.parse(
        """
        {"type":"snapshot","running":true,"last_error":null,"active_run":{
          "session_id":"s1","started_at":"2026-12-08T10:00:00Z","thinking":"","text":"",
          "tool_calls":[],
          "parts":[{"type":"reasoning","text":"Let me look"},
                   {"type":"tool_call","id":"t1","tool":"get_entity","arguments":{},"status":"running"}]}}
        """,
      ) as AgentStreamEvent.Snapshot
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
      AgentStreamEvent.parse(
        """
        {"type":"run_completed","message":{"id":"m2","role":"assistant","content":"Done.",
          "thinking":"","tool_calls":[],"parts":[{"type":"text","text":"Done."}],
          "created_at":"2026-12-08T10:00:05Z"}}
        """,
      ) as AgentStreamEvent.RunCompleted
    assertEquals(listOf(AgentTextPart("Done.")), event.message.orderedParts())
  }

  @Test
  fun `ignores malformed and unknown payloads`() {
    assertNull(AgentStreamEvent.parse("not json"))
    assertNull(AgentStreamEvent.parse("""{"type":"something_new","x":1}"""))
    assertNull(AgentStreamEvent.parse("""{"type":"text_delta"}"""))
  }

  @Test
  fun `deltas and tool calls fold into ordered parts`() {
    val events =
      listOf(
        AgentStreamEvent.RunStarted("s1"),
        AgentStreamEvent.ThinkingDelta("Check "),
        AgentStreamEvent.ThinkingDelta("the lamp"),
        AgentStreamEvent.ToolCallStarted("t1", "set_entity"),
        AgentStreamEvent.TextDelta("Turning "),
        AgentStreamEvent.ToolCallFinished("t1", "set_entity", ok = false, result = "offline"),
        AgentStreamEvent.TextDelta("it on."),
      )
    val parts =
      events.fold(emptyList<dev.sargunv.domusd.api.models.AgentMessagePart>()) { acc, e ->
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
        .apply(AgentStreamEvent.ToolCallFinished("t9", "reload", ok = true, result = "ok"))
    assertEquals(
      AgentToolCallPart("t9", "reload", emptyMap(), ActiveToolStatus.OK, "ok"),
      parts.last(),
    )
  }
}
