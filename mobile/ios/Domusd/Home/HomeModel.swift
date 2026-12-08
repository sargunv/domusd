import DomusKit
import Foundation
import Observation
import OpenAPIRuntime

/// The home's entities, kept fresh from the kernel's change feed, and the
/// controls that change them.
@Observable
final class HomeModel {
  struct Room: Identifiable {
    var id: String
    var name: String
    var entities: [Entity]
  }

  /// A control the user just moved, shown until the kernel's view catches up.
  struct Intent: Hashable {
    var entityID: String
    var trait: TraitKind
  }

  let client: KernelClient
  private(set) var entities: [Entity] = []
  private(set) var roomNames: [String: String] = [:]
  private(set) var temperatureUnit = UnitTemperature.celsius
  private(set) var hasLoaded = false
  private(set) var loadError: String?
  private(set) var isLive = false
  private(set) var intents: [Intent: OpenAPIValueContainer] = [:]
  var actionError: String?

  /// The fetch loop in flight, and whether a caller wants another pass.
  @ObservationIgnored private var loadTask: Task<Void, Never>?
  @ObservationIgnored private var needsLoad = false
  /// A refetch waiting out a burst of change events.
  @ObservationIgnored private var refreshTask: Task<Void, Never>?
  /// The newest value asked of each control, while a write for it is in
  /// flight, and which controls have one.
  @ObservationIgnored private var queuedWrites: [Intent: Write] = [:]
  @ObservationIgnored private var writing: Set<Intent> = []

  /// Lease owner for changes made from this app, like the web console's `web`.
  static let leaseOwner = "ios"
  /// How long a manual change holds before automations take over again.
  static let leaseTTL: Int64 = 3600

  init(client: KernelClient) {
    self.client = client
  }

  var rooms: [Room] {
    Dictionary(grouping: entities, by: \.room)
      .map { id, entities in
        Room(
          id: id, name: roomNames[id] ?? id,
          entities: entities.sorted {
            $0.name.localizedStandardCompare($1.name) == .orderedAscending
          })
      }
      .sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
  }

  func entity(id: String) -> Entity? {
    entities.first { $0.id == id }
  }

  /// Fetches the entities, after any fetch already in flight, so responses
  /// land in order. Callers that arrive mid-fetch share the next pass.
  func load() async {
    needsLoad = true
    let task =
      loadTask
      ?? Task {
        while needsLoad {
          needsLoad = false
          await fetch()
        }
        loadTask = nil
      }
    loadTask = task
    await task.value
  }

  private func fetch() async {
    do {
      let response = try await client.entities()
      entities = response.entities
      roomNames = response.rooms.additionalProperties
      temperatureUnit = response.temperatureUnit == .f ? .fahrenheit : .celsius
      loadError = nil
    } catch is CancellationError {
      return
    } catch {
      loadError = error.localizedDescription
    }
    hasLoaded = true
  }

  /// Refetches whenever the kernel reports a change, coalescing bursts.
  func followLiveUpdates() async {
    for await update in client.liveUpdates() {
      switch update {
      case .connected:
        isLive = true
        scheduleRefresh()
      case .changed:
        scheduleRefresh()
      case .disconnected:
        isLive = false
      }
    }
    isLive = false
    refreshTask?.cancel()
    refreshTask = nil
  }

  /// Refetches shortly, so a burst of changes costs one fetch. A change that
  /// arrives while waiting is covered by the fetch after the wait; one that
  /// arrives later schedules another.
  private func scheduleRefresh() {
    guard refreshTask == nil else { return }
    refreshTask = Task {
      do { try await Task.sleep(for: .milliseconds(200)) } catch { return }
      refreshTask = nil
      await load()
    }
  }

  // MARK: Controls

  func isOn(_ entity: Entity) -> Bool {
    intents[Intent(entityID: entity.id, trait: .switchable)]?.value as? Bool
      ?? entity.power.current ?? false
  }

  func setPower(_ entity: Entity, on: Bool) async {
    await change(
      entity, .switchable, ["kind": "switchable", "on": .init(booleanLiteral: on)],
      intent: .init(booleanLiteral: on),
      reason: on ? "Turned on from the iOS app" : "Turned off from the iOS app"
    )
  }

  func setBrightness(_ entity: Entity, percent: Double) async {
    let value = percent.rounded()
    await change(
      entity, .dimmable, ["kind": "dimmable", "brightness_pct": .init(floatLiteral: value)],
      intent: .init(floatLiteral: value),
      reason: "Dimmed from the iOS app"
    )
  }

  func setColorTemperature(_ entity: Entity, kelvin: Double) async {
    let value = kelvin.rounded()
    await change(
      entity, .colorTemp, ["kind": "color_temp", "kelvin": .init(floatLiteral: value)],
      intent: .init(floatLiteral: value),
      reason: "Color temperature set from the iOS app"
    )
  }

  /// Hands a trait back to automations by dropping this app's lease.
  func returnToAuto(_ entity: Entity) async {
    do {
      try await client.releaseLease(entityID: entity.id, owner: Self.leaseOwner)
    } catch {
      actionError = String(
        localized: "Couldn't return \(entity.name) to auto. \(error.localizedDescription)")
    }
    await load()
  }

  func intent(_ entity: Entity, _ trait: TraitKind) -> Double? {
    switch intents[Intent(entityID: entity.id, trait: trait)]?.value {
    case let value as Double: value
    case let value as Int: Double(value)
    default: nil
    }
  }

  private struct Write {
    var desired: [String: OpenAPIValueContainer]
    var reason: String
  }

  /// Sends one control's writes one at a time, so quick changes reach the
  /// kernel in order. A change made while one is in flight replaces any
  /// other waiting and goes next.
  private func change(
    _ entity: Entity,
    _ trait: TraitKind,
    _ desired: [String: OpenAPIValueContainer],
    intent value: OpenAPIValueContainer,
    reason: String
  ) async {
    let intent = Intent(entityID: entity.id, trait: trait)
    intents[intent] = value
    queuedWrites[intent] = Write(desired: desired, reason: reason)
    guard writing.insert(intent).inserted else { return }
    while let write = queuedWrites.removeValue(forKey: intent) {
      do {
        try await client.acquireLease(
          entityID: entity.id,
          desired: write.desired,
          reason: write.reason,
          owner: Self.leaseOwner,
          ttlSeconds: Self.leaseTTL
        )
      } catch {
        actionError = String(
          localized: "Couldn't change \(entity.name). \(error.localizedDescription)")
      }
    }
    writing.remove(intent)
    let sent = intents[intent]
    await load()
    if !writing.contains(intent), intents[intent] == sent { intents[intent] = nil }
  }
}
