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
          // The kernel only writes when something happens and doesn't answer
          // pings, so the delegate's open callback is what confirms the upgrade.
          let observer = OpenObserver { continuation.yield(.connected) }
          let session = URLSession(configuration: .default, delegate: observer, delegateQueue: nil)
          let socket = session.webSocketTask(with: request)
          socket.resume()
          do {
            try await withTaskCancellationHandler {
              while true {
                _ = try await socket.receive()
                attempt = 0
                continuation.yield(.changed)
              }
            } onCancel: {
              socket.cancel(with: .goingAway, reason: nil)
            }
          } catch {
            if observer.didOpen { attempt = 0 }
          }
          session.invalidateAndCancel()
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

private final class OpenObserver: NSObject, URLSessionWebSocketDelegate, @unchecked Sendable {
  private let onOpen: @Sendable () -> Void
  private let lock = NSLock()
  private var opened = false

  init(onOpen: @escaping @Sendable () -> Void) {
    self.onOpen = onOpen
  }

  var didOpen: Bool { lock.withLock { opened } }

  func urlSession(
    _ session: URLSession,
    webSocketTask: URLSessionWebSocketTask,
    didOpenWithProtocol protocol: String?
  ) {
    lock.withLock { opened = true }
    onOpen()
  }
}
