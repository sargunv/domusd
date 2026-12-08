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
        MainView(client: session.client)
          .id(session.client.serverURL)
      }
    }
    .task { await account.restore() }
  }
}

struct MainView: View {
  @State private var home: HomeModel
  @State private var steward: StewardModel
  @Environment(\.scenePhase) private var scenePhase

  init(client: KernelClient) {
    _home = State(initialValue: HomeModel(client: client))
    _steward = State(initialValue: StewardModel(client: client))
  }

  var body: some View {
    TabView {
      Tab("Home", systemImage: "house") {
        HomeView()
      }
      Tab("Steward", systemImage: "sparkles") {
        StewardView()
      }
      Tab("Settings", systemImage: "gear") {
        SettingsView()
      }
    }
    .tabViewStyle(.sidebarAdaptable)
    .environment(home)
    .environment(steward)
    // Follow the kernel's change feed only while the app is in the foreground.
    .task(id: scenePhase == .active) {
      if scenePhase == .active {
        await home.followLiveUpdates()
      }
    }
  }
}
