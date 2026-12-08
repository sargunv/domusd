import Foundation
import OpenAPIRuntime

/// One event from `GET /api/v1/agent/sessions/{id}/stream`.
///
/// Hand-typed from the kernel's `AgentStreamEvent` until the OpenAPI document
/// declares the stream; mirrors `web/src/lib/agent-stream.ts`.
public enum AgentStreamEvent: Decodable, Hashable, Sendable {
  /// The session's state when the stream opened (or after it lagged).
  case snapshot(running: Bool, activeRun: ActiveAgentRun?, lastError: String?)
  case runStarted
  case thinkingDelta(String)
  case toolCallStarted(id: String, tool: String)
  case toolCallFinished(id: String, tool: String, ok: Bool, result: String)
  case textDelta(String)
  case runCompleted(AgentMessage)
  case runFailed(String)
  case runCancelled
  /// An event kind this build doesn't know about yet.
  case unknown(String)

  /// Whether the run is over and the kernel will close the stream.
  public var isTerminal: Bool {
    switch self {
    case .runCompleted, .runFailed, .runCancelled: true
    default: false
    }
  }

  private enum CodingKeys: String, CodingKey {
    case type, running
    case activeRun = "active_run"
    case lastError = "last_error"
    case text, id, tool, ok, result, message, error
  }

  public init(from decoder: any Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    let type = try container.decode(String.self, forKey: .type)
    switch type {
    case "snapshot":
      self = .snapshot(
        running: try container.decode(Bool.self, forKey: .running),
        activeRun: try container.decodeIfPresent(ActiveAgentRun.self, forKey: .activeRun),
        lastError: try container.decodeIfPresent(String.self, forKey: .lastError)
      )
    case "run_started":
      self = .runStarted
    case "thinking_delta":
      self = .thinkingDelta(try container.decode(String.self, forKey: .text))
    case "tool_call_started":
      self = .toolCallStarted(
        id: try container.decode(String.self, forKey: .id),
        tool: try container.decode(String.self, forKey: .tool)
      )
    case "tool_call_finished":
      self = .toolCallFinished(
        id: try container.decode(String.self, forKey: .id),
        tool: try container.decode(String.self, forKey: .tool),
        ok: try container.decode(Bool.self, forKey: .ok),
        result: try container.decode(String.self, forKey: .result)
      )
    case "text_delta":
      self = .textDelta(try container.decode(String.self, forKey: .text))
    case "run_completed":
      self = .runCompleted(try container.decode(AgentMessage.self, forKey: .message))
    case "run_failed":
      self = .runFailed(try container.decode(String.self, forKey: .error))
    case "run_cancelled":
      self = .runCancelled
    default:
      self = .unknown(type)
    }
  }

  /// Decodes a `text/event-stream` body into events, skipping keep-alives.
  public static func decode<Bytes: AsyncSequence & Sendable>(
    _ bytes: Bytes
  ) -> some AsyncSequence<AgentStreamEvent, any Error>
  where Bytes.Element == ArraySlice<UInt8> {
    bytes
      .asDecodedServerSentEventsWithJSONData(of: AgentStreamEvent.self, decoder: .kernel)
      .compactMap(\.data)
  }
}
