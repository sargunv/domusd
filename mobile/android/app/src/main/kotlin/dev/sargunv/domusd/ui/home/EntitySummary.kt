package dev.sargunv.domusd.ui.home

import android.content.res.Resources
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalResources
import dev.sargunv.domusd.R
import dev.sargunv.domusd.api.models.EntityView
import dev.sargunv.domusd.api.models.TemperatureUnit
import dev.sargunv.domusd.api.models.TraitKind
import dev.sargunv.domusd.data.bool
import dev.sargunv.domusd.data.brightness
import dev.sargunv.domusd.data.has
import dev.sargunv.domusd.data.isUnavailable
import dev.sargunv.domusd.data.number
import dev.sargunv.domusd.data.numberValue
import dev.sargunv.domusd.data.observed
import dev.sargunv.domusd.data.power
import dev.sargunv.domusd.data.text
import java.text.NumberFormat
import kotlin.math.roundToInt

/** A one-line summary of what the entity reports, e.g. "On · 60%" or "21.5 °C · 812 ppm CO₂". */
@Composable
fun EntityView.summary(unit: TemperatureUnit): String? = summary(unit, LocalResources.current)

private fun EntityView.summary(unit: TemperatureUnit, res: Resources): String? {
  if (isUnavailable) return res.getString(R.string.summary_unavailable)
  val parts = buildList {
    if (has(TraitKind.SWITCHABLE)) {
      add(res.getString(if (power().isOn) R.string.summary_on else R.string.summary_off))
    }
    if (has(TraitKind.DIMMABLE) && power().isOn) {
      brightness()?.let { add(res.getString(R.string.percent, it.roundToInt())) }
    }
    observed(TraitKind.CONTACT_SENSOR)?.value.bool("open")?.let {
      add(res.getString(if (it) R.string.summary_open else R.string.summary_closed))
    }
    observed(TraitKind.BINARY_SENSOR)?.value.bool("active")?.let {
      add(res.getString(if (it) R.string.summary_active else R.string.summary_clear))
    }
    observed(TraitKind.CLIMATE)?.value?.let { climate ->
      climate.text("mode")?.let { add(it.replaceFirstChar(Char::uppercase)) }
      climate.number("current_temp_c")?.let { add(res.temperature(it, unit)) }
    }
    observed(TraitKind.MEDIA_PLAYER)?.value?.let { media ->
      media.text("state")?.let { add(it.replaceFirstChar(Char::uppercase)) }
      media.text("title")?.let(::add)
    }
    observed(TraitKind.AIR_QUALITY)?.value?.let { air ->
      air.number("temp_c")?.let { add(res.temperature(it, unit)) }
      air.number("co2_ppm")?.let { add(res.getString(R.string.co2_ppm, format(it, 0))) }
      air.number("humidity_pct")?.let { add(res.getString(R.string.humidity, format(it, 0))) }
    }
    observed(TraitKind.SENSOR)?.value?.let { sensor ->
      sensor.number("value")?.let { reading ->
        val sensorUnit = sensor.text("unit").orEmpty().trim()
        add(
          if (sensorUnit in CELSIUS_UNITS) res.temperature(reading, unit)
          else "${format(reading, 1)} $sensorUnit".trim(),
        )
      }
    }
    observed(TraitKind.ENERGY_METER)?.value.number("power_w")?.let {
      add(res.getString(R.string.watts, format(it, 0)))
    }
    if (has(TraitKind.NUMBER)) {
      numberValue()?.let { add(formatNumber(it, traitMeta?.get(TraitKind.NUMBER.value)?.unit)) }
    }
    observed(TraitKind.SELECT)?.value.text("value")?.let(::add)
  }
  return parts.takeIf { it.isNotEmpty() }?.joinToString(" · ")
}

private val CELSIUS_UNITS = setOf("°C", "C", "℃", "celsius")

private fun Resources.temperature(celsius: Double, unit: TemperatureUnit): String =
  if (unit == TemperatureUnit.F) getString(R.string.fahrenheit, format(celsius * 9 / 5 + 32, 1))
  else getString(R.string.celsius, format(celsius, 1))

/** A number with its unit, e.g. "5 h" or "7.5 h". */
internal fun formatNumber(value: Double, unit: String?): String =
  listOfNotNull(format(value, 2), unit?.trim()?.takeIf { it.isNotEmpty() }).joinToString(" ")

private fun format(value: Double, maxDigits: Int): String =
  NumberFormat.getNumberInstance().apply { maximumFractionDigits = maxDigits }.format(value)
