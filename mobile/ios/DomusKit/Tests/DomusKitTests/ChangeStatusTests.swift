import Foundation
import Testing

@testable import DomusKit

struct ChangeStatusTests {
  private let commandedAt = Date(timeIntervalSince1970: 1_000_000)

  private func pendingOn(reported: Bool? = false) -> TraitState<Bool> {
    TraitState(reported: reported, pending: true, commandedAt: commandedAt)
  }

  @Test func settlesWhenNothingIsPending() {
    let state = TraitState<Bool>(reported: true)
    #expect(state.changeStatus(now: commandedAt) == .settled)
    #expect(state.changeDeadline() == nil)
  }

  @Test func changesWhileSending() {
    let state = TraitState<Bool>(reported: false)
    #expect(state.changeStatus(sending: true, now: commandedAt) == .changing(to: true))
    // Sending what the device already reports changes nothing.
    #expect(state.changeStatus(sending: false, now: commandedAt) == .settled)
  }

  @Test func changesWithinTheGracePeriod() {
    let state = pendingOn()
    #expect(state.changeStatus(now: commandedAt) == .changing(to: true))
    #expect(
      state.changeStatus(now: commandedAt.addingTimeInterval(7.9)) == .changing(to: true))
  }

  @Test func stopsRespondingAfterTheGracePeriod() {
    let state = pendingOn()
    #expect(state.changeDeadline() == commandedAt.addingTimeInterval(8))
    #expect(
      state.changeStatus(now: commandedAt.addingTimeInterval(8)) == .notResponding(wanted: true))
  }

  /// An automation's command from long ago, to a device that never reported,
  /// as with grow lights switched on at startup.
  @Test func staleCommandsToSilentDevicesAreNotResponding() {
    let state = pendingOn(reported: nil)
    #expect(
      state.changeStatus(now: commandedAt.addingTimeInterval(3600))
        == .notResponding(wanted: true))
  }

  @Test func theAppsOwnSendExtendsTheGracePeriod() {
    // The server's clock runs behind the phone's.
    let sentAt = commandedAt.addingTimeInterval(30)
    let state = pendingOn()
    #expect(
      state.changeStatus(sentAt: sentAt, now: sentAt.addingTimeInterval(5))
        == .changing(to: true))
    #expect(state.changeDeadline(sentAt: sentAt) == sentAt.addingTimeInterval(8))
  }

  @Test func failedCommandsAreNotRespondingRightAway() {
    let state = pendingOn()
    #expect(
      state.changeStatus(failed: true, now: commandedAt) == .notResponding(wanted: true))
    // A failure for another value doesn't apply to this command.
    #expect(state.changeStatus(failed: false, now: commandedAt) == .changing(to: true))
  }
}

struct EntityStateTests {
  private func entity(_ json: String) throws -> Entity {
    try JSONDecoder.kernel.decode(Entity.self, from: Data(json.utf8))
  }

  @Test func pendingCommandsCarryTheirLeaseTime() throws {
    let entity = try entity(
      """
      {
        "id": "living_room.grow_light", "name": "Grow Light", "room": "living_room",
        "tags": [], "declared_traits": ["switchable"], "observed": {},
        "active_leases": [{
          "id": "l1", "entity_id": "living_room.grow_light", "trait_kind": "switchable",
          "owner": "automation:grow_lights", "priority": "automation",
          "desired": {"kind": "switchable", "on": true}, "reason": "solar noon window",
          "acquired_at": "2026-12-08T18:00:00Z"
        }],
        "matter_expose": false, "automation_wants": {}
      }
      """)
    let power = entity.power
    #expect(power.reported == nil)
    #expect(power.pending == true)
    #expect(power.commandedAt == ISO8601DateFormatter().date(from: "2026-12-08T18:00:00Z"))
  }

  @Test func numberSettingsComeFromTraitMeta() throws {
    let entity = try entity(
      """
      {
        "id": "living_room.hours", "name": "Grow Light Hours", "room": "living_room",
        "tags": [], "declared_traits": ["number"],
        "observed": {"number": {
          "value": {"kind": "number", "value": 5}, "quality": "ok",
          "last_reported": "2026-12-08T18:00:00Z", "last_changed": "2026-12-08T18:00:00Z",
          "source_driver": "virtual"
        }},
        "active_leases": [], "matter_expose": false, "automation_wants": {},
        "trait_meta": {"number": {"default": 5, "min": 0, "max": 16, "step": 0.5, "unit": "h"}}
      }
      """)
    #expect(entity.isControllable)
    #expect(entity.number.current == 5)
    #expect(entity.numberSettings == NumberSettings(range: 0...16, step: 0.5, unit: "h"))
  }

  @Test func numberSettingsFallBackFromUnusableLimits() {
    let settings = NumberSettings(.init(min: 10, max: 10, step: -1, unit: " "))
    #expect(settings == NumberSettings(range: 0...100, step: 1))
  }

  @Test func snapsToSteps() {
    let settings = NumberSettings(range: 0...16, step: 0.5)
    #expect(settings.snap(5.3) == 5.5)
    #expect(settings.snap(5.2) == 5)
    #expect(settings.snap(-3) == 0)
    #expect(settings.snap(20) == 16)
  }

  @Test func commandFailuresDecodeFromMutationResponses() throws {
    let response = try JSONDecoder.kernel.decode(
      Components.Schemas.MutationResponse.self,
      from: Data(
        """
        {
          "events_recorded": 1, "commands_emitted": 1, "trace_id": "t1",
          "command_failures": [
            {"entity_id": "bathroom.towel_warmer", "driver": "tuya", "error": "device offline"}
          ]
        }
        """.utf8))
    #expect(response.commandFailures.error(for: "bathroom.towel_warmer") == "device offline")
    #expect(response.commandFailures.error(for: "bedroom.lamp") == nil)
  }
}
