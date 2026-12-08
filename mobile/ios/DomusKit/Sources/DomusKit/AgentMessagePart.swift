import Foundation
import OpenAPIRuntime

/// One ordered part of a steward reply.
///
/// Stands in for the generated `Components.Schemas.AgentMessagePart` (see the
/// `typeOverrides` in `openapi-generator-config.yaml`).
public enum AgentMessagePart: Codable, Hashable, Sendable {
  case reasoning(String)
  case toolCall(ToolCall)
  case text(String)
  /// A part kind this build doesn't know about yet.
  case unknown(String)

  public struct ToolCall: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var tool: String
    public var arguments: OpenAPIObjectContainer
    public var status: Components.Schemas.ActiveToolStatus
    public var result: String?

    public init(
      id: String,
      tool: String,
      arguments: OpenAPIObjectContainer = .init(),
      status: Components.Schemas.ActiveToolStatus,
      result: String? = nil
    ) {
      self.id = id
      self.tool = tool
      self.arguments = arguments
      self.status = status
      self.result = result
    }
  }

  private enum CodingKeys: String, CodingKey {
    case type, text
  }

  public init(from decoder: any Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    let type = try container.decode(String.self, forKey: .type)
    switch type {
    case "reasoning": self = .reasoning(try container.decode(String.self, forKey: .text))
    case "text": self = .text(try container.decode(String.self, forKey: .text))
    case "tool_call": self = .toolCall(try ToolCall(from: decoder))
    default: self = .unknown(type)
    }
  }

  public func encode(to encoder: any Encoder) throws {
    var container = encoder.container(keyedBy: CodingKeys.self)
    switch self {
    case .reasoning(let text):
      try container.encode("reasoning", forKey: .type)
      try container.encode(text, forKey: .text)
    case .text(let text):
      try container.encode("text", forKey: .type)
      try container.encode(text, forKey: .text)
    case .toolCall(let call):
      try container.encode("tool_call", forKey: .type)
      try call.encode(to: encoder)
    case .unknown(let type):
      try container.encode(type, forKey: .type)
    }
  }
}
