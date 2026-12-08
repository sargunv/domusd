import Foundation
import OpenAPIRuntime

/// A trait value as the device reports it, and a newer command it hasn't
/// confirmed yet.
public struct TraitState<Value: Equatable & Sendable>: Equatable, Sendable {
  public var reported: Value?
  public var pending: Value?

  /// What to show: the command on its way, else the device's report.
  public var current: Value? { pending ?? reported }
}

extension Entity {
  public func has(_ trait: TraitKind) -> Bool {
    declaredTraits.contains(trait)
  }

  public func observed(_ trait: TraitKind) -> Components.Schemas.ObservedTrait? {
    observed.additionalProperties[trait.rawValue]
  }

  /// The lease the kernel is enforcing for a trait: the highest priority, then
  /// the most recent.
  public func winningLease(_ trait: TraitKind) -> Lease? {
    activeLeases
      .filter { $0.traitKind == trait }
      .max { a, b in
        (a.priority.rank, a.acquiredAt) < (b.priority.rank, b.acquiredAt)
      }
  }

  /// The winning lease while the device hasn't caught up with it. Once the
  /// device changes after the command and still disagrees, its word stands.
  public func inFlightLease(_ trait: TraitKind) -> Lease? {
    guard let lease = winningLease(trait) else { return nil }
    if let seen = observed(trait), seen.lastChanged > lease.acquiredAt {
      return nil
    }
    return lease
  }

  /// One field of a trait, from the device's report and any command in flight.
  public func state<Value: Equatable & Sendable>(
    _ trait: TraitKind,
    _ field: String,
    as type: Value.Type = Value.self
  ) -> TraitState<Value> {
    let reported = observed(trait)?.value.additionalProperties[field]?.value as? Value
    let commanded = inFlightLease(trait)?.desired.additionalProperties[field]?.value as? Value
    return TraitState(reported: reported, pending: commanded == reported ? nil : commanded)
  }

  public var power: TraitState<Bool> { state(.switchable, "on") }

  /// Brightness in percent, 0–100.
  public var brightness: TraitState<Double> { numericState(.dimmable, "brightness_pct") }

  /// Color temperature in kelvin.
  public var colorTemperature: TraitState<Double> { numericState(.colorTemp, "kelvin") }

  private func numericState(_ trait: TraitKind, _ field: String) -> TraitState<Double> {
    func number(_ container: OpenAPIValueContainer?) -> Double? {
      switch container?.value {
      case let value as Double: value
      case let value as Int: Double(value)
      default: nil
      }
    }
    let reported = number(observed(trait)?.value.additionalProperties[field])
    let commanded = number(inFlightLease(trait)?.desired.additionalProperties[field])
    return TraitState(reported: reported, pending: commanded == reported ? nil : commanded)
  }

  /// Whether the app has a control for this entity.
  public var isControllable: Bool {
    has(.switchable) || has(.dimmable) || has(.colorTemp)
  }
}

extension Components.Schemas.LeasePriority {
  /// Weakest to strongest: a manual change beats the steward and automations.
  var rank: Int {
    switch self {
    case .automation: 0
    case .agent: 1
    case .manual: 2
    }
  }
}

extension Components.Schemas.EntityView: Identifiable {}
extension Components.Schemas.AgentSessionSummary: Identifiable {}
extension Components.Schemas.AgentMessage: Identifiable {}
