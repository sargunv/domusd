import DomusKit
import SwiftUI

struct StewardView: View {
  @Environment(StewardModel.self) private var model
  @State private var selection: String?
  @State private var isCreating = false

  var body: some View {
    NavigationSplitView {
      List(selection: $selection) {
        if let status = model.status, !status.enabled {
          Section {
            Label {
              Text("This server has no language model configured, so the steward can't reply yet.")
            } icon: {
              Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
            }
            .font(.subheadline)
          }
        }
        Section {
          ForEach(model.sessions) { session in
            NavigationLink(value: session.id) {
              SessionRow(session: session)
            }
          }
          .onDelete { offsets in
            let ids = Set(offsets.map { model.sessions[$0].id })
            if let selection, ids.contains(selection) { self.selection = nil }
            Task { await model.delete(ids) }
          }
        }
      }
      .navigationTitle("Steward")
      .toolbar {
        ToolbarItem(placement: .primaryAction) {
          Button("New Conversation", systemImage: "square.and.pencil", action: create)
            .disabled(isCreating)
        }
      }
      .refreshable { await model.load() }
      // Whenever the list shows again, as on coming back from a chat, or
      // another is picked: a run may have ended or a title arrived meanwhile.
      // While a reply runs, keep checking, so it clears when the run ends.
      .task(id: selection) {
        await model.load()
        while model.sessions.contains(where: \.running) {
          do { try await Task.sleep(for: .seconds(3)) } catch { return }
          await model.load()
        }
      }
      .overlay { overlay }
      .alert(
        "Something Went Wrong",
        isPresented: Binding(
          get: { model.actionError != nil },
          set: { if !$0 { model.actionError = nil } }
        )
      ) {
        Button("OK", role: .cancel) {}
      } message: {
        Text(model.actionError ?? "")
      }
    } detail: {
      if let selection {
        ChatView(client: model.client, sessionID: selection)
          .id(selection)
      } else {
        ContentUnavailableView(
          "No Conversation Selected", systemImage: "bubble.left.and.text.bubble.right",
          description: Text("Pick a conversation or start a new one.")
        )
      }
    }
  }

  @ViewBuilder private var overlay: some View {
    if !model.hasLoaded {
      ProgressView()
    } else if model.sessions.isEmpty, let error = model.loadError {
      ContentUnavailableView {
        Label("Can't Load Conversations", systemImage: "exclamationmark.bubble")
      } description: {
        Text(error)
      } actions: {
        Button("Try Again") { Task { await model.load() } }
      }
    } else if model.sessions.isEmpty, model.status?.enabled != false {
      ContentUnavailableView {
        Label("No Conversations", systemImage: "sparkles")
      } description: {
        Text("Ask the steward what's happening at home, or to change something for you.")
      } actions: {
        Button("New Conversation", action: create)
          .buttonStyle(.borderedProminent)
          .disabled(isCreating)
      }
    }
  }

  private func create() {
    isCreating = true
    Task {
      defer { isCreating = false }
      if let id = await model.create() {
        selection = id
      }
    }
  }
}

private struct SessionRow: View {
  let session: AgentSessionSummary

  var body: some View {
    VStack(alignment: .leading, spacing: 2) {
      HStack {
        Text(session.title)
          .lineLimit(1)
        if session.running {
          Spacer()
          ProgressView()
            .controlSize(.small)
            .accessibilityLabel("Replying")
        }
      }
      Text(session.updatedAt, format: .relative(presentation: .named))
        .font(.subheadline)
        .foregroundStyle(.secondary)
    }
  }
}
