import Foundation
import Testing

@testable import DomusKit

struct DateTranscoderTests {
  @Test(arguments: [
    ("2026-01-01T12:00:00Z", 1_767_268_800.0),
    ("2026-01-01T12:00:00.5Z", 1_767_268_800.5),
    ("2026-01-01T12:00:00.123456Z", 1_767_268_800.123456),
    ("2026-01-01T12:00:00.123456789Z", 1_767_268_800.123456789),
    ("2026-01-01T13:00:00+01:00", 1_767_268_800.0),
  ])
  func readsKernelTimestamps(string: String, seconds: Double) throws {
    let date = try RFC3339DateTranscoder().decode(string)
    #expect(abs(date.timeIntervalSince1970 - seconds) < 0.001)
  }

  @Test func rejectsGarbage() {
    #expect(throws: DecodingError.self) { try RFC3339DateTranscoder().decode("yesterday") }
  }
}
