import CryptoKit
import Foundation

/// A PKCE verifier and its S256 challenge (RFC 7636).
public struct PKCE: Sendable, Equatable {
  public let verifier: String
  public let challenge: String

  /// Creates a pair from a fresh 32-byte random verifier.
  public init() {
    var generator = SystemRandomNumberGenerator()
    let bytes = (0..<32).map { _ in UInt8.random(in: .min ... .max, using: &generator) }
    self.init(verifier: Data(bytes).base64URLEncodedString())
  }

  public init(verifier: String) {
    self.verifier = verifier
    self.challenge = Data(SHA256.hash(data: Data(verifier.utf8))).base64URLEncodedString()
  }
}

extension Data {
  /// Base64url without padding (RFC 4648 §5), as PKCE requires.
  func base64URLEncodedString() -> String {
    base64EncodedString()
      .replacing("+", with: "-")
      .replacing("/", with: "_")
      .replacing("=", with: "")
  }
}
