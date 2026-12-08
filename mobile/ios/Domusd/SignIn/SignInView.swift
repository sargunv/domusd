import AuthenticationServices
import DomusKit
import SwiftUI

/// Signs in to a server through its identity provider.
struct SignInView: View {
  @Environment(AccountStore.self) private var account
  @Environment(\.webAuthenticationSession) private var webAuthenticationSession
  @State private var address = ""
  @State private var signInTask: Task<Void, Never>?
  /// The server last checked, when it has no single sign-on.
  @State private var serverWithoutSSO: URL?
  @State private var error: String?
  @FocusState private var isAddressFocused: Bool

  private var isSigningIn: Bool { signInTask != nil }
  private var serverURL: URL? { ServerAddress.parse(address) }

  var body: some View {
    NavigationStack {
      Form {
        Section {
          VStack(spacing: 8) {
            Image(systemName: "house.fill")
              .font(.largeTitle)
              .symbolRenderingMode(.hierarchical)
              .foregroundStyle(.tint)
            Text(verbatim: "domusd")
              .font(.title.bold())
            Text("Your home, run locally")
              .font(.subheadline)
              .foregroundStyle(.secondary)
          }
          .frame(maxWidth: .infinity)
          .padding(.vertical, 12)
          .listRowBackground(Color.clear)
          .accessibilityElement(children: .combine)
        }

        Section {
          TextField(
            "Server URL", text: $address, prompt: Text(verbatim: "https://home.example.com")
          )
          .keyboardType(.URL)
          .textContentType(.URL)
          .textInputAutocapitalization(.never)
          .autocorrectionDisabled()
          .submitLabel(.go)
          .focused($isAddressFocused)
          .onSubmit(signIn)
        } header: {
          Text("Server")
        } footer: {
          Text("The address you use to open domusd in a browser.")
        }

        Section {
          Button(action: signIn) {
            ZStack {
              // Keeps the button's height while the spinner shows.
              Text("Sign in with SSO").opacity(isSigningIn ? 0 : 1)
              if isSigningIn {
                ProgressView()
              }
            }
            .frame(maxWidth: .infinity)
          }
          .buttonStyle(.borderedProminent)
          .controlSize(.large)
          .disabled(serverURL == nil || isSigningIn)
          .accessibilityLabel(isSigningIn ? "Signing In" : "Sign in with SSO")
          .listRowBackground(Color.clear)
          .listRowInsets(EdgeInsets())
        }

        if serverWithoutSSO != nil, serverWithoutSSO == serverURL {
          Section {
            Label {
              Text(
                "This server doesn't have single sign-on set up. Add an OIDC provider to domusd to sign in from the app."
              )
            } icon: {
              Image(systemName: "person.badge.key")
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(.orange)
            }
          }
        }

        if let error {
          Section {
            Text(error)
              .foregroundStyle(.red)
          }
        }
      }
      .navigationTitle("Sign In")
      .navigationBarTitleDisplayMode(.inline)
      .scrollDismissesKeyboard(.interactively)
    }
    .onAppear {
      if address.isEmpty, let url = account.lastServerURL {
        address = url.absoluteString
      }
    }
    .onDisappear { signInTask?.cancel() }
  }

  private func signIn() {
    guard let url = serverURL, !isSigningIn else { return }
    // So the outcome below the button isn't behind the keyboard.
    isAddressFocused = false
    error = nil
    serverWithoutSSO = nil
    signInTask = Task {
      defer { signInTask = nil }
      do {
        let server = KernelClient(serverURL: url, token: nil)
        let status: AuthStatus
        do {
          status = try await server.authStatus()
        } catch let error where !(error is CancellationError) {
          self.error = String(
            localized:
              "Couldn't reach a domusd server at \(url.absoluteString). \(error.localizedDescription)"
          )
          return
        }
        guard status.oidcEnabled, let loginURL = status.loginUrl.flatMap(URL.init(string:)) else {
          serverWithoutSSO = url
          return
        }
        let sso = MobileSSO(loginURL: loginURL)
        let callback = try await webAuthenticationSession.authenticate(
          using: sso.authorizationURL,
          callback: .customScheme(MobileSSO.callbackScheme),
          additionalHeaderFields: [:]
        )
        let exchange = try await sso.exchange(
          callbackURL: callback, client: server, deviceName: UIDevice.current.name)
        try account.signIn(serverURL: url, exchange: exchange)
      } catch ASWebAuthenticationSessionError.canceledLogin {
        // The user closed the sign-in sheet.
      } catch is CancellationError {
        // The view went away.
      } catch {
        self.error = error.localizedDescription
      }
    }
  }
}
