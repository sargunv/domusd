import Foundation

/// How a control's latest change is going, for a device's status line.
public enum ChangeStatus<Value: Equatable & Sendable>: Equatable, Sendable {
  /// The device reports what was asked for, or nothing was asked.
  case settled
  /// A change is being sent, or was sent moments ago and the device hasn't
  /// confirmed it yet.
  case changing(to: Value)
  /// The device didn't take a change: its driver couldn't deliver it, or it
  /// still disagrees once the grace period is over.
  case notResponding(wanted: Value)

  /// How long a device may take to confirm a change before it counts as not
  /// responding.
  public static var grace: Duration { .seconds(8) }
}

extension TraitState {
  /// How the latest change to this trait is going.
  ///
  /// - Parameters:
  ///   - sending: The value this app is still sending, if any.
  ///   - sentAt: When this app last finished sending a change, by the local
  ///     clock. The grace period runs from the later of this and
  ///     ``commandedAt``, so a server clock that runs behind can't cut it
  ///     short.
  ///   - failed: A value whose command the driver reported it couldn't
  ///     deliver.
  ///   - now: The current time.
  public func changeStatus(
    sending: Value? = nil,
    sentAt: Date? = nil,
    failed: Value? = nil,
    now: Date = .now
  ) -> ChangeStatus<Value> {
    if let sending {
      return sending == reported ? .settled : .changing(to: sending)
    }
    guard let pending else { return .settled }
    if failed == pending { return .notResponding(wanted: pending) }
    if let deadline = changeDeadline(sentAt: sentAt), now < deadline {
      return .changing(to: pending)
    }
    return .notResponding(wanted: pending)
  }

  /// When an unconfirmed change stops counting as on its way, or `nil` when
  /// there's none.
  public func changeDeadline(sentAt: Date? = nil) -> Date? {
    guard pending != nil else { return nil }
    let since = [commandedAt, sentAt].compactMap(\.self).max()
    return since?.addingTimeInterval(TimeInterval(ChangeStatus<Value>.grace.components.seconds))
  }
}

extension [CommandFailure] {
  /// The first reason a command to `entityID` wasn't delivered.
  public func error(for entityID: String) -> String? {
    first { $0.entityId == entityID }?.error
  }
}
