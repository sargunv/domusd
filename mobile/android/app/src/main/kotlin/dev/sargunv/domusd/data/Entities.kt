package dev.sargunv.domusd.data

import dev.sargunv.domusd.api.models.EntityView
import dev.sargunv.domusd.api.models.Lease
import dev.sargunv.domusd.api.models.LeasePriority
import dev.sargunv.domusd.api.models.ObservedTrait
import dev.sargunv.domusd.api.models.TraitKind
import dev.sargunv.domusd.api.models.ValueQuality
import kotlin.math.abs
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds
import kotlin.time.Instant
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull

// Reading entity state the way the web console does (web/src/lib/devices.ts).

fun EntityView.has(kind: TraitKind): Boolean = kind in declaredTraits

fun EntityView.observed(kind: TraitKind): ObservedTrait? = observed[kind.value]

val EntityView.isUnavailable: Boolean
  get() = observed.isNotEmpty() && observed.values.all { it.quality == ValueQuality.UNAVAILABLE }

/** The override in effect for one trait: strongest priority, then newest. */
fun EntityView.winningLease(kind: TraitKind): Lease? =
  activeLeases
    .filter { it.traitKind == kind }
    .maxWithOrNull(compareBy<Lease> { it.priority.rank }.thenBy { it.acquiredAt })

/**
 * The winning override, if the device hasn't reacted to it yet. A device that changed after the
 * command and still disagrees has the final word.
 */
fun EntityView.inFlight(kind: TraitKind): Lease? {
  val lease = winningLease(kind) ?: return null
  val seen = observed(kind)
  return if (seen != null && seen.lastChanged > lease.acquiredAt) null else lease
}

/** How long a device gets to confirm a command before it reads as not responding. */
val RESPONSE_GRACE: Duration = 10.seconds

/**
 * Whether an override has been waiting longer than [RESPONSE_GRACE] for a device that still reports
 * something else, e.g. because its driver is disconnected.
 */
fun EntityView.notResponding(now: Instant): Boolean =
  activeLeases
    .map { it.traitKind }
    .distinct()
    .any { kind ->
      val lease = inFlight(kind) ?: return@any false
      now - lease.acquiredAt > RESPONSE_GRACE && !lease.desired.matches(observed(kind)?.value)
    }

/** Whether the device reports every field the override asks for. */
private fun Map<String, JsonElement>.matches(reported: Map<String, JsonElement>?): Boolean =
  reported != null &&
    all { (key, wanted) ->
      key == "kind" ||
        reported[key] == wanted ||
        reported.number(key)?.let { have -> number(key)?.let { abs(have - it) < 0.01 } } == true
    }

/** Whether this app holds an override that "Resume auto" would release. */
val EntityView.hasOwnOverride: Boolean
  get() = activeLeases.any { it.owner == DomusdApi.LEASE_OWNER }

/** Power as the device reports it, and a newer command it hasn't confirmed yet. */
data class Power(val reported: Boolean?, val pending: Boolean?) {
  val isOn: Boolean
    get() = pending ?: reported ?: false
}

fun EntityView.power(): Power {
  val reported = observed(TraitKind.SWITCHABLE)?.value.bool("on")
  val commanded = inFlight(TraitKind.SWITCHABLE)?.desired.bool("on")
  return Power(reported, commanded?.takeIf { it != reported })
}

/** Brightness in percent, counting a command still on its way. */
fun EntityView.brightness(): Double? =
  inFlight(TraitKind.DIMMABLE)?.desired.number("brightness_pct")
    ?: observed(TraitKind.DIMMABLE)?.value.number("brightness_pct")

/** Color temperature in kelvin, counting a command still on its way. */
fun EntityView.kelvin(): Double? =
  inFlight(TraitKind.COLOR_TEMP)?.desired.number("kelvin")
    ?: observed(TraitKind.COLOR_TEMP)?.value.number("kelvin")

/** A number entity's value, counting a command still on its way. */
fun EntityView.numberValue(): Double? =
  inFlight(TraitKind.NUMBER)?.desired.number("value")
    ?: observed(TraitKind.NUMBER)?.value.number("value")

private val LeasePriority.rank: Int
  get() =
    when (this) {
      LeasePriority.AUTOMATION -> 0
      LeasePriority.AGENT -> 1
      LeasePriority.MANUAL -> 2
      LeasePriority.UNRECOGNIZED -> -1
    }

private fun Map<String, JsonElement>?.primitive(key: String): JsonPrimitive? =
  this?.get(key) as? JsonPrimitive

internal fun Map<String, JsonElement>?.bool(key: String): Boolean? = primitive(key)?.booleanOrNull

internal fun Map<String, JsonElement>?.number(key: String): Double? =
  primitive(key)?.takeUnless { it.isString }?.doubleOrNull?.takeIf { it.isFinite() }

internal fun Map<String, JsonElement>?.text(key: String): String? =
  primitive(key)?.takeIf { it.isString }?.content
