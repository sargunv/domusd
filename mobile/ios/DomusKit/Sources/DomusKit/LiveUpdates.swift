import Foundation
import Synchronization

/// What the kernel's change feed reports.
public enum LiveUpdate: Sendable, Equatable {
  /// The socket opened. After a reconnect, events may have been missed.
  case connected
  /// The kernel recorded an event; cached state may be stale.
  case changed
  /// The socket closed; it reconnects with backoff.
  case disconnected
}

extension KernelClient {
  /// Follows `GET /api/v1/ws`, reconnecting with exponential backoff until the
  /// consuming task is cancelled.
  ///
  /// The feed's messages are kernel events; like the web console, the app only
  /// treats them as a signal to refetch.
  public func liveUpdates() -> AsyncStream<LiveUpdate> {
    let request = liveRequest()
    let onUnauthorized = onUnauthorized
    return AsyncStream { continuation in
      let task = Task {
        var attempt = 0
        while !Task.isCancelled {
          let socket = URLSession.shared.webSocketTask(with: request)
          socket.resume()
          do {
            try await withTaskCancellationHandler {
              try Task.checkCancellation()
              // The kernel only writes when something happens, so a pong is
              // what confirms the upgrade.
              try await socket.ping()
              attempt = 0
              continuation.yield(.connected)
              try await withThrowingTaskGroup { group in
                group.addTask {
                  while true {
                    _ = try await socket.receive()
                    continuation.yield(.changed)
                  }
                }
                // Keep pinging, so a connection that died without closing
                // fails here and reconnects instead of waiting forever.
                group.addTask {
                  while true {
                    try await Task.sleep(for: .seconds(30))
                    try await socket.ping()
                  }
                }
                do {
                  try await group.next()
                } catch {
                  // Unblock the other child before the group waits for it.
                  socket.cancel(with: .goingAway, reason: nil)
                  throw error
                }
              }
            } onCancel: {
              socket.cancel(with: .goingAway, reason: nil)
            }
          } catch {
            if (socket.response as? HTTPURLResponse)?.statusCode == 401 { onUnauthorized?() }
          }
          socket.cancel()
          if Task.isCancelled { break }
          continuation.yield(.disconnected)
          let delay = min(30, 1 << min(attempt, 5))
          attempt += 1
          try? await Task.sleep(for: .seconds(delay))
        }
        continuation.finish()
      }
      continuation.onTermination = { _ in task.cancel() }
    }
  }
}

extension URLSessionWebSocketTask {
  /// Sends a ping and waits for the pong, closing the socket if none arrives
  /// within `timeout`.
  fileprivate func ping(timeout: Duration = .seconds(10)) async throws {
    let watchdog = Task { [self] in
      try await Task.sleep(for: timeout)
      cancel(with: .goingAway, reason: nil)
    }
    defer { watchdog.cancel() }
    try await withCheckedThrowingContinuation {
      (continuation: CheckedContinuation<Void, any Error>) in
      // The handler can run more than once, as when the socket is cancelled
      // while a pong is due; a second resume would trap.
      let pending = Mutex(Optional(continuation))
      sendPing { error in
        guard let continuation = pending.withLock({ $0.take() }) else { return }
        if let error { continuation.resume(throwing: error) } else { continuation.resume() }
      }
    }
  }
}
