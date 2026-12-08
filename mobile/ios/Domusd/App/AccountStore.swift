import DomusKit
import Foundation
import Observation

/// The server the app talks to and the credential it signs in with.
///
/// The server address lives in user defaults and the bearer token in the
/// Keychain, keyed by the address.
@Observable
final class AccountStore {
  enum Phase {
    case restoring
    case signedOut
    case signedIn(Session)
  }

  struct Session {
    let client: KernelClient
    /// Who the token signs in as, once the server has said.
    var principal: Principal?
  }

  private(set) var phase: Phase = .restoring

  /// The last server signed in to, to prefill the sign-in form.
  private(set) var lastServerURL: URL?

  @ObservationIgnored private let keychain = Keychain(service: "dev.sargunv.domusd")
  @ObservationIgnored private let defaults = UserDefaults.standard
  private static let serverURLKey = "serverURL"

  init() {
    lastServerURL = defaults.url(forKey: Self.serverURLKey)
  }

  var session: Session? {
    if case .signedIn(let session) = phase { session } else { nil }
  }

  /// Signs back in with the saved token, if there is one.
  func restore() async {
    guard case .restoring = phase else { return }
    guard let serverURL = lastServerURL,
      let token = keychain.read(account: serverURL.absoluteString)
    else {
      phase = .signedOut
      return
    }
    let client = KernelClient(serverURL: serverURL, token: token)
    phase = .signedIn(Session(client: client))
    do {
      let principal = try await client.me()
      phase = .signedIn(Session(client: client, principal: principal))
    } catch let error as KernelError where error.statusCode == 401 {
      forget()
    } catch {
      // Offline or unreachable: stay signed in and let each screen retry.
    }
  }

  /// Checks the token against the server, then keeps it.
  func signIn(serverURL: URL, token: String) async throws {
    let client = KernelClient(serverURL: serverURL, token: token)
    let principal = try await client.me()
    try keychain.save(token, account: serverURL.absoluteString)
    defaults.set(serverURL, forKey: Self.serverURLKey)
    lastServerURL = serverURL
    phase = .signedIn(Session(client: client, principal: principal))
  }

  /// Revokes the key on the server, then forgets it. Revoking is best effort:
  /// the app signs out locally even offline, or with an administrator's key
  /// the server won't revoke this way.
  func signOut() async {
    try? await session?.client.logout()
    forget()
  }

  private func forget() {
    if let serverURL = session?.client.serverURL ?? lastServerURL {
      keychain.delete(account: serverURL.absoluteString)
    }
    phase = .signedOut
  }
}
