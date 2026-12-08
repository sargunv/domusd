import DomusKit
import SwiftUI

struct RootView: View {
  @Environment(AccountStore.self) private var account

  var body: some View {
    Group {
      switch account.phase {
      case .restoring:
        ProgressView()
      case .signedOut:
        SignInView()
      case .signedIn(let session):
        // Guests can't use the steward; until the server says who this is,
        // offer it and let the steward's own errors explain.
        MainView(client: session.client, showsSteward: session.principal?.role != .guest)
          .id(session.id)
      }
    }
    .task { await account.restore() }
  }
}

struct MainView: View {
  let showsSteward: Bool
  @State private var home: HomeModel
  @State private var steward: StewardModel
  @Environment(\.scenePhase) private var scenePhase

  init(client: KernelClient, showsSteward: Bool) {
    self.showsSteward = showsSteward
    _home = State(initialValue: HomeModel(client: client))
    _steward = State(initialValue: StewardModel(client: client))
  }

  var body: some View {
    TabView {
      Tab("Home", systemImage: "house") {
        HomeView()
      }
      if showsSteward {
        Tab("Steward", systemImage: "sparkles") {
          StewardView()
        }
      }
      Tab("Settings", systemImage: "gear") {
        SettingsView()
      }
    }
    .tabViewStyle(.sidebarAdaptable)
    .environment(home)
    .environment(steward)
    // Follow the kernel's change feed until the app goes to the background.
    // `.inactive` comes and goes with Control Center and the app switcher.
    .task(id: scenePhase == .background) {
      if scenePhase != .background {
        await home.followLiveUpdates()
      }
    }
  }
}
