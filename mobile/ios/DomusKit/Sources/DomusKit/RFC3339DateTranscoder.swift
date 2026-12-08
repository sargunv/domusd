import Foundation
import OpenAPIRuntime

/// Reads RFC 3339 timestamps with or without fractional seconds.
///
/// The kernel writes fractional seconds only when they are non-zero
/// (`2026-01-01T12:00:00.123456Z`, `2026-01-01T12:00:00Z`). The runtime's
/// `.iso8601` transcoder rejects the first and `.iso8601WithFractionalSeconds`
/// rejects the second.
public struct RFC3339DateTranscoder: DateTranscoder {
  private static let fractional = Date.ISO8601FormatStyle(includingFractionalSeconds: true)
  private static let whole = Date.ISO8601FormatStyle()

  public init() {}

  public func encode(_ date: Date) throws -> String {
    Self.fractional.format(date)
  }

  public func decode(_ string: String) throws -> Date {
    if let date = try? Self.fractional.parse(string) {
      return date
    }
    if let date = try? Self.whole.parse(string) {
      return date
    }
    throw DecodingError.dataCorrupted(
      .init(codingPath: [], debugDescription: "Expected an RFC 3339 timestamp, got \(string)")
    )
  }
}

extension DateTranscoder where Self == RFC3339DateTranscoder {
  /// RFC 3339 timestamps with optional fractional seconds.
  public static var rfc3339: Self { RFC3339DateTranscoder() }
}

extension JSONDecoder {
  /// A decoder that reads kernel JSON outside the generated client, such as
  /// server-sent events.
  public static var kernel: JSONDecoder {
    let decoder = JSONDecoder()
    let transcoder = RFC3339DateTranscoder()
    decoder.dateDecodingStrategy = .custom { decoder in
      try transcoder.decode(decoder.singleValueContainer().decode(String.self))
    }
    return decoder
  }
}
