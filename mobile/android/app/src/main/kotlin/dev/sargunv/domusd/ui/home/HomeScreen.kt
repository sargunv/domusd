package dev.sargunv.domusd.ui.home

import androidx.annotation.DrawableRes
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.sargunv.domusd.R
import dev.sargunv.domusd.api.models.EntityView
import dev.sargunv.domusd.api.models.TraitKind
import dev.sargunv.domusd.data.has
import dev.sargunv.domusd.data.isUnavailable
import dev.sargunv.domusd.data.notResponding
import dev.sargunv.domusd.data.power
import dev.sargunv.domusd.ui.asString
import dev.sargunv.domusd.ui.designsystem.EmptyState
import dev.sargunv.domusd.ui.designsystem.ErrorState
import dev.sargunv.domusd.ui.designsystem.LoadingState
import kotlin.time.Clock
import kotlin.time.Duration.Companion.seconds
import kotlin.time.Instant
import kotlinx.coroutines.delay

@Composable
fun HomeScreen(viewModel: HomeViewModel, onOpenSettings: () -> Unit) {
  val state by viewModel.uiState.collectAsStateWithLifecycle()
  val snackbarHostState = remember { SnackbarHostState() }
  val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
  var selectedId by rememberSaveable { mutableStateOf<String?>(null) }
  // Ticks so a command that never lands turns into "Not responding" without a reload.
  val now by
    produceState(Clock.System.now()) {
      while (true) {
        delay(5.seconds)
        value = Clock.System.now()
      }
    }

  val message = state.message?.asString()
  LaunchedEffect(message) {
    if (message == null) return@LaunchedEffect
    snackbarHostState.showSnackbar(message)
    viewModel.messageShown()
  }

  Scaffold(
    modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
    // Rows sit on a container color so each room reads as one segmented group.
    containerColor = MaterialTheme.colorScheme.surfaceContainer,
    topBar = {
      LargeTopAppBar(
        title = { Text(state.homeName ?: stringResource(R.string.nav_home)) },
        actions = {
          IconButton(onClick = onOpenSettings) {
            Icon(painterResource(R.drawable.ic_settings), stringResource(R.string.nav_settings))
          }
        },
        scrollBehavior = scrollBehavior,
        colors =
          TopAppBarDefaults.topAppBarColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainer,
            scrolledContainerColor = MaterialTheme.colorScheme.surfaceContainer,
          ),
      )
    },
    snackbarHost = { SnackbarHost(snackbarHostState) },
  ) { padding ->
    when {
      state.loading -> LoadingState(Modifier.padding(padding))
      state.error != null ->
        ErrorState(
          message = state.error?.asString().orEmpty(),
          onRetry = viewModel::refresh,
          modifier = Modifier.padding(padding),
        )
      else ->
        PullToRefreshBox(
          isRefreshing = state.refreshing,
          onRefresh = viewModel::refresh,
          modifier = Modifier.fillMaxSize().padding(top = padding.calculateTopPadding()),
        ) {
          if (state.rooms.isEmpty()) {
            EmptyState(
              icon = R.drawable.ic_lightbulb,
              title = stringResource(R.string.home_empty),
              description = stringResource(R.string.home_empty_body),
              modifier = Modifier.padding(bottom = padding.calculateBottomPadding()),
            )
          } else {
            val layoutDirection = LocalLayoutDirection.current
            RoomList(
              state = state,
              now = now,
              onPowerChange = viewModel::setPower,
              onOpen = { selectedId = it.id },
              // The list scrolls behind the system bars, ending clear of them.
              contentPadding =
                PaddingValues(
                  start = padding.calculateStartPadding(layoutDirection) + 16.dp,
                  end = padding.calculateEndPadding(layoutDirection) + 16.dp,
                  bottom = padding.calculateBottomPadding() + 16.dp,
                ),
            )
          }
        }
    }
  }

  val selected =
    state.rooms.firstNotNullOfOrNull { room -> room.entities.find { it.id == selectedId } }
  if (selected != null) {
    EntitySheet(
      entity = selected,
      unit = state.temperatureUnit,
      pendingPower = state.pendingPower[selected.id],
      notResponding = selected.notResponding(now),
      writing = selected.id in state.writing,
      writesSettled = state.writesSettled,
      onDismiss = { selectedId = null },
      onPowerChange = { viewModel.setPower(selected, it) },
      onBrightnessChange = { viewModel.setBrightness(selected, it) },
      onColorTemperatureChange = { viewModel.setColorTemperature(selected, it) },
      onNumberChange = { viewModel.setNumber(selected, it) },
      onResumeAuto = { viewModel.resumeAuto(selected) },
    )
  }
}

@Composable
private fun RoomList(
  state: HomeUiState,
  now: Instant,
  onPowerChange: (EntityView, Boolean) -> Unit,
  onOpen: (EntityView) -> Unit,
  contentPadding: PaddingValues,
) {
  LazyColumn(
    modifier = Modifier.fillMaxSize(),
    contentPadding = contentPadding,
    horizontalAlignment = Alignment.CenterHorizontally,
  ) {
    if (!state.live) {
      item(key = "live") {
        Row(
          modifier = Modifier.widthIn(max = 720.dp).fillMaxWidth().padding(vertical = 8.dp),
          verticalAlignment = Alignment.CenterVertically,
          horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
          Icon(
            painterResource(R.drawable.ic_cloud_off),
            null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
          )
          Text(
            stringResource(R.string.live_offline),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
          )
        }
      }
    }
    state.rooms.forEach { room ->
      item(key = "room:${room.id}", contentType = "header") {
        Text(
          room.name,
          style = MaterialTheme.typography.titleSmall,
          color = MaterialTheme.colorScheme.primary,
          modifier =
            Modifier.widthIn(max = 720.dp)
              .fillMaxWidth()
              .padding(start = 16.dp, top = 20.dp, bottom = 8.dp)
              .semantics { heading() },
        )
      }
      itemsIndexed(
        room.entities,
        key = { _, entity -> "entity:${entity.id}" },
        contentType = { _, _ -> "entity" },
      ) { index, entity ->
        EntityRow(
          entity = entity,
          summary = entity.summary(state.temperatureUnit),
          notResponding = entity.notResponding(now),
          isOn = state.pendingPower[entity.id] ?: entity.power().isOn,
          index = index,
          count = room.entities.size,
          onPowerChange = { onPowerChange(entity, it) },
          onClick = { onOpen(entity) },
          modifier =
            Modifier.widthIn(max = 720.dp)
              .padding(bottom = ListItemDefaults.SegmentedGap)
              .animateItem(),
        )
      }
    }
  }
}

@Composable
private fun EntityRow(
  entity: EntityView,
  summary: String?,
  notResponding: Boolean,
  isOn: Boolean,
  index: Int,
  count: Int,
  onPowerChange: (Boolean) -> Unit,
  onClick: () -> Unit,
  modifier: Modifier = Modifier,
) {
  val switchable = entity.has(TraitKind.SWITCHABLE)
  SegmentedListItem(
    onClick = onClick,
    shapes = ListItemDefaults.segmentedShapes(index = index, count = count),
    modifier = modifier,
    supportingContent =
      if (notResponding) {
        { NotResponding() }
      } else {
        summary?.let { { Text(it) } }
      },
    leadingContent = { EntityIcon(entity, active = switchable && isOn && !notResponding) },
    trailingContent =
      if (switchable) {
        {
          val label = stringResource(R.string.power_of, entity.name)
          Switch(
            checked = isOn,
            onCheckedChange = onPowerChange,
            enabled = !entity.isUnavailable,
            modifier = Modifier.semantics { contentDescription = label },
          )
        }
      } else null,
    colors = ListItemDefaults.segmentedColors(),
  ) {
    Text(entity.name)
  }
}

@Composable
internal fun EntityIcon(entity: EntityView, active: Boolean) {
  val container =
    if (active) MaterialTheme.colorScheme.primaryContainer
    else MaterialTheme.colorScheme.surfaceContainerHighest
  val content =
    if (active) MaterialTheme.colorScheme.onPrimaryContainer
    else MaterialTheme.colorScheme.onSurfaceVariant
  Box(
    modifier = Modifier.size(40.dp).clip(CircleShape).background(container),
    contentAlignment = Alignment.Center,
  ) {
    Icon(painterResource(entity.iconRes()), contentDescription = null, tint = content)
  }
}

@DrawableRes
private fun EntityView.iconRes(): Int =
  when {
    has(TraitKind.DIMMABLE) || has(TraitKind.COLOR_TEMP) || has(TraitKind.COLOR_RGB) ->
      R.drawable.ic_lightbulb
    has(TraitKind.CLIMATE) -> R.drawable.ic_thermostat
    has(TraitKind.MEDIA_PLAYER) -> R.drawable.ic_speaker
    has(TraitKind.SWITCHABLE) -> R.drawable.ic_power_settings_new
    has(TraitKind.CONTACT_SENSOR) -> R.drawable.ic_sensor_door
    has(TraitKind.AIR_QUALITY) -> R.drawable.ic_air
    has(TraitKind.ENERGY_METER) -> R.drawable.ic_bolt
    has(TraitKind.BUTTON) || has(TraitKind.TRIGGER_ONLY) -> R.drawable.ic_touch_app
    has(TraitKind.NUMBER) || has(TraitKind.SELECT) -> R.drawable.ic_tune
    else -> R.drawable.ic_sensors
  }

/** In place of an entity's state when it hasn't confirmed a change. */
@Composable
internal fun NotResponding() {
  Row(
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(4.dp),
  ) {
    Icon(
      painterResource(R.drawable.ic_warning),
      contentDescription = null,
      tint = MaterialTheme.colorScheme.error,
      modifier = Modifier.size(16.dp),
    )
    Text(stringResource(R.string.not_responding), color = MaterialTheme.colorScheme.error)
  }
}
