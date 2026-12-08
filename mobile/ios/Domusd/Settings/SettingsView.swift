import DomusKit
import SwiftUI

/// The server and account, in a sheet from Home.
struct SettingsView: View {
  @Environment(AccountStore.self) private var account
  @Environment(HomeModel.self) private var home
  @Environment(\.dismiss) private var dismiss
  @State private var isConfirmingSignOut = false
  @State private var signOutError: String?

  var body: some View {
    NavigationStack {
      Form {
        if let session = account.session {
          Section("Home") {
            LabeledContent("Name", value: home.homeName)
            LabeledContent("Server", value: session.client.serverURL.absoluteString)
            if let version = home.health?.version {
              LabeledContent("Server Version", value: version)
            }
            LabeledContent("App Version", value: Bundle.main.shortVersion)
          }

          Section("Account") {
            if let principal = session.principal {
              LabeledContent("Signed In As", value: principal.displayName)
              if let email = principal.email {
                LabeledContent("Email", value: email)
              }
              LabeledContent("Role", value: principal.role.rawValue.localizedCapitalized)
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
        }
      }
      .navigationTitle("Settings")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .confirmationAction) {
          Button("Done") { dismiss() }
        }
      }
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
          "The saved sign-in couldn't be removed from this device. \(error.localizedDescription)"
      )
    }
  }
}

extension Bundle {
  fileprivate var shortVersion: String {
    infoDictionary?["CFBundleShortVersionString"] as? String ?? ""
  }
}
