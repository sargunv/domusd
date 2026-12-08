import DomusKit
import SwiftUI
import Textual

/// One conversation's transcript, following its reply as it streams in.
struct ChatView: View {
  let chat: ChatModel
  /// Whether the composer has the keyboard, which shrinks the transcript.
  let isComposerFocused: Bool
  @Environment(StewardModel.self) private var steward
  @Environment(\.scenePhase) private var scenePhase

  private static let bottom = "bottom"

  var body: some View {
    ScrollViewReader { proxy in
      ScrollView {
        VStack(alignment: .leading, spacing: 16) {
          ForEach(chat.messages) { message in
            MessageView(message: message)
          }
          if let run = chat.run {
            ReplyView(parts: run.parts, isStreaming: true)
            RunProgress(parts: run.parts)
          }
          if let failure = chat.failure {
            FailureView(message: failure)
          }
          if let disconnect = chat.disconnect {
            FailureView(message: disconnect, retry: chat.retry)
          }
          Color.clear.frame(height: 1).id(Self.bottom)
        }
        .padding()
      }
      .defaultScrollAnchor(.bottom)
      .scrollDismissesKeyboard(.interactively)
      // Keep the newest content in view: on send, as the reply streams, and
      // when the keyboard comes up over it.
      .onChange(of: progress) { proxy.scrollTo(Self.bottom, anchor: .bottom) }
      .onChange(of: isComposerFocused) {
        guard isComposerFocused else { return }
        Task {
          // After the keyboard has resized the transcript.
          try? await Task.sleep(for: .milliseconds(350))
          withAnimation { proxy.scrollTo(Self.bottom, anchor: .bottom) }
        }
      }
    }
    .overlay {
      if chat.session == nil {
        if let error = chat.loadError {
          ContentUnavailableView {
            Label("Can't Load Conversation", systemImage: "exclamationmark.bubble")
          } description: {
            Text(error)
          } actions: {
            Button("Try Again", action: chat.retry)
              .buttonStyle(.bordered)
          }
        } else {
          ProgressView()
        }
      }
    }
    // Attached while shown and the app isn't in the background, again after
    // each send. Leaving stops listening; the reply carries on on the server.
    .task(id: AttachKey(attachment: chat.attachment, isActive: scenePhase != .background)) {
      guard scenePhase != .background else { return }
      await chat.attach()
      // The history may not know yet that a run ended, or the title it got.
      if !Task.isCancelled { await steward.load() }
    }
  }

  /// Grows with every message and streamed character.
  private var progress: Int {
    let streamed =
      chat.run?.parts.reduce(1) { total, part in
        switch part {
        case .reasoning(let part): total + part.text.count
        case .text(let part): total + part.text.count
        case .toolCall(let call): total + 1 + (call.status == .running ? 0 : 1)
        }
      } ?? 0
    return chat.messages.count &* 1_000_003 &+ streamed
  }

  private struct AttachKey: Equatable {
    var attachment: Int
    var isActive: Bool
  }
}

/// What the steward is doing while a reply runs.
private struct RunProgress: View {
  let parts: [AgentMessagePart]

  var body: some View {
    // Streaming reasoning says so in its own label.
    if case .reasoning = parts.last {
      EmptyView()
    } else {
      HStack(spacing: 8) {
        ProgressView()
        Text(label)
          .font(.subheadline)
          .foregroundStyle(.secondary)
      }
      .accessibilityElement(children: .combine)
    }
  }

  private var label: String {
    if case .toolCall(let call) = parts.last, call.status == .running {
      return String(localized: "Running \(call.tool)…")
    }
    return String(localized: "Thinking…")
  }
}

private struct FailureView: View {
  let message: String
  var retry: (() -> Void)?

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      Label(message, systemImage: "exclamationmark.triangle.fill")
        .symbolRenderingMode(.hierarchical)
        .foregroundStyle(.red)
      if let retry {
        Button("Try Again", action: retry)
          .buttonStyle(.bordered)
      }
    }
    .font(.subheadline)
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
        // Filled with the accent like Messages; the system accent is tuned
        // for white text in every appearance.
        .foregroundStyle(.white)
        .background(.tint, in: .rect(cornerRadius: 18))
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
    VStack(alignment: .leading, spacing: 12) {
      ForEach(Array(parts.enumerated()), id: \.offset) { index, part in
        let isLast = index == parts.count - 1
        switch part {
        case .reasoning(let reasoning):
          ReasoningView(text: reasoning.text, isThinking: isStreaming && isLast)
        case .toolCall(let call):
          ToolCallRow(call: call)
        case .text(let part):
          // A partial reply renders as Markdown on every update, with any
          // span it stopped inside closed, so no raw markup flashes by.
          StructuredText(
            markdown: isStreaming && isLast ? StreamingMarkdown.balanced(part.text) : part.text
          )
          .textual.textSelection(.enabled)
        }
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
  }
}

private struct ReasoningView: View {
  let text: String
  let isThinking: Bool

  var body: some View {
    DisclosureGroup {
      Text(text)
        .font(.subheadline)
        .foregroundStyle(.secondary)
        .textSelection(.enabled)
        .frame(maxWidth: .infinity, alignment: .leading)
    } label: {
      HStack(spacing: 8) {
        if isThinking {
          ProgressView()
          Text("Thinking…")
        } else {
          Label("Thought", systemImage: "brain")
            .symbolRenderingMode(.hierarchical)
        }
      }
      .font(.subheadline)
      .foregroundStyle(.secondary)
    }
    // A quiet label, not an accent-colored button.
    .tint(.secondary)
  }
}

private struct ToolCallRow: View {
  let call: AgentToolCallPart

  var body: some View {
    Label {
      Text(call.tool)
        .font(.subheadline.monospaced())
        .foregroundStyle(.secondary)
    } icon: {
      switch call.status {
      case .running:
        Image(systemName: "circle.dashed")
          .foregroundStyle(.secondary)
          .symbolEffect(.rotate, isActive: true)
      case .ok:
        Image(systemName: "checkmark.circle.fill")
          .foregroundStyle(.green)
      case .error:
        Image(systemName: "xmark.circle.fill")
          .foregroundStyle(.red)
      }
    }
    .symbolRenderingMode(.hierarchical)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(call.tool)
    .accessibilityValue(statusLabel)
  }

  private var statusLabel: String {
    switch call.status {
    case .running: String(localized: "Running")
    case .ok: String(localized: "Succeeded")
    case .error: String(localized: "Failed")
    }
  }
}
