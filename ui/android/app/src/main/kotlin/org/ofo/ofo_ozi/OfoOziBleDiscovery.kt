package org.ofo.ofo_ozi

import android.Manifest
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothManager
import android.bluetooth.le.AdvertiseCallback
import android.bluetooth.le.AdvertiseData
import android.bluetooth.le.AdvertiseSettings
import android.bluetooth.le.BluetoothLeAdvertiser
import android.bluetooth.le.BluetoothLeScanner
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.ParcelUuid
import android.util.Log
import java.net.Inet4Address
import java.net.NetworkInterface
import java.nio.charset.StandardCharsets

/**
 * Discovery-only BLE scanner and advertiser for nearby Ọfọ Ozi nodes.
 *
 * Uses deterministic service UUID `4ea31a4e-70b1-4371-8eb0-2b2e7de9d456`
 * (see `docs/wire-protocol.md`).
 *
 * Compact binary service-data format (fits legacy 31-byte scan response with 18-byte
 * UUID128 header, leaving 13 bytes of payload):
 *   `[0] = 0x01 (version) | [1..4] = IPv4 | [5..6] = port (BE) | [7] = flags (bit 0: pairingOpen)`
 * Total = 8 bytes (26 bytes on air, well under 31). Optional trailing UTF-8 bytes (up to 5)
 * carry a short label prefix. Also decodes legacy UTF-8 `"addr|label|state"` payloads.
 *
 * BLE is strictly a discovery hint; Noise over TCP remains the authenticated transport.
 */
class OfoOziBleDiscovery(
    private val context: Context,
    private val onEndpointDiscovered: (addr: String, label: String, pairingOpen: Boolean) -> Unit,
) {
    companion object {
        private const val TAG = "OfoOziBle"

        /** Deterministic v4-format UUID derived from `SHA-256("ọfọ._ofo._tcp.local.")[:16]`. */
        val SERVICE_UUID: ParcelUuid =
            ParcelUuid.fromString("4ea31a4e-70b1-4371-8eb0-2b2e7de9d456")

        /** Legacy 31-byte scan response minus 2-byte AD header and 16-byte UUID128 = 13 bytes. */
        private const val MAX_SERVICE_DATA_BYTES = 13
        private const val BINARY_VERSION: Byte = 0x01
        private const val BINARY_HEADER_BYTES = 8
    }

    private var scanner: BluetoothLeScanner? = null
    private var scanning = false
    private var advertiser: BluetoothLeAdvertiser? = null
    private var advertising = false

    private val scanCallback = object : ScanCallback() {
        override fun onScanResult(callbackType: Int, result: ScanResult) {
            val data = result.scanRecord?.getServiceData(SERVICE_UUID) ?: return
            if (data.size >= BINARY_HEADER_BYTES && data[0] == BINARY_VERSION) {
                val ip = "${data[1].toInt() and 0xFF}.${data[2].toInt() and 0xFF}." +
                    "${data[3].toInt() and 0xFF}.${data[4].toInt() and 0xFF}"
                val port = ((data[5].toInt() and 0xFF) shl 8) or (data[6].toInt() and 0xFF)
                val pairingOpen = (data[7].toInt() and 0x01) != 0
                val label = if (data.size > BINARY_HEADER_BYTES) {
                    String(data, BINARY_HEADER_BYTES, data.size - BINARY_HEADER_BYTES, StandardCharsets.UTF_8).trim()
                } else {
                    ""
                }
                if (port > 0) {
                    onEndpointDiscovered("$ip:$port", label, pairingOpen)
                }
                return
            }
            val payload = String(data, StandardCharsets.UTF_8)
            val parts = payload.split("|")
            if (parts.isEmpty() || parts[0].isBlank()) return
            val addr = parts[0].trim()
            val label = parts.getOrNull(1)?.trim().orEmpty()
            val pairingOpen = parts.getOrNull(2)?.trim() == "open"
            onEndpointDiscovered(addr, label, pairingOpen)
        }

        override fun onScanFailed(errorCode: Int) {
            Log.w(TAG, "BLE scan failed with errorCode=$errorCode")
            scanning = false
            scanner = null
        }
    }

    private val advertiseCallback = object : AdvertiseCallback() {
        override fun onStartSuccess(settingsInEffect: AdvertiseSettings?) {
            advertising = true
        }

        override fun onStartFailure(errorCode: Int) {
            Log.w(TAG, "BLE advertise failed with errorCode=$errorCode")
            advertising = false
            advertiser = null
        }
    }

    fun isSupported(): Boolean {
        val adapter = bluetoothAdapter() ?: return false
        return adapter.isEnabled && adapter.bluetoothLeScanner != null
    }

    fun hasScanPermission(): Boolean {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            context.checkSelfPermission(Manifest.permission.BLUETOOTH_SCAN) ==
                PackageManager.PERMISSION_GRANTED
        } else {
            context.checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) ==
                PackageManager.PERMISSION_GRANTED
        }
    }

    fun hasAdvertisePermission(): Boolean {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            context.checkSelfPermission(Manifest.permission.BLUETOOTH_ADVERTISE) ==
                PackageManager.PERMISSION_GRANTED
        } else {
            true
        }
    }

    fun requiredRuntimePermissions(): Array<String> {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            arrayOf(
                Manifest.permission.BLUETOOTH_SCAN,
                Manifest.permission.BLUETOOTH_ADVERTISE,
            )
        } else {
            arrayOf(Manifest.permission.ACCESS_FINE_LOCATION)
        }
    }

    fun startScan(): Boolean {
        if (scanning) return true
        if (!hasScanPermission()) return false
        val leScanner = bluetoothAdapter()?.bluetoothLeScanner ?: return false
        return try {
            val filter = ScanFilter.Builder().setServiceUuid(SERVICE_UUID).build()
            val settings = ScanSettings.Builder()
                .setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY)
                .build()
            leScanner.startScan(listOf(filter), settings, scanCallback)
            scanner = leScanner
            scanning = true
            true
        } catch (_: SecurityException) {
            false
        } catch (_: Throwable) {
            false
        }
    }

    fun stopScan() {
        if (!scanning) return
        try {
            scanner?.stopScan(scanCallback)
        } catch (_: Throwable) {
        } finally {
            scanner = null
            scanning = false
        }
    }

    fun startAdvertising(addr: String, label: String, pairingOpen: Boolean): Boolean {
        if (advertising) {
            stopAdvertising()
        }
        if (!hasAdvertisePermission()) return false
        val leAdvertiser = bluetoothAdapter()?.bluetoothLeAdvertiser ?: return false
        val serviceData = encodeServiceData(addr, label, pairingOpen) ?: run {
            Log.w(TAG, "BLE advertise skipped: could not resolve IPv4 endpoint from '$addr'")
            return false
        }
        return try {
            val settings = AdvertiseSettings.Builder()
                .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_LOW_LATENCY)
                .setTxPowerLevel(AdvertiseSettings.ADVERTISE_TX_POWER_MEDIUM)
                .setConnectable(false)
                .build()
            val data = AdvertiseData.Builder()
                .addServiceUuid(SERVICE_UUID)
                .setIncludeDeviceName(false)
                .build()
            val scanResponse = AdvertiseData.Builder()
                .addServiceData(SERVICE_UUID, serviceData)
                .setIncludeDeviceName(false)
                .build()
            leAdvertiser.startAdvertising(settings, data, scanResponse, advertiseCallback)
            advertiser = leAdvertiser
            advertising = true
            true
        } catch (err: SecurityException) {
            Log.w(TAG, "BLE advertise SecurityException: ${err.message}")
            false
        } catch (err: Throwable) {
            Log.w(TAG, "BLE advertise failed: ${err.message}")
            false
        }
    }

    private fun encodeServiceData(addr: String, label: String, pairingOpen: Boolean): ByteArray? {
        val lastColon = addr.lastIndexOf(':')
        if (lastColon <= 0 || lastColon == addr.length - 1) return null
        val port = addr.substring(lastColon + 1).toIntOrNull()?.takeIf { it in 1..65535 } ?: return null
        var host = addr.substring(0, lastColon).trim('[', ']')
        if (host == "0.0.0.0" || host == "::" || host.isEmpty()) {
            host = firstLanIpv4() ?: return null
        }
        val octets = host.split(".")
        if (octets.size != 4) return null
        val ipBytes = ByteArray(4)
        for (i in 0 until 4) {
            val v = octets[i].toIntOrNull() ?: return null
            if (v !in 0..255) return null
            ipBytes[i] = v.toByte()
        }
        val labelBytes = label.trim().toByteArray(StandardCharsets.UTF_8)
        val maxLabelBytes = (MAX_SERVICE_DATA_BYTES - BINARY_HEADER_BYTES).coerceAtLeast(0)
        val labelLen = minOf(labelBytes.size, maxLabelBytes)
        val out = ByteArray(BINARY_HEADER_BYTES + labelLen)
        out[0] = BINARY_VERSION
        System.arraycopy(ipBytes, 0, out, 1, 4)
        out[5] = ((port shr 8) and 0xFF).toByte()
        out[6] = (port and 0xFF).toByte()
        out[7] = if (pairingOpen) 0x01 else 0x00
        if (labelLen > 0) {
            System.arraycopy(labelBytes, 0, out, BINARY_HEADER_BYTES, labelLen)
        }
        return out
    }

    private fun firstLanIpv4(): String? {
        return try {
            val ifaces = NetworkInterface.getNetworkInterfaces() ?: return null
            for (iface in ifaces) {
                if (!iface.isUp || iface.isLoopback) continue
                for (inet in iface.inetAddresses) {
                    if (inet is Inet4Address && !inet.isLoopbackAddress && inet.isSiteLocalAddress) {
                        return inet.hostAddress
                    }
                }
            }
            null
        } catch (_: Throwable) {
            null
        }
    }

    fun stopAdvertising() {
        if (!advertising) return
        try {
            advertiser?.stopAdvertising(advertiseCallback)
        } catch (_: Throwable) {
        } finally {
            advertiser = null
            advertising = false
        }
    }

    private fun bluetoothAdapter(): BluetoothAdapter? {
        val manager = context.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager
        return manager?.adapter
    }
}
