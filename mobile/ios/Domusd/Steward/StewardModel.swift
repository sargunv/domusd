import DomusKit
import Foundation
import Observation

/// The steward's conversations, and the one on screen.
@Observable
final class StewardModel {
  let client: KernelClient
  private(set) var sessions: [AgentSessionSummary] = []
  /// The conversation on screen, or `nil` for a new one that starts with the
  /// first message.
  private(set) var chat: ChatModel?
  /// The message being typed, kept across conversations.
  var draft = ""
  /// Whether a new conversation is being created for the first message.
  private(set) var isStarting = false
  private(set) var status: AgentStatus?
  private(set) var hasLoaded = false
  private(set) var loadError: String?
  var actionError: String?
  /// Conversations the server confirmed deleted, which loads leave out, so one
  /// that started before a delete and lands after it can't bring one back.
  private var deleted: Set<String> = []

  init(client: KernelClient) {
    self.client = client
  }

  func load() async {
    do {
      async let status = client.agentStatus()
      async let sessions = client.agentSessions()
      let loaded: [AgentSessionSummary]
      (self.status, loaded) = try await (status, sessions)
      self.sessions = loaded.filter { !deleted.contains($0.id) }
      loadError = nil
    } catch is CancellationError {
      return
    } catch {
      loadError = error.localizedDescription
    }
    hasLoaded = true
  }

  /// Whether the steward can reply: until the server says otherwise, assume so.
  var isEnabled: Bool { status?.enabled != false }

  func open(_ id: String) {
    guard chat?.sessionID != id else { return }
    chat = ChatModel(client: client, sessionID: id)
  }

  /// Clears the screen for a new conversation, created on the first message.
  func startNew() {
    chat = nil
  }

  var canSend: Bool {
    !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && canSendMessage
  }

  private var canSendMessage: Bool {
    isEnabled && !isStarting && (chat.map { $0.canSend } ?? true)
  }

  /// Sends `prompt`, or the draft, starting a conversation if there's none.
  func send(_ prompt: String? = nil) async {
    let typed = draft
    let content = (prompt ?? typed).trimmingCharacters(in: .whitespacesAndNewlines)
    guard !content.isEmpty, canSendMessage else { return }
    let chat: ChatModel
    if let current = self.chat {
      chat = current
    } else {
      isStarting = true
      defer { isStarting = false }
      do {
        let session = try await client.createAgentSession()
        chat = ChatModel(client: client, session: session)
        self.chat = chat
      } catch {
        if !(error is CancellationError) {
          actionError = String(
            localized: "Couldn't start a conversation. \(error.localizedDescription)")
        }
        return
      }
    }
    // Keep anything typed while the message was on its way.
    if await chat.send(content), prompt == nil, draft == typed { draft = "" }
    await load()
  }

  /// Deletes the conversations, each leaving the list once the server confirms.
  func delete(_ ids: Set<String>) async {
    if let chat, ids.contains(chat.sessionID) { self.chat = nil }
    for id in ids {
      do {
        try await client.deleteAgentSession(id: id)
        // Only once confirmed, so a failed delete never hides the row; from
        // here a load that started before the delete can't bring it back.
        deleted.insert(id)
        sessions.removeAll { $0.id == id }
      } catch {
        actionError = String(
          localized: "Couldn't delete the conversation. \(error.localizedDescription)")
      }
    }
    await load()
  }
}

/// One conversation: its transcript and the reply streaming in.
///
/// The view keeps the conversation attached with ``attach()`` in a task keyed
/// on ``attachment``, so leaving the conversation or the app stops listening.
/// The run itself carries on on the server, and attaching again picks it up.
@Observable
final class ChatModel {
  let client: KernelClient
  let sessionID: String
  private(set) var session: AgentSession?
  /// The reply in progress, while a run is going.
  private(set) var run: AgentRun?
  /// Whether the server is running a reply, so it can be stopped.
  var isRunning: Bool { run != nil }
  private(set) var isSending = false
  /// Why the last run, send, or stop failed, shown under the transcript.
  private(set) var failure: String?
  /// Why the reply in progress can't be followed, after a few tries.
  private(set) var disconnect: String?
  private(set) var loadError: String?
  /// Changes when the view should attach again: after a send, or to retry.
  private(set) var attachment = 0

  init(client: KernelClient, sessionID: String) {
    self.client = client
    self.sessionID = sessionID
  }

  /// A conversation the server has just created.
  init(client: KernelClient, session: AgentSession) {
    self.client = client
    self.sessionID = session.id
    self.session = session
  }

  var messages: [AgentMessage] { session?.messages ?? [] }

  /// Whether the transcript has anything to show.
  var isEmpty: Bool {
    messages.isEmpty && run == nil && failure == nil && disconnect == nil
  }

  var canSend: Bool {
    session != nil && !isRunning && !isSending
  }

  func retry() {
    loadError = nil
    disconnect = nil
    attachment += 1
  }

  /// Posts the message and returns whether it went. The view attaches to the
  /// run it starts.
  func send(_ content: String) async -> Bool {
    guard canSend else { return false }
    failure = nil
    isSending = true
    defer { isSending = false }
    do {
      let message = try await client.sendAgentMessage(sessionID: sessionID, content: content)
      session?.messages.append(message)
      run = AgentRun()
      attachment += 1
      return true
    } catch {
      if !(error is CancellationError) { failure = error.localizedDescription }
      return false
    }
  }

  func cancel() async {
    do {
      try await client.cancelAgentRun(sessionID: sessionID)
    } catch is CancellationError {
    } catch {
      failure = String(localized: "Couldn't stop the reply. \(error.localizedDescription)")
    }
  }

  /// Loads the conversation and streams its run, if there is one, until the
  /// run ends or the calling task is cancelled. A stream that drops, as when
  /// the network changes, reloads and reattaches, backing off while it can't,
  /// and says so after a few tries without giving up on the run.
  func attach() async {
    // Tries in a row that didn't get an event from the stream. Only the
    // stream's progress, or the run ending, resets them: a reload that works
    // doesn't mean the stream will.
    var failures = 0
    while !Task.isCancelled {
      let reason: String
      do {
        let session = try await client.agentSession(id: sessionID)
        try Task.checkCancellation()
        show(session)
        guard session.running else { return }
        // Reload once more after the run ends, for the final transcript and title.
        if try await stream(failures: &failures) { continue }
        reason = String(localized: "The connection to the reply closed.")
      } catch {
        guard !Task.isCancelled, !(error is CancellationError) else { return }
        if session == nil {
          loadError = error.localizedDescription
          return
        }
        reason = error.localizedDescription
      }
      failures += 1
      // Give a reconnecting network a few tries before saying so.
      if failures >= 3 { disconnect = reason }
      do {
        try await Task.sleep(for: .seconds(min(1 << min(failures, 5), 30)))
      } catch { return }
    }
  }

  private func show(_ session: AgentSession) {
    self.session = session
    failure = session.lastError
    loadError = nil
    if !session.running {
      run = nil
      disconnect = nil
    } else if let active = session.activeRun {
      run = AgentRun(active.value1)
    } else if run == nil {
      run = AgentRun()
    }
  }

  /// Applies the run's events until it ends. Returns whether it did. Any
  /// event clears the attach loop's `failures` and the disconnect.
  private func stream(failures: inout Int) async throws -> Bool {
    for try await event in try await client.agentEvents(sessionID: sessionID) {
      try Task.checkCancellation()
      failures = 0
      disconnect = nil
      switch event {
      case .snapshot(let snapshot):
        // A run that ended before the stream opened left its outcome in the session.
        guard snapshot.running else {
          run = nil
          return true
        }
        if let activeRun = snapshot.activeRun { run = AgentRun(activeRun) }
      case .runCompleted(let completed):
        let message = completed.message
        if session?.messages.contains(where: { $0.id == message.id }) == false {
          session?.messages.append(message)
        }
        run = nil
        failure = nil
      case .runFailed(let failed):
        run = nil
        failure = failed.error
      case .runCancelled:
        run = nil
      default:
        run?.apply(event)
      }
      if event.isTerminal { return true }
    }
    return false
  }
}
