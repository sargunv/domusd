import Foundation

/// Reads a server address the way a user types it.
public enum ServerAddress {
  /// The URL for what the user typed. Without a scheme it's HTTPS, unless the
  /// host is certainly on this device or the local network.
  public static func parse(_ text: String) -> URL? {
    var text = text.trimmingCharacters(in: .whitespacesAndNewlines)
    let hasScheme = text.contains("://")
    while text.hasSuffix("/") { text.removeLast() }
    guard !text.isEmpty else { return nil }
    guard var components = URLComponents(string: hasScheme ? text : "https://" + text),
      let scheme = components.scheme?.lowercased(), ["http", "https"].contains(scheme),
      let host = components.host, !host.isEmpty
    else { return nil }
    components.scheme = hasScheme ? scheme : (isLocal(host) ? "http" : "https")
    return components.url
  }

  /// Loopback, private (RFC 1918) and link-local IP literals, `localhost`,
  /// `.local` names, and single-label names such as `nas`.
  static func isLocal(_ host: String) -> Bool {
    let host = host.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
    if host == "localhost" || host.hasSuffix(".local") { return true }
    if host.contains(":") {
      return host == "::1" || ["fe8", "fe9", "fea", "feb"].contains(where: host.hasPrefix)
    }
    let octets = host.split(separator: ".", omittingEmptySubsequences: false).map { UInt8($0) }
    if octets.count == 4, octets.allSatisfy({ $0 != nil }) {
      let a = octets[0]!
      let b = octets[1]!
      return a == 127 || a == 10 || (a == 172 && (16...31).contains(b))
        || (a == 192 && b == 168) || (a == 169 && b == 254)
    }
    return !host.contains(".") && !host.allSatisfy(\.isNumber)
  }
}
