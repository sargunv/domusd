import Foundation
import HTTPTypes
import OpenAPIRuntime

/// Adds `Authorization: Bearer <token>` to every request the generated client
/// sends, and calls `onUnauthorized` when the server answers 401.
public struct BearerAuthMiddleware: ClientMiddleware {
  private let token: String
  private let onUnauthorized: (@Sendable () -> Void)?

  public init(token: String, onUnauthorized: (@Sendable () -> Void)? = nil) {
    self.token = token
    self.onUnauthorized = onUnauthorized
  }

  public func intercept(
    _ request: HTTPRequest,
    body: HTTPBody?,
    baseURL: URL,
    operationID: String,
    next: @Sendable (HTTPRequest, HTTPBody?, URL) async throws -> (HTTPResponse, HTTPBody?)
  ) async throws -> (HTTPResponse, HTTPBody?) {
    var request = request
    request.headerFields[.authorization] = "Bearer \(token)"
    let (response, responseBody) = try await next(request, body, baseURL)
    if response.status == .unauthorized { onUnauthorized?() }
    return (response, responseBody)
  }
}
