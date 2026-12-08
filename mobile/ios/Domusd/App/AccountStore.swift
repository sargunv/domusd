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
    /// Tells this sign-in apart from a later one to the same server.
    let id = UUID()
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
  /// Set while signed in, so a launch signs back in. Kept apart from
  /// `serverURLKey`, which outlives signing out.
  private static let signedInURLKey = "signedInServerURL"

  init() {
    lastServerURL = defaults.url(forKey: Self.serverURLKey)
  }

  var session: Session? {
    if case .signedIn(let session) = phase { session } else { nil }
  }

  /// Signs back in with the saved token, if there is one.
  func restore() async {
    guard case .restoring = phase else { return }
    guard let serverURL = defaults.url(forKey: Self.signedInURLKey),
      let token = try? keychain.read(account: serverURL.absoluteString)
    else {
      phase = .signedOut
      return
    }
    phase = .signedIn(Session(client: KernelClient(serverURL: serverURL, token: token)))
    await loadPrincipal()
  }

  /// Asks the server who the token signs in as, if it hasn't said yet, and
  /// signs out if it no longer accepts the token. Offline, it stays signed
  /// in and a later call retries.
  func loadPrincipal() async {
    guard let session, session.principal == nil else { return }
    do {
      let principal = try await session.client.me()
      guard self.session?.id == session.id else { return }
      var updated = session
      updated.principal = principal
      phase = .signedIn(updated)
    } catch let error as KernelError where error.statusCode == 401 {
      guard self.session?.id == session.id else { return }
      defaults.removeObject(forKey: Self.signedInURLKey)
      try? keychain.delete(account: session.client.serverURL.absoluteString)
      phase = .signedOut
    } catch {}
  }

  /// Checks the token against the server, then keeps it.
  func signIn(serverURL: URL, token: String) async throws {
    let client = KernelClient(serverURL: serverURL, token: token)
    let principal = try await client.me()
    try keep(client: client, token: token, principal: principal)
  }

  /// Keeps the token and principal from a mobile SSO exchange, which the
  /// server has just issued, so there's nothing to check.
  func signIn(serverURL: URL, exchange: MobileOidcExchange) throws {
    let client = KernelClient(serverURL: serverURL, token: exchange.token)
    try keep(client: client, token: exchange.token, principal: exchange.user)
  }

  private func keep(client: KernelClient, token: String, principal: Principal) throws {
    // The user may have backed out while the server answered.
    try Task.checkCancellation()
    let serverURL = client.serverURL
    try keychain.save(token, account: serverURL.absoluteString)
    defaults.set(serverURL, forKey: Self.serverURLKey)
    defaults.set(serverURL, forKey: Self.signedInURLKey)
    lastServerURL = serverURL
    phase = .signedIn(Session(client: client, principal: principal))
  }

  /// Forgets the token, then revokes it on the server in the background.
  /// Revoking is best effort: the app signs out even offline, or with an
  /// administrator's key the server won't revoke this way. Throws, and stays
  /// signed in, if the token couldn't be removed from the Keychain.
  func signOut() throws {
    guard let session else { return }
    let client = session.client
    try keychain.delete(account: client.serverURL.absoluteString)
    defaults.removeObject(forKey: Self.signedInURLKey)
    phase = .signedOut
    Task { try? await client.logout() }
  }
}
