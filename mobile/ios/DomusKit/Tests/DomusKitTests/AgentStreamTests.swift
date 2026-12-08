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
      event: snapshot
      data: {"type":"snapshot","running":true}

      : keep-alive

      event: run_started
      data: {"type":"run_started","session_id":"6f1c","started_at":"2026-01-01T12:00:00.5Z"}

      event: thinking_delta
      data: {"type":"thinking_delta","text":"Checking "}

      event: tool_call_started
      data: {"type":"tool_call_started","id":"t1","tool":"list_entities","arguments":{}}

      event: tool_call_finished
      data: {"type":"tool_call_finished","id":"t1","tool":"list_entities","ok":true,"result":"[]"}

      event: text_delta
      data: {"type":"text_delta","text":"All quiet."}

      event: run_failed
      data: {"type":"run_failed","error":"No model configured"}


      """
    #expect(
      try await events(body) == [
        .snapshot(.init(_type: .snapshot, running: true)),
        .runStarted(
          .init(
            _type: .runStarted, sessionId: "6f1c",
            startedAt: Date(timeIntervalSince1970: 1_767_268_800.5))),
        .thinkingDelta(.init(_type: .thinkingDelta, text: "Checking ")),
        .toolCallStarted(
          .init(_type: .toolCallStarted, id: "t1", tool: "list_entities", arguments: .init())),
        .toolCallFinished(
          .init(_type: .toolCallFinished, id: "t1", tool: "list_entities", ok: true, result: "[]")),
        .textDelta(.init(_type: .textDelta, text: "All quiet.")),
        .runFailed(.init(_type: .runFailed, error: "No model configured")),
      ])
  }

  @Test func decodesACompletedMessageWithParts() async throws {
    let body = """
      event: run_completed
      data: {"type":"run_completed","message":{"id":"m1","role":"assistant","content":"Done.","thinking":"","tool_calls":[],"parts":[{"type":"reasoning","text":"Hmm"},{"type":"tool_call","id":"t1","tool":"set","arguments":{"on":true},"status":"ok","result":"ok"},{"type":"text","text":"Done."}],"created_at":"2026-01-01T12:00:00.123456Z"}}


      """
    let decoded = try await events(body, size: 64)
    guard case .runCompleted(let completed) = try #require(decoded.first) else {
      Issue.record("Expected run_completed, got \(decoded)")
      return
    }
    let message = completed.message
    #expect(message.content == "Done.")
    #expect(
      message.parts == [
        .reasoning(.init(_type: .reasoning, text: "Hmm")),
        .toolCall(
          .init(
            _type: .toolCall, id: "t1", tool: "set",
            arguments: .init(additionalProperties: ["on": true]), status: .ok, result: "ok")),
        .text(.init(_type: .text, text: "Done.")),
      ])
    #expect(message.createdAt == Date(timeIntervalSince1970: 1_767_268_800.123456))
    #expect(decoded.first?.isTerminal == true)
  }
}

struct AgentRunTests {
  @Test func foldsDeltasAndToolCallsInOrder() {
    var run = AgentRun()
    for event: AgentStreamEvent in [
      .runStarted(.init(_type: .runStarted, sessionId: "s", startedAt: .now)),
      .thinkingDelta(.init(_type: .thinkingDelta, text: "Look")),
      .thinkingDelta(.init(_type: .thinkingDelta, text: "ing")),
      .toolCallStarted(
        .init(
          _type: .toolCallStarted, id: "t1", tool: "list_entities",
          arguments: .init(additionalProperties: ["area": "kitchen"]))),
      .textDelta(.init(_type: .textDelta, text: "Two ")),
      .textDelta(.init(_type: .textDelta, text: "lights are on.")),
      .toolCallFinished(
        .init(_type: .toolCallFinished, id: "t1", tool: "list_entities", ok: false, result: "boom")),
      .toolCallFinished(
        .init(_type: .toolCallFinished, id: "t2", tool: "set", ok: true, result: "ok")),
    ] {
      run.apply(event)
    }
    #expect(
      run.parts == [
        .reasoning(.init(_type: .reasoning, text: "Looking")),
        .toolCall(
          .init(
            _type: .toolCall, id: "t1", tool: "list_entities",
            arguments: .init(additionalProperties: ["area": "kitchen"]), status: .error,
            result: "boom")),
        .text(.init(_type: .text, text: "Two lights are on.")),
        .toolCall(
          .init(
            _type: .toolCall, id: "t2", tool: "set", arguments: .init(), status: .ok,
            result: "ok")),
      ])
  }
}
