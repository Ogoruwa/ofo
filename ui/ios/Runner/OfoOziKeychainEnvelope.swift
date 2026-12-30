import Foundation

#if canImport(CryptoKit) && canImport(Security)
import CryptoKit
import Security

/// General-purpose OS-native secret envelope backed by the iOS Keychain + `CryptoKit` (AES-256-GCM).
///
/// Mirrors Android's `OfoOziKeystoreEnvelope` wire format:
///   `version (1 byte = 0x01) || iv (12 bytes) || ciphertext || gcm_tag (16 bytes)`
///
/// Zero new dependencies: uses `Security.framework` and `CryptoKit` built into iOS 13+.
@available(iOS 13.0, *)
enum OfoOziKeychainEnvelope {
    private static let service = "org.ofo.ofo_ozi.secret_envelope"
    private static let account = "ofo_ozi_secret_envelope_v1"
    private static let formatVersion: UInt8 = 0x01
    private static let ivLength = 12

    private static func getOrCreateKey() throws -> SymmetricKey {
        if let existing = loadKeyData() {
            return SymmetricKey(data: existing)
        }
        var raw = [UInt8](repeating: 0, count: 32)
        defer { raw.resetBytes(in: 0..<raw.count) }
        let status = SecRandomCopyBytes(kSecRandomDefault, raw.count, &raw)
        guard status == errSecSuccess else {
            throw NSError(domain: NSOSStatusErrorDomain, code: Int(status))
        }
        let data = Data(raw)
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            kSecValueData as String: data,
        ]
        let addStatus = SecItemAdd(query as CFDictionary, nil)
        guard addStatus == errSecSuccess else {
            throw NSError(domain: NSOSStatusErrorDomain, code: Int(addStatus))
        }
        return SymmetricKey(data: data)
    }

    private static func loadKeyData() -> Data? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        guard status == errSecSuccess, let data = item as? Data, data.count == 32 else {
            return nil
        }
        return data
    }

    static func wrap(_ plaintext: Data) throws -> Data {
        let key = try getOrCreateKey()
        let sealed = try AES.GCM.seal(plaintext, using: key)
        guard let combined = sealed.combined else {
            throw NSError(domain: "OfoOziKeychainEnvelope", code: -1)
        }
        var out = Data(capacity: 1 + combined.count)
        out.append(formatVersion)
        out.append(combined)
        return out
    }

    static func unwrap(_ envelope: Data) throws -> Data {
        guard envelope.count > 1 + ivLength + 16, envelope[0] == formatVersion else {
            throw NSError(domain: "OfoOziKeychainEnvelope", code: -2)
        }
        let key = try getOrCreateKey()
        let box = try AES.GCM.SealedBox(combined: envelope.dropFirst())
        return try AES.GCM.open(box, using: key)
    }

    @discardableResult
    static func deleteKey() -> Bool {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        return SecItemDelete(query as CFDictionary) == errSecSuccess
    }

    /// Registers this Keychain envelope with Rust (`ofo_register_secret_envelope`) before `startNode`.
    @discardableResult
    static func registerWithRust() -> Bool {
        let wrapCb: @convention(c) (
            UnsafeMutableRawPointer?,
            UnsafePointer<UInt8>?,
            Int,
            UnsafeMutablePointer<UInt8>?,
            Int,
            UnsafeMutablePointer<Int>?
        ) -> UInt8 = { _, inPtr, inLen, outPtr, outCap, outLen in
            guard let inPtr, let outPtr, let outLen else { return 0 }
            let input = Data(bytes: inPtr, count: inLen)
            guard let wrapped = try? OfoOziKeychainEnvelope.wrap(input), wrapped.count <= outCap else {
                return 0
            }
            wrapped.copyBytes(to: outPtr, count: wrapped.count)
            outLen.pointee = wrapped.count
            return 1
        }

        let unwrapCb: @convention(c) (
            UnsafeMutableRawPointer?,
            UnsafePointer<UInt8>?,
            Int,
            UnsafeMutablePointer<UInt8>?,
            Int,
            UnsafeMutablePointer<Int>?
        ) -> UInt8 = { _, inPtr, inLen, outPtr, outCap, outLen in
            guard let inPtr, let outPtr, let outLen else { return 0 }
            let input = Data(bytes: inPtr, count: inLen)
            guard let plain = try? OfoOziKeychainEnvelope.unwrap(input), plain.count <= outCap else {
                return 0
            }
            plain.copyBytes(to: outPtr, count: plain.count)
            outLen.pointee = plain.count
            return 1
        }

        return ofo_register_secret_envelope(nil, wrapCb, unwrapCb) == 1
    }
}
#endif
