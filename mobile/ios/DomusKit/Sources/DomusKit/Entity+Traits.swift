import Foundation
import OpenAPIRuntime

/// A trait value as the device reports it, and a newer command it hasn't
/// confirmed yet.
public struct TraitState<Value: Equatable & Sendable>: Equatable, Sendable {
  public var reported: Value?
  public var pending: Value?
  /// When the command in ``pending`` was issued, by the server's clock.
  public var commandedAt: Date?

  public init(reported: Value? = nil, pending: Value? = nil, commandedAt: Date? = nil) {
    self.reported = reported
    self.pending = pending
    self.commandedAt = commandedAt
  }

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
    let lease = inFlightLease(trait)
    let commanded = lease?.desired.additionalProperties[field]?.value as? Value
    return TraitState(reported: reported, commanded: commanded, lease: lease)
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
    let lease = inFlightLease(trait)
    let commanded = number(lease?.desired.additionalProperties[field])
    return TraitState(reported: reported, commanded: commanded, lease: lease)
  }

  /// The value of a `number` entity, such as a setting automations read.
  public var number: TraitState<Double> { numericState(.number, "value") }

  /// The limits and unit of a `number` entity, from its declared metadata.
  public var numberSettings: NumberSettings {
    NumberSettings(traitMeta?.additionalProperties[TraitKind.number.rawValue])
  }

  /// Whether the app has a control for this entity.
  public var isControllable: Bool {
    has(.switchable) || has(.dimmable) || has(.colorTemp) || has(.number)
  }
}

extension TraitState {
  fileprivate init(reported: Value?, commanded: Value?, lease: Lease?) {
    let pending = commanded == reported ? nil : commanded
    self.init(
      reported: reported, pending: pending, commandedAt: pending == nil ? nil : lease?.acquiredAt)
  }
}

/// The range, step, and unit for a `number` entity's control.
public struct NumberSettings: Equatable, Sendable {
  public var range: ClosedRange<Double>
  public var step: Double
  /// A unit symbol such as `h`, when the entity declares one.
  public var unit: String?

  /// Settings from a trait's metadata, falling back to 0–100 in steps of 1
  /// for limits that can't make a control.
  public init(_ meta: Components.Schemas.TraitMeta?) {
    let lower = meta?.min ?? 0
    let upper = meta?.max ?? 100
    range = lower.isFinite && upper.isFinite && lower < upper ? lower...upper : 0...100
    let step = meta?.step ?? 1
    self.step = step.isFinite && step > 0 && step <= range.upperBound - range.lowerBound ? step : 1
    let unit = meta?.unit?.trimmingCharacters(in: .whitespaces)
    self.unit = unit?.isEmpty == false ? unit : nil
  }

  public init(range: ClosedRange<Double>, step: Double, unit: String? = nil) {
    self.range = range
    self.step = step
    self.unit = unit
  }

  /// `value` rounded to a step from the bottom of the range, and kept in it.
  public func snap(_ value: Double) -> Double {
    let steps = ((value - range.lowerBound) / step).rounded()
    return min(max(range.lowerBound + steps * step, range.lowerBound), range.upperBound)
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
