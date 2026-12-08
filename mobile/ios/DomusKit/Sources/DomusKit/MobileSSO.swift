import Foundation

/// The kernel's mobile single sign-on handshake.
///
/// 1. The app opens ``loginURL`` in a web authentication session.
/// 2. After the identity provider, the kernel redirects to
///    `domusd://auth/callback?code=<one-time code>`.
/// 3. The app trades the code and its PKCE verifier for a bearer token with
///    ``exchange(callbackURL:)``.
///
/// These endpoints aren't in the OpenAPI document yet, so this file talks to
/// them directly. Move it onto the generated client once they are.
public struct MobileSSO: Sendable {
  public static let callbackScheme = "domusd"
  public static let redirectURI = "domusd://auth/callback"

  public let serverURL: URL
  public let pkce: PKCE

  public init(serverURL: URL, pkce: PKCE = PKCE()) {
    self.serverURL = serverURL
    self.pkce = pkce
  }

  /// `GET /api/v1/auth/oidc/login` with the app's redirect and PKCE challenge.
  public var loginURL: URL {
    serverURL
      .appending(path: "api/v1/auth/oidc/login")
      .appending(queryItems: [
        URLQueryItem(name: "redirect_uri", value: Self.redirectURI),
        URLQueryItem(name: "code_challenge", value: pkce.challenge),
      ])
  }

  public struct Result: Sendable {
    public var token: String
  }

  public enum Failure: LocalizedError {
    case missingCode
    case rejected(String)

    public var errorDescription: String? {
      switch self {
      case .missingCode: String(localized: "The server didn't return a sign-in code.")
      case .rejected(let reason): reason
      }
    }
  }

  /// Reads the one-time code from the callback and trades it for a token at
  /// `POST /api/v1/auth/oidc/mobile/exchange`.
  public func exchange(callbackURL: URL, deviceName: String? = nil) async throws -> Result {
    let query = URLComponents(url: callbackURL, resolvingAgainstBaseURL: false)?.queryItems ?? []
    if let error = query.first(where: { $0.name == "error" })?.value {
      throw Failure.rejected(error)
    }
    guard let code = query.first(where: { $0.name == "code" })?.value, !code.isEmpty else {
      throw Failure.missingCode
    }

    struct ExchangeRequest: Encodable {
      var code: String
      var codeVerifier: String
      var deviceName: String?
    }
    struct ExchangeResponse: Decodable {
      var token: String
    }

    var request = URLRequest(url: serverURL.appending(path: "api/v1/auth/oidc/mobile/exchange"))
    request.httpMethod = "POST"
    request.setValue("application/json", forHTTPHeaderField: "Content-Type")
    let encoder = JSONEncoder()
    encoder.keyEncodingStrategy = .convertToSnakeCase
    request.httpBody = try encoder.encode(
      ExchangeRequest(code: code, codeVerifier: pkce.verifier, deviceName: deviceName)
    )
    let (data, response) = try await URLSession.shared.data(for: request)
    let status = (response as? HTTPURLResponse)?.statusCode ?? 0
    guard (200..<300).contains(status) else {
      struct Reason: Decodable { var error: String }
      let reason = try? JSONDecoder().decode(Reason.self, from: data).error
      throw Failure.rejected(reason ?? String(localized: "Sign-in failed (HTTP \(status))."))
    }
    return Result(token: try JSONDecoder().decode(ExchangeResponse.self, from: data).token)
  }
}
