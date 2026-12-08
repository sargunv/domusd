import Foundation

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
    return AsyncStream { continuation in
      let task = Task {
        var attempt = 0
        while !Task.isCancelled {
          let socket = URLSession.shared.webSocketTask(with: request)
          socket.resume()
          do {
            try await withTaskCancellationHandler {
              // The kernel only writes when something happens, so a pong is
              // what confirms the upgrade.
              try await socket.ping()
              attempt = 0
              continuation.yield(.connected)
              while true {
                _ = try await socket.receive()
                continuation.yield(.changed)
              }
            } onCancel: {
              socket.cancel(with: .goingAway, reason: nil)
            }
          } catch {}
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
  fileprivate func ping() async throws {
    try await withCheckedThrowingContinuation {
      (continuation: CheckedContinuation<Void, any Error>) in
      sendPing { error in
        if let error { continuation.resume(throwing: error) } else { continuation.resume() }
      }
    }
  }
}
