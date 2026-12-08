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

  @Test func loginURLCarriesRedirectAndChallenge() throws {
    let sso = MobileSSO(
      serverURL: URL(string: "https://home.example")!,
      pkce: PKCE(verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk")
    )
    let components = try #require(URLComponents(url: sso.loginURL, resolvingAgainstBaseURL: false))
    #expect(components.path == "/api/v1/auth/oidc/login")
    #expect(
      components.queryItems == [
        URLQueryItem(name: "redirect_uri", value: "domusd://auth/callback"),
        URLQueryItem(name: "code_challenge", value: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"),
      ])
  }

  @Test func callbackWithoutCodeIsRejected() async {
    let sso = MobileSSO(serverURL: URL(string: "https://home.example")!)
    await #expect(throws: MobileSSO.Failure.self) {
      try await sso.exchange(callbackURL: URL(string: "domusd://auth/callback")!)
    }
  }
}
