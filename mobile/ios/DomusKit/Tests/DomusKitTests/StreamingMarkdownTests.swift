import Testing

@testable import DomusKit

struct StreamingMarkdownTests {
  @Test(arguments: [
    // Complete text is untouched.
    ("The **lamp** is on.", "The **lamp** is on."),
    ("- one\n- two", "- one\n- two"),
    // Open spans close.
    ("Turn on **the lam", "Turn on **the lam**"),
    ("Turn on **the lamp ", "Turn on **the lamp**"),
    ("It's *very", "It's *very*"),
    ("Run `domusctl ch", "Run `domusctl ch`"),
    ("```sh\ndomusctl check", "```sh\ndomusctl check\n```"),
    // Markers with nothing after them yet go.
    ("Turn on **", "Turn on"),
    ("Turn on *", "Turn on"),
    ("**Lamp** and *", "**Lamp** and"),
    // List bullets aren't emphasis.
    ("Lights on:\n* Lamp", "Lights on:\n* Lamp"),
    ("* ", "* "),
    // Only the last paragraph can be open.
    ("**Done**.\n\nNext, **turn", "**Done**.\n\nNext, **turn**"),
    ("```\na ** b\n```\nThen **x", "```\na ** b\n```\nThen **x**"),
  ])
  func balancesOpenSpans(partial: String, expected: String) {
    #expect(StreamingMarkdown.balanced(partial) == expected)
  }
}
