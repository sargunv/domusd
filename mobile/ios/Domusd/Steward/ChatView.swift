import DomusKit
import SwiftUI

struct ChatView: View {
  @State private var model: ChatModel
  @Environment(StewardModel.self) private var steward
  @Environment(\.scenePhase) private var scenePhase

  init(client: KernelClient, sessionID: String) {
    _model = State(initialValue: ChatModel(client: client, sessionID: sessionID))
  }

  var body: some View {
    ScrollView {
      LazyVStack(alignment: .leading, spacing: 16) {
        ForEach(model.messages) { message in
          MessageView(message: message)
        }
        if let run = model.run {
          ReplyView(parts: run.parts, isStreaming: true)
        }
        if let failure = model.failure {
          FailureView(message: failure)
        }
        if let disconnect = model.disconnect {
          FailureView(message: disconnect, retry: model.retry)
        }
      }
      .padding()
    }
    .defaultScrollAnchor(.bottom)
    .scrollDismissesKeyboard(.interactively)
    .overlay {
      if model.session == nil {
        if let error = model.loadError {
          ContentUnavailableView {
            Label("Can't Load Conversation", systemImage: "exclamationmark.bubble")
          } description: {
            Text(error)
          } actions: {
            Button("Try Again", action: model.retry)
          }
        } else {
          ProgressView()
        }
      } else if model.messages.isEmpty && model.run == nil && model.failure == nil
        && model.disconnect == nil
      {
        ContentUnavailableView(
          "Ask the Steward", systemImage: "sparkles",
          description: Text("Try “Which lights are on?” or “Dim the bedroom lamp to 30%.”")
        )
      }
    }
    .safeAreaInset(edge: .bottom) { composer }
    .navigationTitle(model.session?.title ?? "")
    .navigationBarTitleDisplayMode(.inline)
    // Attached while shown and the app isn't in the background, again after
    // each send. Leaving stops listening; the reply carries on on the server.
    .task(id: AttachKey(attachment: model.attachment, isActive: scenePhase != .background)) {
      guard scenePhase != .background else { return }
      await model.attach()
      // The list may not know yet that a run ended, or the title it got.
      if !Task.isCancelled { await steward.load() }
    }
  }

  private struct AttachKey: Equatable {
    var attachment: Int
    var isActive: Bool
  }

  private var composer: some View {
    HStack(alignment: .bottom, spacing: 8) {
      TextField("Message", text: $model.draft, axis: .vertical)
        .lineLimit(1...6)
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .glassEffect(.regular.interactive(), in: .rect(cornerRadius: 22))
      if model.isRunning {
        Button("Stop", systemImage: "stop.fill") {
          Task { await model.cancel() }
        }
        .labelStyle(.iconOnly)
        .buttonStyle(.glass)
        .buttonBorderShape(.circle)
        .controlSize(.large)
      } else {
        Button("Send", systemImage: "arrow.up") {
          Task { await model.send() }
        }
        .labelStyle(.iconOnly)
        .buttonStyle(.glassProminent)
        .buttonBorderShape(.circle)
        .controlSize(.large)
        .disabled(!model.canSend)
      }
    }
    .padding(.horizontal)
    .padding(.bottom, 8)
  }
}

private struct FailureView: View {
  let message: String
  var retry: (() -> Void)?

  var body: some View {
    HStack {
      Label(message, systemImage: "exclamationmark.triangle.fill")
        .foregroundStyle(.red)
      Spacer()
      if let retry {
        Button("Try Again", action: retry)
      }
    }
    .font(.subheadline)
    .padding()
    .background(.red.opacity(0.1), in: .rect(cornerRadius: 12))
  }
}

private struct MessageView: View {
  let message: AgentMessage

  var body: some View {
    if message.role == "user" {
      Text(message.content)
        .textSelection(.enabled)
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        // Tinted rather than filled with the accent, which white text
        // can't read against.
        .background(.tint.opacity(0.18), in: .rect(cornerRadius: 18))
        .frame(maxWidth: .infinity, alignment: .trailing)
        .padding(.leading, 48)
    } else {
      ReplyView(
        parts: message.parts.isEmpty
          ? [.text(.init(_type: .text, text: message.content))] : message.parts,
        isStreaming: false
      )
    }
  }
}

/// A steward reply: its reasoning, tool calls, and text, in order.
private struct ReplyView: View {
  let parts: [AgentMessagePart]
  let isStreaming: Bool

  var body: some View {
    VStack(alignment: .leading, spacing: 10) {
      ForEach(Array(parts.enumerated()), id: \.offset) { _, part in
        switch part {
        case .reasoning(let reasoning):
          DisclosureGroup {
            Text(reasoning.text)
              .font(.subheadline)
              .foregroundStyle(.secondary)
              .textSelection(.enabled)
          } label: {
            Label("Thinking", systemImage: "brain")
              .font(.subheadline)
              .foregroundStyle(.secondary)
          }
        case .toolCall(let call):
          ToolCallView(call: call)
        case .text(let part):
          Text(markdown(part.text))
            .textSelection(.enabled)
        }
      }
      if isStreaming && parts.isEmpty {
        ProgressView()
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
  }

  private func markdown(_ text: String) -> AttributedString {
    (try? AttributedString(
      markdown: text,
      options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)
    )) ?? AttributedString(text)
  }
}

private struct ToolCallView: View {
  let call: AgentToolCallPart

  var body: some View {
    DisclosureGroup {
      if let result = call.result {
        Text(result)
          .font(.caption.monospaced())
          .foregroundStyle(.secondary)
          .lineLimit(12)
          .textSelection(.enabled)
      }
    } label: {
      HStack {
        Label(call.tool, systemImage: "wrench.and.screwdriver")
          .font(.subheadline.monospaced())
        Spacer()
        switch call.status {
        case .running:
          ProgressView().controlSize(.small)
            .accessibilityLabel("Running")
        case .ok:
          Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
            .accessibilityLabel("Succeeded")
        case .error:
          Image(systemName: "xmark.circle.fill").foregroundStyle(.red)
            .accessibilityLabel("Failed")
        }
      }
    }
    .padding(10)
    .background(.fill.quaternary, in: .rect(cornerRadius: 12))
  }
}
