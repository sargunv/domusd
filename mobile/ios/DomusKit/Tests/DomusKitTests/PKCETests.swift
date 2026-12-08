import Foundation
import Testing

@testable import DomusKit

struct PKCETests {
  @Test func challengeMatchesRFC7636AppendixB() {
    let pkce = PKCE(verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk")
    #expect(pkce.challenge == "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM")
  }

  @Test func freshVerifierIsUnpaddedBase64URLOfThirtyTwoBytes() {
    let pkce = PKCE()
    #expect(pkce.verifier.count == 43)
    #expect(pkce.verifier.allSatisfy { $0.isLetter || $0.isNumber || $0 == "-" || $0 == "_" })
    #expect(PKCE().verifier != pkce.verifier)
  }

  private let pkce = PKCE(verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk")

  @Test func authorizationURLStartsFromTheServersLoginURL() throws {
    // The public origin from `login_url`, not the LAN address the user typed.
    let sso = MobileSSO(
      loginURL: URL(string: "https://home.example/api/v1/auth/oidc/login")!, pkce: pkce)
    let components = try #require(
      URLComponents(url: sso.authorizationURL, resolvingAgainstBaseURL: false))
    #expect(components.scheme == "https")
    #expect(components.host == "home.example")
    #expect(components.path == "/api/v1/auth/oidc/login")
    #expect(
      components.queryItems == [
        URLQueryItem(name: "redirect_uri", value: "domusd://auth/callback"),
        URLQueryItem(name: "code_challenge", value: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"),
      ])
  }

  @Test func authorizationURLKeepsAnExistingQuery() throws {
    let sso = MobileSSO(
      loginURL: URL(string: "https://home.example/domusd/api/v1/auth/oidc/login?x=1")!, pkce: pkce)
    let components = try #require(
      URLComponents(url: sso.authorizationURL, resolvingAgainstBaseURL: false))
    #expect(components.path == "/domusd/api/v1/auth/oidc/login")
    #expect(components.queryItems?.map(\.name) == ["x", "redirect_uri", "code_challenge"])
  }

  @Test func callbackWithoutCodeIsRejected() async {
    let sso = MobileSSO(loginURL: URL(string: "https://home.example/api/v1/auth/oidc/login")!)
    let client = KernelClient(serverURL: URL(string: "https://home.example")!, token: nil)
    await #expect(throws: MobileSSO.Failure.missingCode) {
      try await sso.exchange(callbackURL: URL(string: "domusd://auth/callback")!, client: client)
    }
  }

  @Test func callbackErrorIsReported() async {
    let sso = MobileSSO(loginURL: URL(string: "https://home.example/api/v1/auth/oidc/login")!)
    let client = KernelClient(serverURL: URL(string: "https://home.example")!, token: nil)
    await #expect(throws: MobileSSO.Failure.rejected("access_denied")) {
      try await sso.exchange(
        callbackURL: URL(string: "domusd://auth/callback?error=access_denied")!, client: client)
    }
  }
}
