import Foundation

/// The kernel's mobile single sign-on handshake.
///
/// 1. The app opens ``authorizationURL`` in a web authentication session.
/// 2. After the identity provider, the kernel redirects to
///    `domusd://auth/callback?code=<one-time code>`.
/// 3. The app trades the code and its PKCE verifier for a bearer token with
///    ``exchange(callbackURL:client:deviceName:)``.
public struct MobileSSO: Sendable {
  public static let callbackScheme = "domusd"
  public static let redirectURI = "domusd://auth/callback"

  /// The absolute `login_url` from `GET /api/v1/auth/status`. It's on the
  /// server's public origin, which may differ from the address the user typed;
  /// the login has to start there for its cookie to reach the IdP callback.
  public let loginURL: URL
  public let pkce: PKCE

  public init(loginURL: URL, pkce: PKCE = PKCE()) {
    self.loginURL = loginURL
    self.pkce = pkce
  }

  /// ``loginURL`` with the app's redirect and PKCE challenge.
  public var authorizationURL: URL {
    loginURL.appending(queryItems: [
      URLQueryItem(name: "redirect_uri", value: Self.redirectURI),
      URLQueryItem(name: "code_challenge", value: pkce.challenge),
    ])
  }

  public enum Failure: LocalizedError, Equatable {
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
  public func exchange(
    callbackURL: URL, client: KernelClient, deviceName: String? = nil
  ) async throws -> MobileOidcExchange {
    let query = URLComponents(url: callbackURL, resolvingAgainstBaseURL: false)?.queryItems ?? []
    if let error = query.first(where: { $0.name == "error" })?.value {
      throw Failure.rejected(error)
    }
    guard let code = query.first(where: { $0.name == "code" })?.value, !code.isEmpty else {
      throw Failure.missingCode
    }
    return try await client.exchangeMobileOidc(
      code: code, codeVerifier: pkce.verifier, deviceName: deviceName)
  }
}
