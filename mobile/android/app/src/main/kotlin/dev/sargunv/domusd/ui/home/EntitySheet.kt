package dev.sargunv.domusd.ui.home

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderState
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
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
import dev.sargunv.domusd.data.power
import dev.sargunv.domusd.data.summary
import kotlin.math.roundToInt

/** Every control an entity offers, in a modal bottom sheet. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun EntitySheet(
  entity: EntityView,
  unit: TemperatureUnit,
  pendingPower: Boolean?,
  onDismiss: () -> Unit,
  onPowerChange: (Boolean) -> Unit,
  onBrightnessChange: (Float) -> Unit,
  onColorTemperatureChange: (Float) -> Unit,
  onResumeAuto: () -> Unit,
) {
  val enabled = !entity.isUnavailable
  ModalBottomSheet(onDismissRequest = onDismiss) {
    Column(
      modifier = Modifier.fillMaxWidth().padding(start = 24.dp, end = 24.dp, bottom = 24.dp),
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
          entity.summary(unit)?.let {
            Text(
              it,
              style = MaterialTheme.typography.bodyMedium,
              color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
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
          value = entity.brightness()?.toFloat() ?: 0f,
          range = 0f..100f,
          steps = 0,
          format = { "${it.roundToInt()}%" },
          enabled = enabled,
          onCommit = onBrightnessChange,
          key = entity,
        )
      }
      if (entity.has(TraitKind.COLOR_TEMP)) {
        val meta = entity.traitMeta?.get(TraitKind.COLOR_TEMP.value)
        val min = meta?.min?.toFloat() ?: 2000f
        val max = meta?.max?.toFloat() ?: 6500f
        LevelSlider(
          label = stringResource(R.string.color_temperature),
          value = entity.kelvin()?.toFloat() ?: 2700f,
          range = min..max,
          steps = 0,
          format = { "${it.roundToInt()} K" },
          enabled = enabled,
          onCommit = onColorTemperatureChange,
          key = entity,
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
 * A slider that follows the device until dragged, then holds the dragged value until the entity
 * next changes (by which time the kernel reports the command in flight). [key] resets it to the
 * reported value whenever the entity updates.
 */
@Composable
private fun LevelSlider(
  label: String,
  value: Float,
  range: ClosedFloatingPointRange<Float>,
  steps: Int,
  format: (Float) -> String,
  enabled: Boolean,
  onCommit: (Float) -> Unit,
  key: Any,
) {
  val state = remember(key) { SliderState(value.coerceIn(range), steps, range) }
  Column {
    Row {
      Text(label, style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
      Text(
        format(state.value),
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
      )
    }
    Slider(
      state = state,
      onValueChange = { state.value = it },
      onValueChangeFinished = { onCommit(state.value) },
      enabled = enabled,
      modifier = Modifier.semantics { contentDescription = label },
    )
  }
}
