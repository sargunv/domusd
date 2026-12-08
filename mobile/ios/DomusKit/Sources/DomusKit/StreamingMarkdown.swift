import Foundation

/// Markdown that's still arriving, made safe to render on every update.
///
/// A reply streams in a few characters at a time, so it often stops inside a
/// span: `Turn on **the lam`. Rendered as is, the opening `**` shows as text
/// until its closer arrives. ``balanced(_:)`` closes the spans left open in
/// the last paragraph, and drops a marker that has nothing after it yet.
public enum StreamingMarkdown {
  public static func balanced(_ text: String) -> String {
    // An open code fence: close it, and leave the code alone.
    if text.occurrences(of: "```") % 2 == 1 {
      return text.hasSuffix("\n") ? text + "```" : text + "\n```"
    }
    // Inline spans don't cross paragraphs or fences, so only the last
    // paragraph after the last fence can have one open.
    let paragraphStart =
      [
        text.range(of: "\n\n", options: .backwards)?.upperBound,
        text.range(of: "```", options: .backwards)?.upperBound,
      ].compactMap(\.self).max() ?? text.startIndex
    let head = text[..<paragraphStart]
    var paragraph = String(text[paragraphStart...])

    // Inside inline code nothing else is markup.
    if paragraph.occurrences(of: "`") % 2 == 1 {
      return head + paragraph + "`"
    }
    // A closer can't follow whitespace, so trim it before adding one.
    func trimEnd() {
      while paragraph.last?.isWhitespace == true { paragraph.removeLast() }
    }
    func trimmedEndsWith(_ marker: String) -> Bool {
      paragraph.trimmingCharacters(in: .whitespacesAndNewlines).hasSuffix(marker)
    }

    var strong = paragraph.occurrences(of: "**")
    // An opener with nothing after it yet, like `Turn on **`.
    if strong % 2 == 1, trimmedEndsWith("**") {
      trimEnd()
      paragraph.removeLast(2)
      trimEnd()
      strong -= 1
    }
    // Half of a `**` that's still arriving, or an open `*`.
    if paragraph.replacing("**", with: "").emphasisStars % 2 == 1 {
      if trimmedEndsWith("*") {
        trimEnd()
        paragraph.removeLast()
        trimEnd()
      } else {
        trimEnd()
        paragraph += "*"
      }
    }
    if strong % 2 == 1 {
      trimEnd()
      paragraph += "**"
    }
    return head + paragraph
  }
}

extension StringProtocol {
  fileprivate func occurrences(of marker: String) -> Int {
    var count = 0
    var rest = self[...]
    while let range = rest.range(of: marker) {
      count += 1
      rest = rest[range.upperBound...]
    }
    return count
  }

  /// Emphasis stars, not list bullets: a `*` that starts a line and is
  /// followed by a space doesn't count.
  fileprivate var emphasisStars: Int {
    var count = 0
    var atLineStart = true
    var previous: Character?
    for (offset, character) in enumerated() {
      defer {
        if character == "\n" {
          atLineStart = true
        } else if !character.isWhitespace {
          atLineStart = false
        }
        previous = character
      }
      guard character == "*" else { continue }
      let next = dropFirst(offset + 1).first
      if atLineStart, next == " " || next == nil, previous != "*" { continue }
      count += 1
    }
    return count
  }
}
