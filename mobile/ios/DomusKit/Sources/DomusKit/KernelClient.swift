import Foundation
import OpenAPIRuntime
import OpenAPIURLSession

public typealias Health = Components.Schemas.HealthResponse
public typealias Entity = Components.Schemas.EntityView
public typealias EntitiesResponse = Components.Schemas.EntitiesResponse
public typealias Lease = Components.Schemas.Lease
public typealias TraitKind = Components.Schemas.TraitKind
public typealias CommandFailure = Components.Schemas.CommandFailure
public typealias AuthStatus = Components.Schemas.AuthStatusResponse
public typealias Principal = Components.Schemas.AuthPrincipal
public typealias AgentStatus = Components.Schemas.AgentStatusResponse
public typealias AgentSessionSummary = Components.Schemas.AgentSessionSummary
public typealias AgentSession = Components.Schemas.AgentSessionDetail
public typealias AgentMessage = Components.Schemas.AgentMessage
public typealias ActiveAgentRun = Components.Schemas.ActiveAgentRun
public typealias AgentMessagePart = Components.Schemas.AgentMessagePart
public typealias AgentToolCallPart = Components.Schemas.AgentToolCallPart
public typealias AgentStreamEvent = Components.Schemas.AgentStreamEvent
public typealias MobileOidcExchange = Components.Schemas.MobileOidcExchangeResponse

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
  let onUnauthorized: (@Sendable () -> Void)?
  private let client: Client

  /// `onUnauthorized` runs whenever the server answers a request made with
  /// `token` with 401, such as after the key is revoked.
  public init(
    serverURL: URL, token: String?, onUnauthorized: (@Sendable () -> Void)? = nil
  ) {
    self.serverURL = serverURL
    self.token = token
    self.onUnauthorized = onUnauthorized
    self.client = Client(
      serverURL: serverURL,
      configuration: Configuration(dateTranscoder: .rfc3339),
      transport: URLSessionTransport(),
      middlewares: token.map {
        [BearerAuthMiddleware(token: $0, onUnauthorized: onUnauthorized)]
      } ?? []
    )
  }

  // MARK: Server

  /// The server's version and home, which needs no sign-in.
  public func health() async throws -> Health {
    switch try await call({ try await client.kernelApiGetHealth() }) {
    case .ok(let response): try response.body.json
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  // MARK: Auth

  public func authStatus() async throws -> AuthStatus {
    switch try await call({ try await client.kernelApiGetAuthStatus() }) {
    case .ok(let response): try response.body.json
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  /// Trades a mobile SSO code and its PKCE verifier for a user-owned API key.
  public func exchangeMobileOidc(
    code: String, codeVerifier: String, deviceName: String?
  ) async throws -> MobileOidcExchange {
    let body = Components.Schemas.MobileOidcExchangeRequest(
      code: code, codeVerifier: codeVerifier, deviceName: deviceName)
    switch try await call({ try await client.kernelApiExchangeMobileOidc(body: .json(body)) }) {
    case .ok(let response): return try response.body.json
    case .badRequest(let response): throw KernelError(400, try response.body.json)
    case .unauthorized(let response): throw KernelError(401, try response.body.json)
    case .forbidden(let response): throw KernelError(403, try response.body.json)
    case .notFound(let response): throw KernelError(404, try response.body.json)
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  /// Revokes the signed-in user-owned API key.
  public func logout() async throws {
    switch try await call({ try await client.kernelApiLogout() }) {
    case .noContent: return
    case .temporaryRedirect:
      throw KernelError(
        statusCode: 307, message: String(localized: "The server didn't recognize the key."))
    case .badRequest(let response): throw KernelError(400, try response.body.json)
    case .unauthorized(let response): throw KernelError(401, try response.body.json)
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func me() async throws -> Principal {
    switch try await call({ try await client.kernelApiGetAuthMe() }) {
    case .ok(let response): try response.body.json
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  // MARK: Entities

  public func entities() async throws -> EntitiesResponse {
    switch try await call({ try await client.kernelApiListEntities() }) {
    case .ok(let response): try response.body.json
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  /// Asks for a trait to take a value by taking a lease on it, and returns
  /// the commands a driver couldn't deliver. The lease stands either way.
  @discardableResult
  public func acquireLease(
    entityID: String,
    desired: [String: OpenAPIValueContainer],
    reason: String,
    owner: String,
    priority: Components.Schemas.LeasePriority = .manual,
    ttlSeconds: Int64? = nil
  ) async throws -> [CommandFailure] {
    let body = Components.Schemas.AcquireLeaseRequest(
      owner: owner,
      priority: priority,
      desired: .init(additionalProperties: desired),
      reason: reason,
      ttlSeconds: ttlSeconds
    )
    switch try await call({
      try await client.kernelApiAcquireLease(path: .init(id: entityID), body: .json(body))
    }) {
    case .ok(let response): return try response.body.json.commandFailures
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func releaseLease(entityID: String, owner: String) async throws {
    switch try await call({
      try await client.kernelApiReleaseLease(path: .init(id: entityID, owner: owner))
    }) {
    case .ok: return
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  // MARK: Steward

  public func agentStatus() async throws -> AgentStatus {
    switch try await call({ try await client.kernelApiGetAgentStatus() }) {
    case .ok(let response): try response.body.json
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func agentSessions() async throws -> [AgentSessionSummary] {
    switch try await call({ try await client.kernelApiListAgentSessions() }) {
    case .ok(let response): try response.body.json.sessions
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func createAgentSession() async throws -> AgentSession {
    switch try await call({ try await client.kernelApiCreateAgentSession(body: .json(.init())) }) {
    case .ok(let response): try response.body.json
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func agentSession(id: String) async throws -> AgentSession {
    switch try await call({ try await client.kernelApiGetAgentSession(path: .init(id: id)) }) {
    case .ok(let response): try response.body.json
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func deleteAgentSession(id: String) async throws {
    switch try await call({ try await client.kernelApiDeleteAgentSession(path: .init(id: id)) }) {
    case .ok: return
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  /// Sends a message and returns the stored user message; the reply arrives
  /// on ``agentEvents(sessionID:)``.
  public func sendAgentMessage(sessionID: String, content: String) async throws -> AgentMessage {
    let body = Components.Schemas.SendAgentMessageRequest(content: content)
    switch try await call({
      try await client.kernelApiSendAgentMessage(path: .init(id: sessionID), body: .json(body))
    }) {
    case .accepted(let response): return try response.body.json.userMessage
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  public func cancelAgentRun(sessionID: String) async throws {
    switch try await call({ try await client.kernelApiCancelAgentRun(path: .init(id: sessionID)) })
    {
    case .ok: return
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  /// Streams a session's run events from `GET /agent/sessions/{id}/stream`.
  public func agentEvents(sessionID: String) async throws -> some AsyncSequence<
    AgentStreamEvent, any Error
  > {
    switch try await call({
      try await client.kernelApiStreamAgentSession(path: .init(id: sessionID))
    }) {
    case .ok(let response): return AgentStreamEvent.decode(try response.body.textEventStream)
    case .undocumented(let status, let payload): throw await KernelError(status, payload)
    }
  }

  /// Runs a generated-client call, unwrapping the runtime's `ClientError`:
  /// a cancelled request throws `CancellationError`, and anything else throws
  /// the underlying error, such as a `URLError` with the system's message.
  private func call<Output>(_ operation: () async throws -> Output) async throws -> Output {
    do {
      return try await operation()
    } catch let error as ClientError {
      if Task.isCancelled || error.underlyingError is CancellationError
        || (error.underlyingError as? URLError)?.code == .cancelled
      {
        throw CancellationError()
      }
      throw error.underlyingError
    }
  }

  /// The request for `GET /api/v1/ws`, the kernel's change feed.
  public func liveRequest() -> URLRequest {
    var components = URLComponents(url: serverURL, resolvingAgainstBaseURL: false)!
    components.scheme = components.scheme?.lowercased() == "https" ? "wss" : "ws"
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

extension AgentStreamEvent {
  /// Decodes a `text/event-stream` body into events, skipping keep-alives.
  static func decode<Bytes: AsyncSequence & Sendable>(
    _ bytes: Bytes
  ) -> some AsyncSequence<AgentStreamEvent, any Error>
  where Bytes.Element == ArraySlice<UInt8> {
    bytes
      .asDecodedServerSentEventsWithJSONData(of: AgentStreamEvent.self, decoder: .kernel)
      .compactMap(\.data)
  }

  /// Whether the run is over and the kernel will close the stream.
  public var isTerminal: Bool {
    switch self {
    case .runCompleted, .runFailed, .runCancelled: true
    default: false
    }
  }
}

extension KernelError {
  init(_ statusCode: Int, _ error: Components.Schemas.ApiError) {
    self.init(statusCode: statusCode, message: error.error)
  }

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
