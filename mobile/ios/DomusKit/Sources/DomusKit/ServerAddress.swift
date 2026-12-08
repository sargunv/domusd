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
    // The resolver reads IPv4 the way `inet_aton` does, so `0x7f000001`,
    // `2130706433`, and `127.1` are all loopback: classify by the address.
    var address = in_addr()
    if inet_aton(host, &address) != 0 {
      let ip = UInt32(bigEndian: address.s_addr)
      let a = ip >> 24
      let b = ip >> 16 & 0xff
      return a == 127 || a == 10 || (a == 172 && (16...31).contains(b))
        || (a == 192 && b == 168) || (a == 169 && b == 254)
    }
    return !host.contains(".") && !host.allSatisfy(\.isNumber)
  }
}
