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

  /// A command a device's driver couldn't deliver, to tell the user about.
  struct CommandFailureNotice: Identifiable {
    let id = UUID()
    var entityName: String
    var error: String
  }

  let client: KernelClient
  /// The server's version and home, once loaded.
  private(set) var health: Health?
  private(set) var entities: [Entity] = []
  private(set) var roomNames: [String: String] = [:]
  private(set) var temperatureUnit = UnitTemperature.celsius
  private(set) var hasLoaded = false
  private(set) var loadError: String?
  private(set) var isLive = false
  private(set) var intents: [Intent: OpenAPIValueContainer] = [:]
  var actionError: String?
  var commandFailure: CommandFailureNotice?
  /// Moves forward when an unconfirmed change's grace period ends, so
  /// statuses that depend on the time update.
  private(set) var now = Date.now

  /// The newest fetch, and the one waiting for it to finish, if any.
  @ObservationIgnored private var lastFetch: Task<Void, Never>?
  @ObservationIgnored private var queuedFetch: Task<Void, Never>?
  /// A refetch waiting out a burst of change events.
  @ObservationIgnored private var refreshTask: Task<Void, Never>?
  /// The newest value asked of each control, while a write for it is in
  /// flight, and which controls have one.
  @ObservationIgnored private var queuedWrites: [Intent: Write] = [:]
  private var writing: Set<Intent> = []
  /// When this app last finished sending each control's change.
  private var sentAt: [Intent: Date] = [:]
  /// The value of each control's latest change that a driver couldn't deliver.
  private var failures: [Intent: OpenAPIValueContainer] = [:]
  @ObservationIgnored private var clockTask: Task<Void, Never>?
  /// Entities whose leases from this app are being released.
  private var releasing: Set<String> = []

  /// Lease owner for changes made from this app, like the web console's `web`.
  static let leaseOwner = "ios"
  /// How long a manual change holds before automations take over again.
  static let leaseTTL: Int64 = 3600
  /// How long a change to a virtual entity holds, like the web console: the
  /// kernel keeps its value, so the lease only needs to land it.
  static let virtualLeaseTTL: Int64 = 5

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

  var homeName: String {
    health?.homeName ?? String(localized: "Home")
  }

  /// Fetches the entities, after any fetch already in flight, so responses
  /// land in order, and returns once a fetch that started after the call
  /// lands. Callers that arrive before the queued fetch starts share it.
  func load() async {
    if let queuedFetch {
      await queuedFetch.value
      return
    }
    let task = Task { [previous = lastFetch] in
      await previous?.value
      queuedFetch = nil
      await fetch()
    }
    queuedFetch = task
    lastFetch = task
    await task.value
  }

  private func fetch() async {
    // The home's name and version rarely change; once is enough.
    if health == nil { health = try? await client.health() }
    do {
      let response = try await client.entities()
      entities = response.entities
      roomNames = response.rooms.additionalProperties
      temperatureUnit = response.temperatureUnit == .f ? .fahrenheit : .celsius
      loadError = nil
    } catch {
      loadError = error.localizedDescription
    }
    hasLoaded = true
    scheduleClock()
  }

  /// Wakes ``now`` when the next unconfirmed change runs out of time.
  private func scheduleClock() {
    clockTask?.cancel()
    let current = Date.now
    now = current
    let next = entities.compactMap { entity -> Date? in
      entity.power.changeDeadline(sentAt: sentAt[Intent(entityID: entity.id, trait: .switchable)])
    }.filter { $0 > current }.min()
    guard let next else { return }
    clockTask = Task {
      do { try await Task.sleep(for: .seconds(next.timeIntervalSinceNow)) } catch { return }
      scheduleClock()
    }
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

  /// The switch's position: the change on its way, else what the device
  /// reports once a change stops counting as on its way.
  func isOn(_ entity: Entity) -> Bool {
    if let intent = intents[Intent(entityID: entity.id, trait: .switchable)]?.value as? Bool {
      return intent
    }
    let power = entity.power
    if case .notResponding = powerStatus(entity) { return power.reported ?? false }
    return power.current ?? false
  }

  /// How the latest change to the entity's power is going.
  func powerStatus(_ entity: Entity) -> ChangeStatus<Bool> {
    let key = Intent(entityID: entity.id, trait: .switchable)
    return entity.power.changeStatus(
      sending: writing.contains(key) ? intents[key]?.value as? Bool : nil,
      sentAt: sentAt[key],
      failed: failures[key]?.value as? Bool,
      now: now
    )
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

  func setNumber(_ entity: Entity, value: Double) async {
    let value = entity.numberSettings.snap(value)
    await change(
      entity, .number, ["kind": "number", "value": .init(floatLiteral: value)],
      intent: .init(floatLiteral: value),
      reason: "Set from the iOS app",
      ttlSeconds: entity.isVirtual == true && entity.automationWants.additionalProperties.isEmpty
        ? Self.virtualLeaseTTL : Self.leaseTTL
    )
  }

  /// Whether a change to any of the entity's controls is still on its way.
  func isChanging(_ entity: Entity) -> Bool {
    writing.contains { $0.entityID == entity.id }
  }

  /// Whether the entity is being handed back to automations.
  func isReturningToAuto(_ entity: Entity) -> Bool {
    releasing.contains(entity.id)
  }

  /// Hands the entity back to automations by dropping this app's leases on
  /// it. Not while a change is on its way, which would take a lease again;
  /// the entity's controls wait for it in turn.
  func returnToAuto(_ entity: Entity) async {
    guard !isChanging(entity), releasing.insert(entity.id).inserted else { return }
    do {
      try await client.releaseLease(entityID: entity.id, owner: Self.leaseOwner)
    } catch {
      actionError = String(
        localized: "Couldn't return \(entity.name) to auto. \(error.localizedDescription)")
    }
    releasing.remove(entity.id)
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
    var value: OpenAPIValueContainer
  }

  /// Sends one control's writes one at a time, so quick changes reach the
  /// kernel in order. A change made while one is in flight replaces any
  /// other waiting and goes next.
  private func change(
    _ entity: Entity,
    _ trait: TraitKind,
    _ desired: [String: OpenAPIValueContainer],
    intent value: OpenAPIValueContainer,
    reason: String,
    ttlSeconds: Int64 = leaseTTL
  ) async {
    guard !isReturningToAuto(entity) else { return }
    let intent = Intent(entityID: entity.id, trait: trait)
    intents[intent] = value
    failures[intent] = nil
    queuedWrites[intent] = Write(desired: desired, reason: reason, value: value)
    guard writing.insert(intent).inserted else { return }
    while let write = queuedWrites.removeValue(forKey: intent) {
      do {
        let failed = try await client.acquireLease(
          entityID: entity.id,
          desired: write.desired,
          reason: write.reason,
          owner: Self.leaseOwner,
          ttlSeconds: ttlSeconds
        )
        if let error = failed.error(for: entity.id) {
          // Show what the device reports, not what it didn't get, unless
          // a newer change is already waiting.
          failures[intent] = write.value
          if queuedWrites[intent] == nil { intents[intent] = nil }
          commandFailure = CommandFailureNotice(entityName: entity.name, error: error)
        }
      } catch {
        actionError = String(
          localized: "Couldn't change \(entity.name). \(error.localizedDescription)")
      }
    }
    writing.remove(intent)
    sentAt[intent] = .now
    let sent = intents[intent]
    await load()
    if !writing.contains(intent), intents[intent] == sent { intents[intent] = nil }
  }
}
