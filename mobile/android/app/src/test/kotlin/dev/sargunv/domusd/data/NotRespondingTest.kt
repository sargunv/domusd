package dev.sargunv.domusd.data

import dev.sargunv.domusd.api.models.EntityView
import dev.sargunv.domusd.api.models.Lease
import dev.sargunv.domusd.api.models.LeasePriority
import dev.sargunv.domusd.api.models.ObservedTrait
import dev.sargunv.domusd.api.models.TraitKind
import dev.sargunv.domusd.api.models.ValueQuality
import kotlin.time.Duration.Companion.seconds
import kotlin.time.Instant
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NotRespondingTest {
  private val leaseAt = Instant.parse("2026-01-01T12:00:00Z")

  private fun towelWarmer(reportedOn: Boolean?, changedAt: Instant = leaseAt - 60.seconds) =
    EntityView(
      id = "bathroom.towel_warmer",
      name = "Towel Warmer",
      room = "bathroom",
      tags = emptyList(),
      declaredTraits = listOf(TraitKind.SWITCHABLE),
      observed =
        reportedOn?.let {
          mapOf(
            "switchable" to
              ObservedTrait(
                value = mapOf("kind" to JsonPrimitive("switchable"), "on" to JsonPrimitive(it)),
                quality = ValueQuality.OK,
                lastReported = changedAt,
                lastChanged = changedAt,
                sourceDriver = "tuya",
              ),
          )
        } ?: emptyMap(),
      activeLeases =
        listOf(
          Lease(
            id = "lease",
            entityId = "bathroom.towel_warmer",
            traitKind = TraitKind.SWITCHABLE,
            owner = "automation:warm",
            priority = LeasePriority.AUTOMATION,
            desired = mapOf("kind" to JsonPrimitive("switchable"), "on" to JsonPrimitive(true)),
            reason = "morning",
            acquiredAt = leaseAt,
          ),
        ),
      matterExpose = false,
      automationWants = emptyMap(),
    )

  @Test
  fun `a device that never confirms reads as not responding after the grace period`() {
    val entity = towelWarmer(reportedOn = false)
    assertFalse(entity.notResponding(leaseAt + 5.seconds))
    assertTrue(entity.notResponding(leaseAt + RESPONSE_GRACE + 1.seconds))
  }

  @Test
  fun `a device that never reported at all also reads as not responding`() {
    assertTrue(towelWarmer(reportedOn = null).notResponding(leaseAt + 30.seconds))
  }

  @Test
  fun `a device already in the wanted state is fine`() {
    assertFalse(towelWarmer(reportedOn = true).notResponding(leaseAt + 30.seconds))
  }

  @Test
  fun `a device that changed after the command has answered`() {
    val entity = towelWarmer(reportedOn = false, changedAt = leaseAt + 2.seconds)
    assertFalse(entity.notResponding(leaseAt + 30.seconds))
  }
}
