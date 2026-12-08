import Foundation
import Security

/// Stores one secret per account as a generic password item.
public struct Keychain: Sendable {
  public let service: String

  public init(service: String) {
    self.service = service
  }

  /// A Keychain call that failed for a reason other than a missing item.
  public struct Failure: LocalizedError {
    public var status: OSStatus

    public var errorDescription: String? {
      SecCopyErrorMessageString(status, nil) as String?
        ?? String(localized: "Keychain error \(status).")
    }
  }

  /// The saved secret, or `nil` when there is none.
  public func read(account: String) throws -> String? {
    var query = baseQuery(account: account)
    query[kSecReturnData as String] = true
    query[kSecMatchLimit as String] = kSecMatchLimitOne
    var result: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &result)
    if status == errSecItemNotFound { return nil }
    try check(status)
    return (result as? Data).flatMap { String(data: $0, encoding: .utf8) }
  }

  public func save(_ value: String, account: String) throws {
    let data = Data(value.utf8)
    let status = SecItemUpdate(
      baseQuery(account: account) as CFDictionary,
      [kSecValueData as String: data] as CFDictionary
    )
    if status == errSecItemNotFound {
      var item = baseQuery(account: account)
      item[kSecValueData as String] = data
      item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
      try check(SecItemAdd(item as CFDictionary, nil))
    } else {
      try check(status)
    }
  }

  /// Deletes the secret. Succeeds when there was none.
  public func delete(account: String) throws {
    let status = SecItemDelete(baseQuery(account: account) as CFDictionary)
    if status == errSecItemNotFound { return }
    try check(status)
  }

  private func baseQuery(account: String) -> [String: Any] {
    [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
    ]
  }

  private func check(_ status: OSStatus) throws {
    guard status == errSecSuccess else { throw Failure(status: status) }
  }
}
