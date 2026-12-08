import AuthenticationServices
import DomusKit
import SwiftUI

/// A server the user has entered and how it lets them sign in.
struct ServerChoice: Hashable {
  var url: URL
  /// Where SSO starts, when the server offers it.
  var loginURL: URL?
}

/// Step one: which server.
struct SignInView: View {
  @Environment(AccountStore.self) private var account
  @State private var address = ""
  @State private var server: ServerChoice?
  @State private var isChecking = false
  @State private var error: String?

  var body: some View {
    NavigationStack {
      Form {
        Section {
          TextField(
            "Server Address", text: $address, prompt: Text(verbatim: "https://home.example.com")
          )
          .textContentType(.URL)
          .keyboardType(.URL)
          .textInputAutocapitalization(.never)
          .autocorrectionDisabled()
          .submitLabel(.continue)
          .onSubmit(check)
        } header: {
          Text("Server")
        } footer: {
          if let error {
            Text(error).foregroundStyle(.red)
          } else {
            Text("The address you use to open domusd in a browser.")
          }
        }

        Section {
          Button(action: check) {
            if isChecking {
              ProgressView().frame(maxWidth: .infinity)
            } else {
              Text("Continue").frame(maxWidth: .infinity)
            }
          }
          .disabled(ServerAddress.parse(address) == nil || isChecking)
        }
      }
      .navigationTitle("Connect to domusd")
      .navigationDestination(item: $server) { server in
        SignInMethodView(server: server)
      }
    }
    .onAppear {
      if address.isEmpty, let url = account.lastServerURL {
        address = url.absoluteString
      }
    }
  }

  private func check() {
    guard let url = ServerAddress.parse(address), !isChecking else { return }
    isChecking = true
    error = nil
    Task {
      defer { isChecking = false }
      do {
        let status = try await KernelClient(serverURL: url, token: nil).authStatus()
        server = ServerChoice(
          url: url,
          loginURL: status.oidcEnabled ? status.loginUrl.flatMap(URL.init(string:)) : nil
        )
      } catch {
        self.error = String(
          localized:
            "Couldn't reach a domusd server at \(url.absoluteString). \(error.localizedDescription)"
        )
      }
    }
  }
}

/// Step two: SSO when the server offers it, or an API key.
struct SignInMethodView: View {
  let server: ServerChoice

  @Environment(AccountStore.self) private var account
  @Environment(\.webAuthenticationSession) private var webAuthenticationSession
  @State private var apiKey = ""
  @State private var isSigningIn = false
  @State private var error: String?

  var body: some View {
    Form {
      if let loginURL = server.loginURL {
        Section {
          Button {
            signInWithSSO(loginURL: loginURL)
          } label: {
            Label("Sign In with SSO", systemImage: "person.badge.key")
              .frame(maxWidth: .infinity)
          }
          .disabled(isSigningIn)
        } footer: {
          Text("Sign in with your home's identity provider.")
        }
      }

      Section {
        SecureField("API Key", text: $apiKey)
          .textContentType(.password)
          .textInputAutocapitalization(.never)
          .autocorrectionDisabled()
          .submitLabel(.go)
          .onSubmit(signInWithAPIKey)
        Button("Sign In with API Key", action: signInWithAPIKey)
          .disabled(apiKey.trimmingCharacters(in: .whitespaces).isEmpty || isSigningIn)
      } header: {
        Text("API Key")
      } footer: {
        Text("An administrator can create a key in the domusd web console.")
      }

      if let error {
        Section {
          Label(error, systemImage: "exclamationmark.triangle")
            .foregroundStyle(.red)
        }
      }
    }
    .navigationTitle(server.url.host() ?? server.url.absoluteString)
    .navigationBarTitleDisplayMode(.inline)
    .overlay {
      if isSigningIn {
        ProgressView()
      }
    }
  }

  private func signInWithAPIKey() {
    let token = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !token.isEmpty else { return }
    signIn { token }
  }

  private func signInWithSSO(loginURL: URL) {
    signIn {
      let sso = MobileSSO(loginURL: loginURL)
      let callback = try await webAuthenticationSession.authenticate(
        using: sso.authorizationURL,
        callback: .customScheme(MobileSSO.callbackScheme),
        additionalHeaderFields: [:]
      )
      return try await sso.exchange(
        callbackURL: callback,
        client: KernelClient(serverURL: server.url, token: nil),
        deviceName: UIDevice.current.name
      ).token
    }
  }

  private func signIn(token: @escaping () async throws -> String) {
    guard !isSigningIn else { return }
    isSigningIn = true
    error = nil
    Task {
      defer { isSigningIn = false }
      do {
        try await account.signIn(serverURL: server.url, token: token())
      } catch ASWebAuthenticationSessionError.canceledLogin {
        // The user closed the sign-in sheet.
      } catch let error as KernelError where error.statusCode == 401 {
        self.error = String(localized: "The server didn't accept that key.")
      } catch {
        self.error = error.localizedDescription
      }
    }
  }
}

enum ServerAddress {
  /// Reads what the user typed as a server URL, assuming HTTPS unless the
  /// host is clearly on the local network.
  static func parse(_ text: String) -> URL? {
    var text = text.trimmingCharacters(in: .whitespacesAndNewlines)
    while text.hasSuffix("/") { text.removeLast() }
    guard !text.isEmpty else { return nil }
    if !text.contains("://") {
      let host = text.split(separator: "/").first.map(String.init) ?? text
      let local =
        host.hasPrefix("localhost") || host.contains(".local")
        || host.first?.isNumber == true
      text = (local ? "http://" : "https://") + text
    }
    guard let url = URL(string: text), let scheme = url.scheme, ["http", "https"].contains(scheme),
      url.host() != nil
    else { return nil }
    return url
  }
}
