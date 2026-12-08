import DomusKit
import SwiftUI

struct SettingsView: View {
  @Environment(AccountStore.self) private var account
  @State private var isConfirmingSignOut = false
  @State private var signOutError: String?

  var body: some View {
    NavigationStack {
      Form {
        if let session = account.session {
          Section("Server") {
            LabeledContent("Address", value: session.client.serverURL.absoluteString)
          }

          Section("Account") {
            if let principal = session.principal {
              LabeledContent("Name", value: principal.displayName)
              LabeledContent("Username", value: principal.username)
              if let email = principal.email {
                LabeledContent("Email", value: email)
              }
              LabeledContent("Role", value: principal.role.rawValue.localizedCapitalized)
              LabeledContent("Signed In With", value: authMethodLabel(principal.authMethod))
            } else {
              Text("Couldn't load your account details.")
                .foregroundStyle(.secondary)
            }
          }
        }

        Section {
          Button("Sign Out", role: .destructive) {
            isConfirmingSignOut = true
          }
          .confirmationDialog(
            "Sign out of this server?",
            isPresented: $isConfirmingSignOut,
            titleVisibility: .visible
          ) {
            Button("Sign Out", role: .destructive, action: signOut)
          } message: {
            Text("You'll need to sign in again to control your home.")
          }
        } footer: {
          Text("domusd \(Bundle.main.shortVersion)")
            .frame(maxWidth: .infinity)
            .padding(.top)
        }
      }
      .navigationTitle("Settings")
      .alert(
        "Couldn't Sign Out",
        isPresented: Binding(
          get: { signOutError != nil },
          set: { if !$0 { signOutError = nil } }
        )
      ) {
        Button("Try Again", action: signOut)
        Button("Cancel", role: .cancel) {}
      } message: {
        Text(signOutError ?? "")
      }
    }
    // Signed back in while offline: ask again who this is.
    .task { await account.loadPrincipal() }
  }

  private func signOut() {
    do {
      try account.signOut()
    } catch {
      signOutError = String(
        localized:
          "The saved key couldn't be removed from this device. \(error.localizedDescription)"
      )
    }
  }

  private func authMethodLabel(_ method: String) -> String {
    switch method {
    case "api_key": String(localized: "API Key")
    case "oidc", "session": String(localized: "Single Sign-On")
    case "bearer": String(localized: "Server Token")
    default: method
    }
  }
}

extension Bundle {
  fileprivate var shortVersion: String {
    infoDictionary?["CFBundleShortVersionString"] as? String ?? ""
  }
}
