package dev.sargunv.domusd.data

import dev.sargunv.domusd.api.models.EntityView
import dev.sargunv.domusd.api.models.Lease
import dev.sargunv.domusd.api.models.LeasePriority
import dev.sargunv.domusd.api.models.ObservedTrait
import dev.sargunv.domusd.api.models.TemperatureUnit
import dev.sargunv.domusd.api.models.TraitKind
import dev.sargunv.domusd.api.models.ValueQuality
import java.text.NumberFormat
import kotlin.math.roundToInt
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

/** A one-line summary of what the entity reports, e.g. "On · 60%" or "21.5 °C · 812 ppm CO₂". */
fun EntityView.summary(unit: TemperatureUnit): String? {
  if (isUnavailable) return "Unavailable"
  val parts = buildList {
    if (has(TraitKind.SWITCHABLE)) add(if (power().isOn) "On" else "Off")
    if (has(TraitKind.DIMMABLE) && power().isOn) brightness()?.let { add("${it.roundToInt()}%") }
    observed(TraitKind.CONTACT_SENSOR)?.value.bool("open")?.let {
      add(if (it) "Open" else "Closed")
    }
    observed(TraitKind.BINARY_SENSOR)?.value.bool("active")?.let {
      add(if (it) "Active" else "Clear")
    }
    observed(TraitKind.CLIMATE)?.value?.let { climate ->
      climate.text("mode")?.let { add(it.replaceFirstChar(Char::uppercase)) }
      climate.number("current_temp_c")?.let { add(formatTemperature(it, unit)) }
    }
    observed(TraitKind.MEDIA_PLAYER)?.value?.let { media ->
      media.text("state")?.let { add(it.replaceFirstChar(Char::uppercase)) }
      media.text("title")?.let(::add)
    }
    observed(TraitKind.AIR_QUALITY)?.value?.let { air ->
      air.number("temp_c")?.let { add(formatTemperature(it, unit)) }
      air.number("co2_ppm")?.let { add("${format(it, 0)} ppm CO₂") }
      air.number("humidity_pct")?.let { add("${format(it, 0)}% RH") }
    }
    observed(TraitKind.SENSOR)?.value?.let { sensor ->
      sensor.number("value")?.let { reading ->
        val sensorUnit = sensor.text("unit").orEmpty().trim()
        add(
          if (sensorUnit in CELSIUS_UNITS) formatTemperature(reading, unit)
          else "${format(reading, 1)} $sensorUnit".trim(),
        )
      }
    }
    observed(TraitKind.ENERGY_METER)?.value.number("power_w")?.let { add("${format(it, 0)} W") }
    observed(TraitKind.NUMBER)?.value.number("value")?.let { add(format(it, 2)) }
    observed(TraitKind.SELECT)?.value.text("value")?.let(::add)
  }
  return parts.takeIf { it.isNotEmpty() }?.joinToString(" · ")
}

private val LeasePriority.rank: Int
  get() =
    when (this) {
      LeasePriority.AUTOMATION -> 0
      LeasePriority.AGENT -> 1
      LeasePriority.MANUAL -> 2
      LeasePriority.UNRECOGNIZED -> -1
    }

private val CELSIUS_UNITS = setOf("°C", "C", "℃", "celsius")

private fun formatTemperature(celsius: Double, unit: TemperatureUnit): String =
  if (unit == TemperatureUnit.F) "${format(celsius * 9 / 5 + 32, 1)} °F"
  else "${format(celsius, 1)} °C"

private fun format(value: Double, maxDigits: Int): String =
  NumberFormat.getNumberInstance().apply { maximumFractionDigits = maxDigits }.format(value)

private fun Map<String, JsonElement>?.primitive(key: String): JsonPrimitive? =
  this?.get(key) as? JsonPrimitive

private fun Map<String, JsonElement>?.bool(key: String): Boolean? = primitive(key)?.booleanOrNull

private fun Map<String, JsonElement>?.number(key: String): Double? =
  primitive(key)?.takeUnless { it.isString }?.doubleOrNull?.takeIf { it.isFinite() }

private fun Map<String, JsonElement>?.text(key: String): String? =
  primitive(key)?.takeIf { it.isString }?.content
