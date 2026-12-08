package dev.sargunv.domusd.ui.home

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import dev.sargunv.domusd.api.models.EntitiesResponse
import dev.sargunv.domusd.api.models.EntityView
import dev.sargunv.domusd.api.models.TemperatureUnit
import dev.sargunv.domusd.data.ApiException
import dev.sargunv.domusd.data.DomusdApi
import dev.sargunv.domusd.data.LiveUpdate
import kotlin.math.roundToInt
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.onStart
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive

data class RoomSection(val id: String, val name: String, val entities: List<EntityView>)

data class HomeUiState(
  val homeName: String? = null,
  val rooms: List<RoomSection> = emptyList(),
  val temperatureUnit: TemperatureUnit = TemperatureUnit.C,
  val loading: Boolean = true,
  val refreshing: Boolean = false,
  /** Why nothing could be loaded; shown in place of the list. */
  val error: String? = null,
  /** A transient failure to show in a snackbar; cleared by [HomeViewModel.messageShown]. */
  val message: String? = null,
  /** Power the user just asked for, held until the kernel's view catches up. */
  val pendingPower: Map<String, Boolean> = emptyMap(),
  val live: Boolean = true,
)

@OptIn(FlowPreview::class)
class HomeViewModel(private val api: DomusdApi) : ViewModel() {
  private val state = MutableStateFlow(HomeUiState())
  private val refreshRequests = MutableSharedFlow<Unit>(extraBufferCapacity = 1)

  /** Follows `/api/v1/ws` only while the screen is visible, refetching on every change. */
  private val live =
    api
      .liveUpdates()
      .onEach { if (it != LiveUpdate.Disconnected) refreshRequests.tryEmit(Unit) }
      .map { it != LiveUpdate.Disconnected }
      .onStart { emit(true) }
      .distinctUntilChanged()

  val uiState: StateFlow<HomeUiState> =
    combine(state, live) { state, live -> state.copy(live = live) }
      .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5_000), state.value)

  init {
    viewModelScope.launch { load() }
    viewModelScope.launch {
      runCatching { api.health() }
        .onSuccess { health -> state.update { it.copy(homeName = health.homeName) } }
    }
    // Bursts of kernel events coalesce into one refetch.
    viewModelScope.launch { refreshRequests.debounce(200).collect { load() } }
  }

  fun refresh() {
    state.update { it.copy(refreshing = true) }
    viewModelScope.launch { load() }
  }

  fun messageShown() {
    state.update { it.copy(message = null) }
  }

  fun setPower(entity: EntityView, on: Boolean) {
    state.update { it.copy(pendingPower = it.pendingPower + (entity.id to on)) }
    override(
      entity,
      mapOf("kind" to JsonPrimitive("switchable"), "on" to JsonPrimitive(on)),
      reason = "Turned ${if (on) "on" else "off"} from the Android app",
    )
  }

  fun setBrightness(entity: EntityView, percent: Float) {
    override(
      entity,
      mapOf(
        "kind" to JsonPrimitive("dimmable"),
        "brightness_pct" to JsonPrimitive(percent.roundToInt()),
      ),
      reason = "Dimmed from the Android app",
    )
  }

  fun setColorTemperature(entity: EntityView, kelvin: Float) {
    override(
      entity,
      mapOf("kind" to JsonPrimitive("color_temp"), "kelvin" to JsonPrimitive(kelvin.roundToInt())),
      reason = "Color temperature set from the Android app",
    )
  }

  fun resumeAuto(entity: EntityView) {
    mutate(entity) { api.resumeAuto(entity.id) }
  }

  private fun override(entity: EntityView, desired: Map<String, JsonElement>, reason: String) {
    // Virtual entities with nothing driving them are momentary, like the web console.
    val ttl =
      if (entity.isVirtual == true && entity.automationWants.isEmpty()) 5L
      else DomusdApi.OVERRIDE_TTL_SECONDS
    mutate(entity) { api.override(entity.id, desired, reason, ttl) }
  }

  private fun mutate(entity: EntityView, call: suspend () -> Unit) {
    viewModelScope.launch {
      try {
        call()
      } catch (e: ApiException) {
        state.update { it.copy(message = "Couldn't change ${entity.name}: ${e.message}") }
      }
      load()
      state.update { it.copy(pendingPower = it.pendingPower - entity.id) }
    }
  }

  private suspend fun load() {
    try {
      val response = api.entities()
      state.update {
        it.copy(
          rooms = response.toRooms(),
          temperatureUnit = response.temperatureUnit,
          loading = false,
          refreshing = false,
          error = null,
        )
      }
    } catch (e: ApiException) {
      state.update {
        if (it.rooms.isEmpty()) it.copy(loading = false, refreshing = false, error = e.message)
        else it.copy(refreshing = false, message = e.message)
      }
    }
  }

  companion object {
    fun factory(api: DomusdApi) = viewModelFactory { initializer { HomeViewModel(api) } }
  }
}

/** Groups entities by room, in the order the topology declares rooms. */
private fun EntitiesResponse.toRooms(): List<RoomSection> {
  val byRoom = entities.groupBy { it.room }
  val order = rooms.keys + (byRoom.keys - rooms.keys).sorted()
  return order.mapNotNull { id ->
    val members = byRoom[id] ?: return@mapNotNull null
    RoomSection(
      id,
      rooms[id] ?: id.replace('_', ' ').replaceFirstChar(Char::uppercase),
      members.sortedBy { it.name },
    )
  }
}
