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
    case .thinkingDelta(let text):
      if case .reasoning(let existing) = parts.last {
        parts[parts.count - 1] = .reasoning(existing + text)
      } else {
        parts.append(.reasoning(text))
      }
    case .textDelta(let text):
      if case .text(let existing) = parts.last {
        parts[parts.count - 1] = .text(existing + text)
      } else {
        parts.append(.text(text))
      }
    case .toolCallStarted(let id, let tool):
      let call = AgentMessagePart.ToolCall(id: id, tool: tool, status: .running)
      if let index = toolCallIndex(id) {
        parts[index] = .toolCall(call)
      } else {
        parts.append(.toolCall(call))
      }
    case .toolCallFinished(let id, let tool, let ok, let result):
      if let index = toolCallIndex(id), case .toolCall(var call) = parts[index] {
        call.status = ok ? .ok : .error
        call.result = result
        parts[index] = .toolCall(call)
      } else {
        parts.append(
          .toolCall(.init(id: id, tool: tool, status: ok ? .ok : .error, result: result)))
      }
    case .snapshot, .runStarted, .runCompleted, .runFailed, .runCancelled, .unknown:
      break
    }
  }

  private func toolCallIndex(_ id: String) -> Int? {
    parts.firstIndex {
      if case .toolCall(let call) = $0 { call.id == id } else { false }
    }
  }
}
