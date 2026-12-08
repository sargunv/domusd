package dev.sargunv.domusd.ui.home

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import dev.sargunv.domusd.R
import dev.sargunv.domusd.api.models.EntitiesResponse
import dev.sargunv.domusd.api.models.EntityView
import dev.sargunv.domusd.api.models.TemperatureUnit
import dev.sargunv.domusd.data.ApiException
import dev.sargunv.domusd.data.DomusdApi
import dev.sargunv.domusd.data.LiveUpdate
import dev.sargunv.domusd.ui.UiText
import dev.sargunv.domusd.ui.toUiText
import kotlin.math.roundToInt
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.onStart
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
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
  val error: UiText? = null,
  /** A transient failure to show in a snackbar; cleared by [HomeViewModel.messageShown]. */
  val message: UiText? = null,
  /** Power the user just asked for, held until the kernel's view catches up. */
  val pendingPower: Map<String, Boolean> = emptyMap(),
  /** Entities with commands still on their way, or not yet reflected in [rooms]. */
  val writing: Set<String> = emptySet(),
  /**
   * Bumped whenever an entity's writes settle. [writing] can turn on and off within one frame, so
   * controls watch this to drop a value the kernel didn't take.
   */
  val writesSettled: Long = 0,
  val live: Boolean = true,
)

class HomeViewModel(private val api: DomusdApi) : ViewModel() {
  private val state = MutableStateFlow(HomeUiState())

  /**
   * One refetch in flight and at most one waiting: sustained events can't starve it. Each is
   * followed by a short pause so a burst of events costs one or two fetches.
   */
  private val refreshRequests =
    MutableSharedFlow<Unit>(extraBufferCapacity = 1, onBufferOverflow = BufferOverflow.DROP_OLDEST)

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

  // Loads run one at a time, so an older snapshot never lands after a newer one.
  private val loadLock = Mutex()
  private var loadsRequested = 0L
  private var loadsCovered = 0L

  /** Commands waiting per entity, in order, by what they change; the newest of each kind wins. */
  private val queued = mutableMapOf<String, LinkedHashMap<String, suspend () -> Unit>>()

  init {
    viewModelScope.launch { load() }
    viewModelScope.launch {
      try {
        val health = api.health()
        state.update { it.copy(homeName = health.homeName) }
      } catch (_: ApiException) {}
    }
    viewModelScope.launch {
      refreshRequests.collect {
        load()
        delay(LIVE_COALESCE_MS)
      }
    }
  }

  fun refresh() {
    state.update {
      if (it.rooms.isEmpty()) it.copy(loading = true) else it.copy(refreshing = true)
    }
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

  /** Sets a number entity, e.g. a virtual setpoint; [value] is already on the entity's step. */
  fun setNumber(entity: EntityView, value: Double) {
    override(
      entity,
      mapOf("kind" to JsonPrimitive("number"), "value" to JsonPrimitive(value)),
      reason = "Set from the Android app",
    )
  }

  fun resumeAuto(entity: EntityView) {
    enqueue(entity, "resume") { api.resumeAuto(entity.id) }
  }

  private fun override(entity: EntityView, desired: Map<String, JsonElement>, reason: String) {
    // Virtual entities with nothing driving them are momentary, like the web console.
    val ttl =
      if (entity.isVirtual == true && entity.automationWants.isEmpty()) 5L
      else DomusdApi.OVERRIDE_TTL_SECONDS
    enqueue(entity, desired.getValue("kind").toString()) {
      val response = api.override(entity.id, desired, reason, ttl)
      val failure = response.commandFailures.firstOrNull { it.entityId == entity.id }
      if (failure != null) {
        // The device didn't get it. Drop the override rather than leave the control showing a
        // state the device isn't in; the user can try again once it's back.
        state.update {
          it.copy(
            pendingPower = it.pendingPower - entity.id,
            message = UiText.Res(R.string.device_no_response, listOf(entity.name, failure.error)),
          )
        }
        try {
          api.resumeAuto(entity.id)
        } catch (_: ApiException) {}
      }
    }
  }

  /**
   * Sends an entity's commands one at a time, then reloads. Once nothing is left to send, the
   * kernel's view includes every command, so the entity's pending power can go. An entity has a
   * queue exactly while its writer runs.
   */
  private fun enqueue(entity: EntityView, kind: String, call: suspend () -> Unit) {
    state.update { it.copy(writing = it.writing + entity.id) }
    queued[entity.id]?.let { queue ->
      queue.remove(kind)
      queue[kind] = call
      return
    }
    val queue = linkedMapOf(kind to call)
    queued[entity.id] = queue
    viewModelScope.launch {
      while (true) {
        val next = queue.entries.firstOrNull()
        if (next != null) {
          queue.remove(next.key)
          try {
            next.value()
          } catch (e: ApiException) {
            val error = UiText.Res(R.string.change_failed, listOf(entity.name, e.toUiText()))
            state.update { it.copy(message = error) }
          }
          continue
        }
        load()
        if (queue.isEmpty()) break
      }
      queued.remove(entity.id)
      state.update {
        it.copy(
          pendingPower = it.pendingPower - entity.id,
          writing = it.writing - entity.id,
          writesSettled = it.writesSettled + 1,
        )
      }
    }
  }

  /** Fetches a snapshot taken after this call; calls that overlap share one fetch. */
  private suspend fun load() {
    val ticket = ++loadsRequested
    loadLock.withLock {
      if (loadsCovered >= ticket) return
      val covers = loadsRequested
      fetch()
      loadsCovered = covers
    }
  }

  private suspend fun fetch() {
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
        if (it.rooms.isEmpty()) it.copy(loading = false, refreshing = false, error = e.toUiText())
        else it.copy(refreshing = false, message = e.toUiText())
      }
    }
  }

  companion object {
    private const val LIVE_COALESCE_MS = 250L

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
