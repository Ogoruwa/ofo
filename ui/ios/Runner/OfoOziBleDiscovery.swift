import Foundation

#if canImport(CoreBluetooth)
import CoreBluetooth

/// Discovery-only CoreBluetooth scanner and advertiser for nearby Ọfọ Ozi nodes.
///
/// Uses the deterministic service UUID `4ea31a4e-70b1-4371-8eb0-2b2e7de9d456`
/// (see `docs/wire-protocol.md`). Emits compact `"addr|label|open"` hints for
/// Rust's `WarmDiscoveryCache` via `inject_discovered_endpoint`.
/// BLE is strictly a discovery hint; Noise over TCP remains the authenticated transport.
final class OfoOziBleDiscovery: NSObject, CBCentralManagerDelegate, CBPeripheralManagerDelegate {
    static let serviceUUID = CBUUID(string: "4ea31a4e-70b1-4371-8eb0-2b2e7de9d456")

    private var centralManager: CBCentralManager?
    private var peripheralManager: CBPeripheralManager?
    private var wantScan = false
    private var pendingAdvertisement: String?
    private let onEndpointDiscovered: (_ addr: String, _ label: String, _ pairingOpen: Bool) -> Void

    init(
        onEndpointDiscovered: @escaping (_ addr: String, _ label: String, _ pairingOpen: Bool) -> Void
    ) {
        self.onEndpointDiscovered = onEndpointDiscovered
        super.init()
    }

    var isSupported: Bool {
        guard let central = centralManager else { return false }
        return central.state == .poweredOn
    }

    func startScan() -> Bool {
        wantScan = true
        if centralManager == nil {
            centralManager = CBCentralManager(delegate: self, queue: nil)
            return true
        }
        if centralManager?.state == .poweredOn {
            centralManager?.scanForPeripherals(
                withServices: [Self.serviceUUID],
                options: [CBCentralManagerScanOptionAllowDuplicatesKey: false]
            )
            return true
        }
        return false
    }

    func stopScan() {
        wantScan = false
        centralManager?.stopScan()
    }

    func startAdvertising(addr: String, label: String, pairingOpen: Bool) -> Bool {
        let state = pairingOpen ? "open" : "closed"
        let trimmedLabel = String(label.prefix(8))
        pendingAdvertisement = "\(addr)|\(trimmedLabel)|\(state)"
        if peripheralManager == nil {
            peripheralManager = CBPeripheralManager(delegate: self, queue: nil)
            return true
        }
        if peripheralManager?.state == .poweredOn {
            applyAdvertisement()
            return true
        }
        return false
    }

    func stopAdvertising() {
        pendingAdvertisement = nil
        peripheralManager?.stopAdvertising()
    }

    private func applyAdvertisement() {
        guard let manager = peripheralManager, let payload = pendingAdvertisement else { return }
        manager.stopAdvertising()
        // iOS restricts background/local-name advertising, so keep payload compact.
        manager.startAdvertising([
            CBAdvertisementDataServiceUUIDsKey: [Self.serviceUUID],
            CBAdvertisementDataLocalNameKey: payload,
        ])
    }

    // MARK: - CBCentralManagerDelegate

    func centralManagerDidUpdateState(_ central: CBCentralManager) {
        if central.state == .poweredOn && wantScan {
            central.scanForPeripherals(
                withServices: [Self.serviceUUID],
                options: [CBCentralManagerScanOptionAllowDuplicatesKey: false]
            )
        }
    }

    func centralManager(
        _ central: CBCentralManager,
        didDiscover peripheral: CBPeripheral,
        advertisementData: [String: Any],
        rssi RSSI: NSNumber
    ) {
        let rawPayload: String?
        if let serviceData = advertisementData[CBAdvertisementDataServiceDataKey] as? [CBUUID: Data],
           let bytes = serviceData[Self.serviceUUID] {
            rawPayload = String(data: bytes, encoding: .utf8)
        } else {
            rawPayload = advertisementData[CBAdvertisementDataLocalNameKey] as? String
        }
        guard let payload = rawPayload else { return }
        let parts = payload.split(separator: "|", omittingEmptySubsequences: false).map(String.init)
        guard let addr = parts.first?.trimmingCharacters(in: .whitespaces), !addr.isEmpty else {
            return
        }
        let label = parts.count > 1 ? parts[1].trimmingCharacters(in: .whitespaces) : ""
        let pairingOpen = parts.count > 2 && parts[2].trimmingCharacters(in: .whitespaces) == "open"
        onEndpointDiscovered(addr, label, pairingOpen)
    }

    // MARK: - CBPeripheralManagerDelegate

    func peripheralManagerDidUpdateState(_ peripheral: CBPeripheralManager) {
        if peripheral.state == .poweredOn && pendingAdvertisement != nil {
            applyAdvertisement()
        }
    }
}
#endif
