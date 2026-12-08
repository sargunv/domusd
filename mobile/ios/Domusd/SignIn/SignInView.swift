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
  @State private var signInTask: Task<Void, Never>?
  @State private var error: String?

  private var isSigningIn: Bool { signInTask != nil }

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
    // Backing out abandons this server, so a slow sign-in mustn't finish.
    .onDisappear { signInTask?.cancel() }
  }

  private func signInWithAPIKey() {
    let token = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !token.isEmpty else { return }
    signIn { try await account.signIn(serverURL: server.url, token: token) }
  }

  private func signInWithSSO(loginURL: URL) {
    signIn {
      let sso = MobileSSO(loginURL: loginURL)
      let callback = try await webAuthenticationSession.authenticate(
        using: sso.authorizationURL,
        callback: .customScheme(MobileSSO.callbackScheme),
        additionalHeaderFields: [:]
      )
      let exchange = try await sso.exchange(
        callbackURL: callback,
        client: KernelClient(serverURL: server.url, token: nil),
        deviceName: UIDevice.current.name
      )
      try account.signIn(serverURL: server.url, exchange: exchange)
    }
  }

  private func signIn(_ signIn: @escaping () async throws -> Void) {
    guard !isSigningIn else { return }
    error = nil
    signInTask = Task {
      defer { signInTask = nil }
      do {
        try await signIn()
      } catch ASWebAuthenticationSessionError.canceledLogin {
        // The user closed the sign-in sheet.
      } catch is CancellationError {
        // The user backed out.
      } catch let error as KernelError where error.statusCode == 401 {
        self.error = String(localized: "The server didn't accept that key.")
      } catch {
        self.error = error.localizedDescription
      }
    }
  }
}
