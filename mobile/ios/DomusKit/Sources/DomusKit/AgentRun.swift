import Foundation

/// A steward reply in progress, folded from stream events into ordered parts.
public struct AgentRun: Equatable, Sendable {
  public var parts: [AgentMessagePart]

  public init(parts: [AgentMessagePart] = []) {
    self.parts = parts
  }

  public init(_ active: ActiveAgentRun) {
    self.init(parts: active.parts)
  }

  /// Folds one incremental event into the run. Lifecycle events
  /// (snapshot, completion, failure) are the caller's to handle.
  public mutating func apply(_ event: AgentStreamEvent) {
    switch event {
    case .thinkingDelta(let delta):
      if case .reasoning(var part) = parts.last {
        part.text += delta.text
        parts[parts.count - 1] = .reasoning(part)
      } else {
        parts.append(.reasoning(.init(_type: .reasoning, text: delta.text)))
      }
    case .textDelta(let delta):
      if case .text(var part) = parts.last {
        part.text += delta.text
        parts[parts.count - 1] = .text(part)
      } else {
        parts.append(.text(.init(_type: .text, text: delta.text)))
      }
    case .toolCallStarted(let started):
      let call = AgentToolCallPart(
        _type: .toolCall, id: started.id, tool: started.tool,
        arguments: .init(additionalProperties: started.arguments.additionalProperties),
        status: .running)
      if let index = toolCallIndex(started.id) {
        parts[index] = .toolCall(call)
      } else {
        parts.append(.toolCall(call))
      }
    case .toolCallFinished(let finished):
      let status: Components.Schemas.ActiveToolStatus = finished.ok ? .ok : .error
      if let index = toolCallIndex(finished.id), case .toolCall(var call) = parts[index] {
        call.status = status
        call.result = finished.result
        parts[index] = .toolCall(call)
      } else {
        parts.append(
          .toolCall(
            .init(
              _type: .toolCall, id: finished.id, tool: finished.tool, arguments: .init(),
              status: status, result: finished.result)))
      }
    case .snapshot, .runStarted, .runCompleted, .runFailed, .runCancelled:
      break
    }
  }

  private func toolCallIndex(_ id: String) -> Int? {
    parts.firstIndex {
      if case .toolCall(let call) = $0 { call.id == id } else { false }
    }
  }
}
