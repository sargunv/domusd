import DomusKit
import Foundation
import Observation

/// The steward's conversations.
@Observable
final class StewardModel {
  let client: KernelClient
  private(set) var sessions: [AgentSessionSummary] = []
  private(set) var status: AgentStatus?
  private(set) var hasLoaded = false
  private(set) var loadError: String?
  var actionError: String?

  init(client: KernelClient) {
    self.client = client
  }

  func load() async {
    do {
      async let status = client.agentStatus()
      async let sessions = client.agentSessions()
      (self.status, self.sessions) = try await (status, sessions)
      loadError = nil
    } catch is CancellationError {
      return
    } catch {
      loadError = error.localizedDescription
    }
    hasLoaded = true
  }

  /// Starts a conversation and returns its id.
  func create() async -> String? {
    do {
      let session = try await client.createAgentSession()
      await load()
      return session.id
    } catch {
      actionError = String(
        localized: "Couldn't start a conversation. \(error.localizedDescription)")
      return nil
    }
  }

  func delete(_ ids: some Sequence<String>) async {
    for id in ids {
      do {
        try await client.deleteAgentSession(id: id)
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
  private(set) var loadError: String?
  var draft = ""
  /// Changes when the view should attach again: after a send, or to retry.
  private(set) var attachment = 0

  /// Called when the conversation settles with no run going, so the
  /// conversation list can refresh.
  @ObservationIgnored var onRunFinished: () async -> Void = {}
  @ObservationIgnored private var attached: Task<Void, Never>?

  init(client: KernelClient, sessionID: String) {
    self.client = client
    self.sessionID = sessionID
  }

  var messages: [AgentMessage] { session?.messages ?? [] }

  var canSend: Bool {
    session != nil && !isRunning && !isSending
      && !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
  }

  func retry() {
    attachment += 1
  }

  /// Loads the conversation and follows its run, if there is one, until the
  /// run ends or the calling task is cancelled. Waits for an earlier call to
  /// wind down first, so two streams never apply at once.
  func attach() async {
    attached?.cancel()
    let task = Task { [previous = attached] in
      await previous?.value
      await follow()
    }
    attached = task
    await withTaskCancellationHandler {
      await task.value
    } onCancel: {
      task.cancel()
    }
  }

  /// Posts the message. The view attaches to the run it starts.
  func send() async {
    let content = draft.trimmingCharacters(in: .whitespacesAndNewlines)
    guard canSend else { return }
    draft = ""
    failure = nil
    isSending = true
    defer { isSending = false }
    do {
      let message = try await client.sendAgentMessage(sessionID: sessionID, content: content)
      session?.messages.append(message)
      run = AgentRun()
      attachment += 1
    } catch {
      draft = content
      if !(error is CancellationError) { failure = error.localizedDescription }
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

  /// Reloads the session and streams its run until it ends. A stream that
  /// drops early, as when the network changes, reloads and reattaches.
  private func follow() async {
    var failures = 0
    while !Task.isCancelled {
      do {
        let session = try await client.agentSession(id: sessionID)
        try Task.checkCancellation()
        show(session)
        guard session.running else { break }
        if try await stream() {
          // Reload once more for the final transcript and title.
          failures = 0
          continue
        }
        failures += 1
      } catch {
        guard !Task.isCancelled, !(error is CancellationError) else { return }
        failures += 1
        // Give a reconnecting network a few tries before saying so.
        if session == nil {
          loadError = error.localizedDescription
          return
        }
        if failures > 3 {
          failure = error.localizedDescription
          run = nil
          return
        }
      }
      do {
        try await Task.sleep(for: .seconds(min(1 << failures, 30)))
      } catch { return }
    }
    // The list may not know yet that a run ended, or the title it got.
    if !Task.isCancelled { await onRunFinished() }
  }

  private func show(_ session: AgentSession) {
    self.session = session
    failure = session.lastError
    loadError = nil
    if !session.running {
      run = nil
    } else if let active = session.activeRun {
      run = AgentRun(active.value1)
    } else if run == nil {
      run = AgentRun()
    }
  }

  /// Applies the run's events until it ends. Returns whether it did.
  private func stream() async throws -> Bool {
    for try await event in try await client.agentEvents(sessionID: sessionID) {
      try Task.checkCancellation()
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
