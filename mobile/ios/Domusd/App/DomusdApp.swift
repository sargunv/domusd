import SwiftUI

@main
struct DomusdApp: App {
  @State private var account = AccountStore()

  var body: some Scene {
    WindowGroup {
      RootView()
        .environment(account)
    }
  }
}
