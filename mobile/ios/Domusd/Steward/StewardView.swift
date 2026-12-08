import DomusKit
import SwiftUI

/// The steward on one screen: the conversation, a composer, and its history
/// in a sheet.
struct StewardView: View {
  @Environment(StewardModel.self) private var model
  @State private var isShowingHistory = false
  @FocusState private var isComposerFocused: Bool

  private static let starters: [LocalizedStringResource] = [
    "What's on right now?",
    "Why is a light on?",
    "Turn off everything in the bedroom",
    "What runs tonight?",
  ]

  var body: some View {
    NavigationStack {
      content
        .navigationTitle(model.chat?.session?.title ?? String(localized: "Steward"))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
          if model.isEnabled {
            ToolbarItem(placement: .topBarTrailing) {
              Button("History", systemImage: "clock.arrow.circlepath") {
                isShowingHistory = true
              }
            }
            ToolbarItem(placement: .topBarTrailing) {
              Button("New Conversation", systemImage: "square.and.pencil") {
                model.startNew()
              }
              .disabled(model.chat == nil)
            }
          }
        }
        .sheet(isPresented: $isShowingHistory) {
          HistorySheet()
        }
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
    }
    .task {
      if !model.hasLoaded { await model.load() }
    }
  }

  @ViewBuilder private var content: some View {
    if !model.hasLoaded {
      ProgressView()
    } else if model.status == nil, let error = model.loadError {
      ContentUnavailableView {
        Label("Can't Reach the Steward", systemImage: "exclamationmark.bubble")
      } description: {
        Text(error)
      } actions: {
        Button("Try Again") { Task { await model.load() } }
          .buttonStyle(.bordered)
      }
    } else if !model.isEnabled {
      ContentUnavailableView(
        "The Steward Isn't Set Up", systemImage: "sparkles",
        description: Text(
          "Configure a language model on your domusd server to chat with the steward.")
      )
    } else {
      Group {
        if let chat = model.chat {
          ChatView(chat: chat, isComposerFocused: isComposerFocused)
            .id(chat.sessionID)
        } else {
          starters
        }
      }
      .safeAreaInset(edge: .bottom) { composer }
    }
  }

  private var starters: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 12) {
        Image(systemName: "sparkles")
          .font(.largeTitle)
          .symbolRenderingMode(.hierarchical)
          .foregroundStyle(.tint)
          .accessibilityHidden(true)
        Text("Ask the steward")
          .font(.title2.bold())
        Text("Find out what's happening at home, or have it change things for you.")
          .font(.subheadline)
          .foregroundStyle(.secondary)
        ForEach(Self.starters, id: \.key) { starter in
          Button {
            Task { await model.send(String(localized: starter)) }
          } label: {
            Text(starter)
              .multilineTextAlignment(.leading)
              .frame(maxWidth: .infinity, alignment: .leading)
          }
          .buttonStyle(.bordered)
          .disabled(model.isStarting)
        }
      }
      .padding()
    }
    .scrollDismissesKeyboard(.interactively)
  }

  private var composer: some View {
    @Bindable var model = model
    let isRunning = model.chat?.isRunning == true
    return HStack(alignment: .bottom, spacing: 8) {
      TextField("Message the Steward", text: $model.draft, axis: .vertical)
        .lineLimit(1...6)
        .focused($isComposerFocused)
        .padding(.vertical, 6)
      if isRunning {
        Button("Stop", systemImage: "stop.circle.fill") {
          Task { await model.chat?.cancel() }
        }
        .labelStyle(.iconOnly)
        .font(.title)
        .foregroundStyle(.red)
      } else {
        Button("Send", systemImage: "arrow.up.circle.fill") {
          Task { await model.send() }
        }
        .labelStyle(.iconOnly)
        .font(.title)
        .disabled(!model.canSend)
      }
    }
    .padding(.leading, 16)
    .padding(.trailing, 6)
    .padding(.vertical, 4)
    .glassEffect(.regular.interactive(), in: .rect(cornerRadius: 24))
    .padding(.horizontal)
    .padding(.bottom, 8)
  }
}

/// The steward's past conversations.
private struct HistorySheet: View {
  @Environment(StewardModel.self) private var model
  @Environment(\.dismiss) private var dismiss

  var body: some View {
    NavigationStack {
      List {
        ForEach(model.sessions) { session in
          Button {
            model.open(session.id)
            dismiss()
          } label: {
            SessionRow(session: session, isCurrent: session.id == model.chat?.sessionID)
          }
          .foregroundStyle(.primary)
        }
        .onDelete { offsets in
          let ids = Set(offsets.map { model.sessions[$0].id })
          Task { await model.delete(ids) }
        }
      }
      .navigationTitle("Conversations")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .confirmationAction) {
          Button("Done") { dismiss() }
        }
      }
      .overlay {
        if model.sessions.isEmpty {
          if let error = model.loadError {
            ContentUnavailableView {
              Label("Can't Load Conversations", systemImage: "exclamationmark.bubble")
            } description: {
              Text(error)
            } actions: {
              Button("Try Again") { Task { await model.load() } }
                .buttonStyle(.bordered)
            }
          } else {
            ContentUnavailableView(
              "No Conversations", systemImage: "bubble.left.and.text.bubble.right",
              description: Text("Conversations with the steward appear here.")
            )
          }
        }
      }
      .refreshable { await model.load() }
      .task { await model.load() }
    }
  }
}

private struct SessionRow: View {
  let session: AgentSessionSummary
  let isCurrent: Bool

  var body: some View {
    HStack {
      VStack(alignment: .leading, spacing: 2) {
        Text(session.title)
          .font(isCurrent ? .headline : .body)
          .lineLimit(2)
        Text(session.updatedAt, format: .relative(presentation: .named))
          .font(.subheadline)
          .foregroundStyle(.secondary)
      }
      Spacer()
      if session.running {
        ProgressView()
          .accessibilityLabel("Replying")
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .contentShape(.rect)
    .accessibilityAddTraits(isCurrent ? .isSelected : [])
  }
}
