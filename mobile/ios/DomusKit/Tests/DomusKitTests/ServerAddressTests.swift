import Foundation
import Testing

@testable import DomusKit

struct ServerAddressTests {
  @Test(arguments: [
    ("localhost:8080", "http://localhost:8080"),
    ("127.0.0.1:8080", "http://127.0.0.1:8080"),
    ("10.1.2.3", "http://10.1.2.3"),
    ("172.20.0.5", "http://172.20.0.5"),
    ("192.168.1.10:8080/", "http://192.168.1.10:8080"),
    ("169.254.1.1", "http://169.254.1.1"),
    ("[::1]:8080", "http://[::1]:8080"),
    ("[fe80::1]", "http://[fe80::1]"),
    ("homeserver.local", "http://homeserver.local"),
    ("nas:8080", "http://nas:8080"),
  ])
  func localHostsDefaultToHTTP(typed: String, expected: String) {
    #expect(ServerAddress.parse(typed)?.absoluteString == expected)
  }

  @Test(arguments: [
    ("home.example.com", "https://home.example.com"),
    ("localhost.example.com", "https://localhost.example.com"),
    ("local.example.com", "https://local.example.com"),
    ("1password.com", "https://1password.com"),
    ("172.32.0.1", "https://172.32.0.1"),
    ("8.8.8.8", "https://8.8.8.8"),
    ("[2001:db8::1]", "https://[2001:db8::1]"),
  ])
  func otherHostsDefaultToHTTPS(typed: String, expected: String) {
    #expect(ServerAddress.parse(typed)?.absoluteString == expected)
  }

  @Test func explicitSchemeIsKeptAndLowercased() {
    #expect(
      ServerAddress.parse("HTTP://home.example.com")?.absoluteString == "http://home.example.com")
    #expect(ServerAddress.parse("https://nas")?.absoluteString == "https://nas")
  }

  @Test(arguments: ["", "  ", "ftp://home.example.com", "http://", "https:///path"])
  func rejectsUnusableAddresses(typed: String) {
    #expect(ServerAddress.parse(typed) == nil)
  }
}
