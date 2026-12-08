import Foundation
import Testing

@testable import DomusKit

struct AgentStreamTests {
  /// Splits a body into chunks at awkward places, as the network does.
  private func chunks(_ body: String, size: Int) -> AsyncStream<ArraySlice<UInt8>> {
    let bytes = Array(body.utf8)
    return AsyncStream { continuation in
      for start in stride(from: 0, to: bytes.count, by: size) {
        continuation.yield(bytes[start..<min(start + size, bytes.count)])
      }
      continuation.finish()
    }
  }

  private func events(_ body: String, size: Int = 7) async throws -> [AgentStreamEvent] {
    var events: [AgentStreamEvent] = []
    for try await event in AgentStreamEvent.decode(chunks(body, size: size)) {
      events.append(event)
    }
    return events
  }

  @Test func decodesARunAcrossChunksAndKeepAlives() async throws {
    let body = """
      data: {"type":"snapshot","running":true}

      : keep-alive

      data: {"type":"run_started","session_id":"6f1c","started_at":"2026-01-01T12:00:00.5Z"}

      data: {"type":"thinking_delta","text":"Checking "}

      data: {"type":"tool_call_started","id":"t1","tool":"list_entities","arguments":{}}

      data: {"type":"tool_call_finished","id":"t1","tool":"list_entities","ok":true,"result":"[]"}

      data: {"type":"text_delta","text":"All quiet."}

      data: {"type":"run_failed","error":"No model configured"}


      """
    #expect(
      try await events(body) == [
        .snapshot(running: true, activeRun: nil, lastError: nil),
        .runStarted,
        .thinkingDelta("Checking "),
        .toolCallStarted(id: "t1", tool: "list_entities"),
        .toolCallFinished(id: "t1", tool: "list_entities", ok: true, result: "[]"),
        .textDelta("All quiet."),
        .runFailed("No model configured"),
      ])
  }

  @Test func decodesACompletedMessageWithParts() async throws {
    let body = """
      data: {"type":"run_completed","message":{"id":"m1","role":"assistant","content":"Done.","thinking":"","tool_calls":[],"parts":[{"type":"reasoning","text":"Hmm"},{"type":"tool_call","id":"t1","tool":"set","arguments":{"on":true},"status":"ok","result":"ok"},{"type":"text","text":"Done."},{"type":"image","url":"x"}],"created_at":"2026-01-01T12:00:00.123456Z"}}


      """
    let decoded = try await events(body, size: 64)
    guard case .runCompleted(let message) = try #require(decoded.first) else {
      Issue.record("Expected run_completed, got \(decoded)")
      return
    }
    #expect(message.content == "Done.")
    #expect(
      message.parts == [
        .reasoning("Hmm"),
        .toolCall(
          .init(
            id: "t1", tool: "set", arguments: try .init(unvalidatedValue: ["on": true]),
            status: .ok, result: "ok")
        ),
        .text("Done."),
        .unknown("image"),
      ])
    #expect(message.createdAt == Date(timeIntervalSince1970: 1_767_268_800.123456))
  }

  @Test func unknownEventsDoNotEndTheStream() async throws {
    let body = """
      data: {"type":"something_new","x":1}

      data: {"type":"run_cancelled"}


      """
    #expect(try await events(body) == [.unknown("something_new"), .runCancelled])
  }
}

struct AgentRunTests {
  @Test func foldsDeltasAndToolCallsInOrder() {
    var run = AgentRun()
    for event: AgentStreamEvent in [
      .runStarted,
      .thinkingDelta("Look"),
      .thinkingDelta("ing"),
      .toolCallStarted(id: "t1", tool: "list_entities"),
      .textDelta("Two "),
      .textDelta("lights are on."),
      .toolCallFinished(id: "t1", tool: "list_entities", ok: false, result: "boom"),
      .toolCallFinished(id: "t2", tool: "set", ok: true, result: "ok"),
    ] {
      run.apply(event)
    }
    #expect(
      run.parts == [
        .reasoning("Looking"),
        .toolCall(.init(id: "t1", tool: "list_entities", status: .error, result: "boom")),
        .text("Two lights are on."),
        .toolCall(.init(id: "t2", tool: "set", status: .ok, result: "ok")),
      ])
  }
}
