package dev.sargunv.domusd.api

import dev.sargunv.domusd.api.models.ActiveToolStatus
import dev.sargunv.domusd.api.models.AgentMessage
import dev.sargunv.domusd.api.models.AgentReasoningPart
import dev.sargunv.domusd.api.models.AgentTextPart
import dev.sargunv.domusd.api.models.AgentToolCallPart
import dev.sargunv.domusd.api.models.EntitiesResponse
import dev.sargunv.domusd.api.models.TraitKind
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonPrimitive

/** Guards the Fabrikt configuration: these shapes come straight from the kernel. */
class GeneratedModelsTest {
  private val json = Json { ignoreUnknownKeys = true }

  @Test
  fun `entities decode with untyped trait values and unknown enum values`() {
    val response =
      json.decodeFromString<EntitiesResponse>(
        """
        {"entities":[{"id":"lamp","name":"Lamp","room":"office","tags":[],
          "declared_traits":["switchable","dimmable","teleporter"],
          "observed":{"switchable":{"value":{"kind":"switchable","on":true},"quality":"ok",
            "last_reported":"2026-12-08T10:00:00Z","last_changed":"2026-12-08T09:00:00.123456Z",
            "source_driver":"lifx"}},
          "active_leases":[],"matter_expose":false,"automation_wants":{}}],
         "rooms":{"office":"Office"},"temperature_unit":"C"}
        """,
      )
    val lamp = response.entities.single()
    assertEquals(
      listOf(TraitKind.SWITCHABLE, TraitKind.DIMMABLE, TraitKind.UNRECOGNIZED),
      lamp.declaredTraits,
    )
    assertEquals(JsonPrimitive(true), lamp.observed.getValue("switchable").value["on"])
  }

  @Test
  fun `message parts decode as a sealed hierarchy`() {
    val message =
      json.decodeFromString<AgentMessage>(
        """
        {"id":"m1","role":"assistant","content":"Done","thinking":"","tool_calls":[],
         "parts":[{"type":"reasoning","text":"hm"},
                  {"type":"tool_call","id":"t","tool":"x","arguments":{"a":1},"status":"ok","result":null},
                  {"type":"text","text":"Done"}],
         "created_at":"2026-12-08T10:00:00Z"}
        """,
      )
    assertEquals(
      listOf(
        AgentReasoningPart("hm"),
        AgentToolCallPart("t", "x", mapOf("a" to JsonPrimitive(1)), ActiveToolStatus.OK, null),
        AgentTextPart("Done"),
      ),
      message.parts,
    )
  }
}
