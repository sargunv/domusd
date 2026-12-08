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
@Observable
final class ChatModel {
  let client: KernelClient
  let sessionID: String
  private(set) var session: AgentSession?
  /// The reply in progress, while a run is going.
  private(set) var run: AgentRun?
  private(set) var isRunning = false
  /// Why the last run or send failed, shown under the transcript.
  private(set) var failure: String?
  private(set) var loadError: String?
  var draft = ""

  /// Called when a run finishes, so the conversation list can refresh.
  @ObservationIgnored var onRunFinished: () async -> Void = {}

  init(client: KernelClient, sessionID: String) {
    self.client = client
    self.sessionID = sessionID
  }

  var messages: [AgentMessage] { session?.messages ?? [] }

  var canSend: Bool {
    !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !isRunning
  }

  func load() async {
    do {
      let session = try await client.agentSession(id: sessionID)
      self.session = session
      failure = session.lastError
      loadError = nil
      if session.running {
        run = session.activeRun.map { AgentRun($0.value1) } ?? AgentRun()
        isRunning = true
        await follow()
      }
    } catch is CancellationError {
      return
    } catch {
      loadError = error.localizedDescription
    }
  }

  func send() async {
    let content = draft.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !content.isEmpty, !isRunning else { return }
    draft = ""
    failure = nil
    isRunning = true
    do {
      let message = try await client.sendAgentMessage(sessionID: sessionID, content: content)
      session?.messages.append(message)
      run = AgentRun()
      await follow()
    } catch {
      isRunning = false
      draft = content
      failure = error.localizedDescription
    }
  }

  func cancel() async {
    try? await client.cancelAgentRun(sessionID: sessionID)
  }

  /// Streams the run until it ends, then settles the transcript.
  private func follow() async {
    defer {
      isRunning = false
      run = nil
    }
    do {
      for try await event in try await client.agentEvents(sessionID: sessionID) {
        switch event {
        case .snapshot(let snapshot):
          if !snapshot.running {
            // The run ended before the stream opened; its outcome is in the session.
            if let session = try? await client.agentSession(id: sessionID) {
              self.session = session
            }
            failure = snapshot.lastError
            break
          }
          if let activeRun = snapshot.activeRun { run = AgentRun(activeRun) }
        case .runCompleted(let completed):
          let message = completed.message
          if session?.messages.contains(where: { $0.id == message.id }) == false {
            session?.messages.append(message)
          }
          failure = nil
        case .runFailed(let failed):
          failure = failed.error
        case .runCancelled:
          break
        default:
          run?.apply(event)
        }
        if event.isTerminal { break }
      }
    } catch is CancellationError {
      return
    } catch {
      failure = error.localizedDescription
    }
    await onRunFinished()
  }
}
