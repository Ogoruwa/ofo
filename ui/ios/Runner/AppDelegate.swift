import Flutter
import LocalAuthentication
import Network
import Security
import UIKit
import UniformTypeIdentifiers

@_silgen_name("ofo_trigger_local_halt")
private func ofoTriggerLocalHalt()

@_silgen_name("ofo_complete_local_unlock")
private func ofoCompleteLocalUnlock(_ ptr: UnsafePointer<UInt8>?, _ len: Int) -> UInt8

@_silgen_name("ofo_inject_discovered_endpoint")
private func ofoInjectDiscoveredEndpoint(
  _ addr: UnsafePointer<UInt8>?,
  _ addrLen: Int,
  _ label: UnsafePointer<UInt8>?,
  _ labelLen: Int,
  _ pairingOpen: UInt8
) -> UInt8

/// Callable from App Intents, Control Center controls, or Action Button shortcuts so
/// Tier 9 Halt engages without waking Flutter.
@objc(OfoLocalBridge)
public class OfoLocalBridge: NSObject {
  @objc public static func triggerLocalHalt() {
    ofoTriggerLocalHalt()
  }
}

/// Wraps a one-time Rust unlock challenge in a biometry-protected Keychain item and unwraps it
/// only after LAContext user presence, handing the proof bytes directly to Rust.
enum OfoLocalAuth {
  private static let service = "org.ofo.ozi.unlock"
  private static let account = "challenge"

  static func prepare(challengeHex: String) -> Bool {
    guard let data = challengeHex.data(using: .utf8), data.count <= 128 else {
      return false
    }
    let query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
    ]
    SecItemDelete(query as CFDictionary)
    var error: Unmanaged<CFError>?
    guard
      let access = SecAccessControlCreateWithFlags(
        nil,
        kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
        .biometryCurrentSet,
        &error
      )
    else {
      return false
    }
    let attrs: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
      kSecValueData as String: data,
      kSecAttrAccessControl as String: access,
    ]
    return SecItemAdd(attrs as CFDictionary, nil) == errSecSuccess
  }

  static func unlock(completion: @escaping (Bool) -> Void) {
    let context = LAContext()
    context.localizedReason = "Unlock Ofo"
    let query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
      kSecReturnData as String: true,
      kSecUseAuthenticationContext as String: context,
    ]
    var item: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &item)
    guard status == errSecSuccess, let data = item as? Data else {
      completion(false)
      return
    }
    var bytes = [UInt8](data)
    let verified: Bool = bytes.withUnsafeBufferPointer { buffer in
      ofoCompleteLocalUnlock(buffer.baseAddress, buffer.count) == 1
    }
    if !bytes.isEmpty {
      memset(&bytes, 0, bytes.count)
    }
    let deleteQuery: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
    ]
    SecItemDelete(deleteQuery as CFDictionary)
    completion(verified)
  }
}

/// Swift NWBrowser-based `_ofo._tcp` discovery feeding Rust `WarmDiscoveryCache` directly,
/// avoiding Apple's restricted multicast entitlement.
final class OfoDiscoveryBrowser {
  private var browser: NWBrowser?
  private var connections: [ObjectIdentifier: NWConnection] = [:]
  private var labels: [ObjectIdentifier: String] = [:]

  func start() {
    stop()
    let params = NWParameters.tcp
    params.includePeerToPeer = true
    let browser = NWBrowser(
      for: .bonjour(type: "_ofo._tcp", domain: nil),
      using: params
    )
    browser.browseResultsChangedHandler = { [weak self] results, _ in
      for result in results {
        self?.resolve(result)
      }
    }
    browser.start(queue: .main)
    self.browser = browser
  }

  func stop() {
    browser?.cancel()
    browser = nil
    for connection in connections.values {
      connection.cancel()
    }
    connections.removeAll()
    labels.removeAll()
  }

  private func resolve(_ result: NWBrowser.Result) {
    guard case let .service(name, _, _, _) = result.endpoint else {
      return
    }
    let connection = NWConnection(to: result.endpoint, using: .tcp)
    let id = ObjectIdentifier(connection)
    connections[id] = connection
    labels[id] = name
    connection.stateUpdateHandler = { [weak self] state in
      guard let self else { return }
      switch state {
      case .ready:
        if case let .hostPort(host, port)? = connection.currentPath?.remoteEndpoint {
          let addr = "\(host):\(port.rawValue)"
          let label = self.labels[id] ?? name
          self.inject(addr: addr, label: label)
        }
        connection.cancel()
        self.connections.removeValue(forKey: id)
        self.labels.removeValue(forKey: id)
      case .failed, .cancelled:
        connection.cancel()
        self.connections.removeValue(forKey: id)
        self.labels.removeValue(forKey: id)
      default:
        break
      }
    }
    connection.start(queue: .main)
  }

  private func inject(addr: String, label: String) {
    let addrBytes = Array(addr.utf8)
    let labelBytes = Array(label.utf8)
    addrBytes.withUnsafeBufferPointer { addrBuffer in
      labelBytes.withUnsafeBufferPointer { labelBuffer in
        _ = ofoInjectDiscoveredEndpoint(
          addrBuffer.baseAddress,
          addrBytes.count,
          labelBuffer.baseAddress,
          labelBytes.count,
          0
        )
      }
    }
  }
}

@main
@objc class AppDelegate: FlutterAppDelegate, FlutterImplicitEngineDelegate, UIDocumentPickerDelegate {
  private let discovery = OfoDiscoveryBrowser()
  private var bleDiscovery: OfoOziBleDiscovery?
  private var bleChannel: FlutterMethodChannel?
  private var pendingVoicePackResult: FlutterResult?

  override func application(
    _ application: UIApplication,
    didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
  ) -> Bool {
    return super.application(application, didFinishLaunchingWithOptions: launchOptions)
  }

  func didInitializeImplicitFlutterEngine(_ engineBridge: FlutterImplicitEngineBridge) {
    GeneratedPluginRegistrant.register(with: engineBridge.pluginRegistry)
    if #available(iOS 13.0, *) {
      OfoOziKeychainEnvelope.registerWithRust()
    }
    let registrar = engineBridge.pluginRegistry.registrar(forPlugin: "OfoNativeChannels")

    let ble = FlutterMethodChannel(
      name: "org.ofo.ofo_ozi/ble",
      binaryMessenger: registrar.messenger()
    )
    self.bleChannel = ble
    let bleScanner = OfoOziBleDiscovery { [weak self] addr, label, pairingOpen in
      let addrBytes = Array(addr.utf8)
      let labelBytes = Array(label.utf8)
      addrBytes.withUnsafeBufferPointer { addrBuffer in
        labelBytes.withUnsafeBufferPointer { labelBuffer in
          _ = ofoInjectDiscoveredEndpoint(
            addrBuffer.baseAddress,
            addrBytes.count,
            labelBuffer.baseAddress,
            labelBytes.count,
            pairingOpen ? 1 : 0
          )
        }
      }
      DispatchQueue.main.async {
        self?.bleChannel?.invokeMethod(
          "onEndpointDiscovered",
          arguments: ["addr": addr, "label": label, "pairingOpen": pairingOpen]
        )
      }
    }
    self.bleDiscovery = bleScanner
    ble.setMethodCallHandler { [weak self] call, result in
      guard let self else {
        result(false)
        return
      }
      switch call.method {
      case "isSupported":
        result(self.bleDiscovery?.isSupported ?? false)
      case "hasScanPermission":
        result(true)
      case "hasAdvertisePermission":
        result(true)
      case "requiresLocationForScan":
        result(false)
      case "requestPermissions":
        result(self.bleDiscovery?.startScan() ?? false)
      case "startScan":
        result(self.bleDiscovery?.startScan() ?? false)
      case "stopScan":
        self.bleDiscovery?.stopScan()
        result(true)
      case "startAdvertising":
        let args = call.arguments as? [String: Any]
        let addr = args?["addr"] as? String ?? ""
        let label = args?["label"] as? String ?? ""
        let pairingOpen = args?["pairingOpen"] as? Bool ?? false
        result(self.bleDiscovery?.startAdvertising(addr: addr, label: label, pairingOpen: pairingOpen) ?? false)
      case "stopAdvertising":
        self.bleDiscovery?.stopAdvertising()
        result(true)
      default:
        result(FlutterMethodNotImplemented)
      }
    }

    let systemChannel = FlutterMethodChannel(
      name: "org.ofo.ofo_ozi/system",
      binaryMessenger: registrar.messenger()
    )
    systemChannel.setMethodCallHandler { [weak self] call, result in
      switch call.method {
      case "openAppSettings":
        guard let url = URL(string: UIApplication.openSettingsURLString) else {
          result(false)
          return
        }
        DispatchQueue.main.async {
          UIApplication.shared.open(url, options: [:]) { ok in
            result(ok)
          }
        }
      case "pickVoicePack":
        DispatchQueue.main.async {
          self?.presentVoicePackPicker(result: result)
        }
      default:
        result(FlutterMethodNotImplemented)
      }
    }

    let authChannel = FlutterMethodChannel(
      name: "org.ofo.ofo_ozi/local_auth",
      binaryMessenger: registrar.messenger()
    )
    authChannel.setMethodCallHandler { call, result in
      DispatchQueue.main.async {
        switch call.method {
        case "prepare":
          let challenge = (call.arguments as? [String: Any])?["challenge"] as? String ?? ""
          result(challenge.isEmpty ? false : OfoLocalAuth.prepare(challengeHex: challenge))
        case "unlock":
          OfoLocalAuth.unlock { ok in
            DispatchQueue.main.async { result(ok) }
          }
        default:
          result(FlutterMethodNotImplemented)
        }
      }
    }

    let discoveryChannel = FlutterMethodChannel(
      name: "org.ofo.ofo_ozi/discovery",
      binaryMessenger: registrar.messenger()
    )
    discoveryChannel.setMethodCallHandler { [weak self] call, result in
      switch call.method {
      case "start":
        self?.discovery.start()
        result(nil)
      case "stop":
        self?.discovery.stop()
        result(nil)
      default:
        result(FlutterMethodNotImplemented)
      }
    }
  }

  private func presentVoicePackPicker(result: @escaping FlutterResult) {
    guard pendingVoicePackResult == nil else {
      result(FlutterError(code: "picker_busy", message: "A file picker is already open.", details: nil))
      return
    }
    guard let root = window?.rootViewController else {
      result(nil)
      return
    }
    pendingVoicePackResult = result
    let types: [UTType] = [.zip, .archive]
    let picker = UIDocumentPickerViewController(forOpeningContentTypes: types, asCopy: true)
    picker.delegate = self
    picker.allowsMultipleSelection = false
    root.present(picker, animated: true)
  }

  func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
    let pending = pendingVoicePackResult
    pendingVoicePackResult = nil
    pending?(urls.first?.path)
  }

  func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
    let pending = pendingVoicePackResult
    pendingVoicePackResult = nil
    pending?(nil)
  }
}
