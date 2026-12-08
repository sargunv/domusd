package dev.sargunv.domusd.ui.home

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import dev.sargunv.domusd.R
import dev.sargunv.domusd.api.models.EntityView
import dev.sargunv.domusd.api.models.TemperatureUnit
import dev.sargunv.domusd.api.models.TraitKind
import dev.sargunv.domusd.data.brightness
import dev.sargunv.domusd.data.has
import dev.sargunv.domusd.data.hasOwnOverride
import dev.sargunv.domusd.data.isUnavailable
import dev.sargunv.domusd.data.kelvin
import dev.sargunv.domusd.data.numberValue
import dev.sargunv.domusd.data.power
import kotlin.math.roundToInt

/** Every control an entity offers, in a modal bottom sheet. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun EntitySheet(
  entity: EntityView,
  unit: TemperatureUnit,
  pendingPower: Boolean?,
  notResponding: Boolean,
  writing: Boolean,
  writesSettled: Long,
  onDismiss: () -> Unit,
  onPowerChange: (Boolean) -> Unit,
  onBrightnessChange: (Float) -> Unit,
  onColorTemperatureChange: (Float) -> Unit,
  onNumberChange: (Double) -> Unit,
  onResumeAuto: () -> Unit,
) {
  val enabled = !entity.isUnavailable
  ModalBottomSheet(onDismissRequest = onDismiss) {
    Column(
      modifier =
        Modifier.fillMaxWidth()
          .verticalScroll(rememberScrollState())
          .padding(start = 24.dp, end = 24.dp, bottom = 24.dp),
      verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
      Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
      ) {
        EntityIcon(
          entity,
          active = entity.has(TraitKind.SWITCHABLE) && (pendingPower ?: entity.power().isOn),
        )
        Column {
          Text(entity.name, style = MaterialTheme.typography.titleLarge)
          if (notResponding) {
            NotResponding()
          } else {
            entity.summary(unit)?.let {
              Text(
                it,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
              )
            }
          }
        }
      }
      if (entity.has(TraitKind.SWITCHABLE)) {
        val on = pendingPower ?: entity.power().isOn
        ListItem(
          checked = on,
          onCheckedChange = onPowerChange,
          enabled = enabled,
          trailingContent = { Switch(checked = on, onCheckedChange = null, enabled = enabled) },
          colors = ListItemDefaults.segmentedColors(),
          shapes = ListItemDefaults.segmentedShapes(index = 0, count = 1),
        ) {
          Text(stringResource(R.string.power))
        }
      }
      if (entity.has(TraitKind.DIMMABLE)) {
        LevelSlider(
          label = stringResource(R.string.brightness),
          reported = entity.brightness()?.toFloat(),
          range = 0f..100f,
          format = { stringResource(R.string.percent, it.roundToInt()) },
          enabled = enabled,
          writing = writing,
          writesSettled = writesSettled,
          onCommit = onBrightnessChange,
        )
      }
      if (entity.has(TraitKind.COLOR_TEMP)) {
        val meta = entity.traitMeta?.get(TraitKind.COLOR_TEMP.value)
        val min = meta?.min?.toFloat()
        val max = meta?.max?.toFloat()
        LevelSlider(
          label = stringResource(R.string.color_temperature),
          reported = entity.kelvin()?.toFloat(),
          range = if (min != null && max != null && min < max) min..max else 2000f..6500f,
          format = { stringResource(R.string.kelvin, it.roundToInt()) },
          enabled = enabled,
          writing = writing,
          writesSettled = writesSettled,
          onCommit = onColorTemperatureChange,
        )
      }
      if (entity.has(TraitKind.NUMBER)) {
        val meta = entity.traitMeta?.get(TraitKind.NUMBER.value)
        val min = meta?.min ?: 0.0
        val max = (meta?.max ?: 100.0).takeIf { it > min } ?: (min + 100.0)
        val step = meta?.step?.takeIf { it > 0 && it < max - min }
        val numberUnit = meta?.unit
        LevelSlider(
          label = stringResource(R.string.value),
          reported = entity.numberValue()?.toFloat(),
          range = min.toFloat()..max.toFloat(),
          // Tick marks only help when there are few of them; finer steps snap on release.
          steps =
            step?.let { ((max - min) / it).roundToInt() - 1 }?.takeIf { it <= MAX_TICKS } ?: 0,
          format = { formatNumber(it.toDouble(), numberUnit) },
          enabled = enabled,
          writing = writing,
          writesSettled = writesSettled,
          onCommit = { value ->
            // Snap to the step the entity declares, so the server takes it as is.
            val snapped =
              step?.let { min + ((value - min) / it).roundToInt() * it } ?: value.toDouble()
            onNumberChange(snapped.coerceIn(min, max))
          },
        )
      }
      if (entity.hasOwnOverride) {
        OutlinedButton(onClick = onResumeAuto, modifier = Modifier.align(Alignment.End)) {
          Text(stringResource(R.string.resume_auto))
        }
      }
    }
  }
}

/**
 * A slider that follows the device, except while it's dragged and until the command that ends the
 * drag settles ([writing] turns false, [writesSettled] moves on). It's disabled with no value until
 * the device reports one.
 */
@Composable
private fun LevelSlider(
  label: String,
  reported: Float?,
  range: ClosedFloatingPointRange<Float>,
  steps: Int = 0,
  format: @Composable (Float) -> String,
  enabled: Boolean,
  writing: Boolean,
  writesSettled: Long,
  onCommit: (Float) -> Unit,
) {
  var drag by remember { mutableStateOf<Float?>(null) }
  var dragging by remember { mutableStateOf(false) }
  LaunchedEffect(reported, writing, writesSettled) { if (!dragging && !writing) drag = null }
  val value = (drag ?: reported)?.coerceIn(range)
  val valueText = value?.let { format(it) }
  Column {
    Row {
      Text(label, style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
      if (valueText != null) {
        Text(
          valueText,
          style = MaterialTheme.typography.bodyMedium,
          color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
      }
    }
    Slider(
      value = value ?: range.start,
      onValueChange = {
        dragging = true
        drag = it
      },
      onValueChangeFinished = {
        dragging = false
        drag?.let(onCommit)
      },
      valueRange = range,
      steps = steps,
      enabled = enabled && value != null,
      modifier =
        Modifier.semantics {
          contentDescription = label
          if (valueText != null) stateDescription = valueText
        },
    )
  }
}

private const val MAX_TICKS = 10
