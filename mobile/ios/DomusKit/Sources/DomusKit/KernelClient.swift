import Foundation
import HTTPTypes
import OpenAPIRuntime
import OpenAPIURLSession

public typealias Entity = Components.Schemas.EntityView
public typealias EntitiesResponse = Components.Schemas.EntitiesResponse
public typealias Lease = Components.Schemas.Lease
public typealias TraitKind = Components.Schemas.TraitKind
public typealias AuthStatus = Components.Schemas.AuthStatusResponse
public typealias Principal = Components.Schemas.AuthPrincipal
public typealias AgentStatus = Components.Schemas.AgentStatusResponse
public typealias AgentSessionSummary = Components.Schemas.AgentSessionSummary
public typealias AgentSession = Components.Schemas.AgentSessionDetail
public typealias AgentMessage = Components.Schemas.AgentMessage
public typealias ActiveAgentRun = Components.Schemas.ActiveAgentRun

/// A request the kernel refused, with its reason.
public struct KernelError: LocalizedError, Sendable {
  public var statusCode: Int
  public var message: String

  public var errorDescription: String? { message }
}

/// The kernel API as the app uses it, on top of the generated `Client`.
///
/// Calls return the response body or throw a ``KernelError`` carrying the
/// kernel's `{"error": "..."}` reason.
public struct KernelClient: Sendable {
  public let serverURL: URL
  private let token: String?
  private let client: Client
  private let transport: URLSessionTransport

  public init(serverURL: URL, token: String?) {
    self.serverURL = serverURL
    self.token = token
    let transport = URLSessionTransport()
    self.transport = transport
    self.client = Client(
      serverURL: serverURL,
      configuration: Configuration(dateTranscoder: .rfc3339),
      transport: transport,
      middlewares: token.map { [BearerAuthMiddleware(token: $0)] } ?? []
    )
  }

  // MARK: Auth

  public func authStatus() async throws -> AuthStatus {
    switch try await client.kernelApiGetAuthStatus() {
    case .ok(let response): try response.body.json
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func me() async throws -> Principal {
    switch try await client.kernelApiGetAuthMe() {
    case .ok(let response): try response.body.json
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  // MARK: Entities

  public func entities() async throws -> EntitiesResponse {
    switch try await client.kernelApiListEntities() {
    case .ok(let response): try response.body.json
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  /// Asks for a trait to take a value by taking a lease on it.
  public func acquireLease(
    entityID: String,
    desired: [String: OpenAPIValueContainer],
    reason: String,
    owner: String,
    priority: Components.Schemas.LeasePriority = .manual,
    ttlSeconds: Int64? = nil
  ) async throws {
    let body = Components.Schemas.AcquireLeaseRequest(
      owner: owner,
      priority: priority,
      desired: .init(additionalProperties: desired),
      reason: reason,
      ttlSeconds: ttlSeconds
    )
    switch try await client.kernelApiAcquireLease(path: .init(id: entityID), body: .json(body)) {
    case .ok: return
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func releaseLease(entityID: String, owner: String) async throws {
    switch try await client.kernelApiReleaseLease(path: .init(id: entityID, owner: owner)) {
    case .ok: return
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  // MARK: Steward

  public func agentStatus() async throws -> AgentStatus {
    switch try await client.kernelApiGetAgentStatus() {
    case .ok(let response): try response.body.json
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func agentSessions() async throws -> [AgentSessionSummary] {
    switch try await client.kernelApiListAgentSessions() {
    case .ok(let response): try response.body.json.sessions
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func createAgentSession() async throws -> AgentSession {
    switch try await client.kernelApiCreateAgentSession(body: .json(.init())) {
    case .ok(let response): try response.body.json
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func agentSession(id: String) async throws -> AgentSession {
    switch try await client.kernelApiGetAgentSession(path: .init(id: id)) {
    case .ok(let response): try response.body.json
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func deleteAgentSession(id: String) async throws {
    switch try await client.kernelApiDeleteAgentSession(path: .init(id: id)) {
    case .ok: return
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  /// Sends a message and returns the stored user message; the reply arrives
  /// on ``agentEvents(sessionID:)``.
  public func sendAgentMessage(sessionID: String, content: String) async throws -> AgentMessage {
    let body = Components.Schemas.SendAgentMessageRequest(content: content)
    switch try await client.kernelApiSendAgentMessage(path: .init(id: sessionID), body: .json(body))
    {
    case .accepted(let response): return try response.body.json.userMessage
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func cancelAgentRun(sessionID: String) async throws {
    switch try await client.kernelApiCancelAgentRun(path: .init(id: sessionID)) {
    case .ok: return
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  /// Streams a session's run events from `GET /agent/sessions/{id}/stream`.
  ///
  /// The stream isn't in the OpenAPI document yet, so this sends the request
  /// through the same transport and decodes it with the runtime's SSE support.
  /// Once the spec declares the stream, swap this for the generated operation.
  public func agentEvents(sessionID: String) async throws -> some AsyncSequence<
    AgentStreamEvent, any Error
  > {
    var request = HTTPRequest(
      method: .get,
      scheme: nil,
      authority: nil,
      path: "/api/v1/agent/sessions/\(sessionID.urlPathEncoded)/stream"
    )
    request.headerFields[.accept] = "text/event-stream"
    if let token {
      request.headerFields[.authorization] = "Bearer \(token)"
    }
    let (response, body) = try await transport.send(
      request,
      body: nil,
      baseURL: serverURL,
      operationID: "streamAgentSession"
    )
    guard response.status == .ok, let body else {
      throw await KernelError(response.status.code, body)
    }
    return AgentStreamEvent.decode(body)
  }

  /// The request for `GET /api/v1/ws`, the kernel's change feed.
  public func liveRequest() -> URLRequest {
    var components = URLComponents(url: serverURL, resolvingAgainstBaseURL: false)!
    components.scheme = components.scheme == "https" ? "wss" : "ws"
    components.path =
      (components.path.hasSuffix("/") ? String(components.path.dropLast()) : components.path)
      + "/api/v1/ws"
    var request = URLRequest(url: components.url!)
    if let token {
      request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
    }
    return request
  }
}

extension KernelError {
  init(_ statusCode: Int, _ payload: UndocumentedPayload) async {
    await self.init(statusCode, payload.body)
  }

  init(_ statusCode: Int, _ body: HTTPBody?) async {
    struct Reason: Decodable { var error: String }
    var reason: String?
    if let body, let data = try? await Data(collecting: body, upTo: 64 * 1024) {
      reason = try? JSONDecoder().decode(Reason.self, from: data).error
    }
    self.init(
      statusCode: statusCode,
      message: reason ?? String(localized: "The server responded with HTTP \(statusCode).")
    )
  }
}

extension String {
  var urlPathEncoded: String {
    addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(["/"])) ?? self
  }
}
