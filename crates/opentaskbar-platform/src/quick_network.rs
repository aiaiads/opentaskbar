//! Bounded WinRT bridge for the Quick Settings Wi-Fi/Bluetooth picker.
//!
//! Scanning and enumeration run on a caller-owned worker. Every async operation is
//! polled with a deadline so a hung adapter or Bluetooth stack can never block the
//! dock UI thread.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Devices::WiFi::{
    WiFiAccessStatus, WiFiAdapter, WiFiConnectionStatus, WiFiReconnectionKind,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::RuntimeType;
use windows_future::{AsyncStatus, IAsyncAction, IAsyncOperation};

const WIFI_TIMEOUT: Duration = Duration::from_secs(6);
const BLUETOOTH_TIMEOUT: Duration = Duration::from_secs(4);
const POLL: Duration = Duration::from_millis(8);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal_bars: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothPeer {
    pub name: String,
}

fn com_ready() -> bool {
    // RPC_E_CHANGED_MODE means another thread already initialized COM differently;
    // the WinRT calls below still work, so treat it as ready.
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    hr.is_ok() || hr.0 == 0x8001_0106u32 as i32
}

fn wait_operation<T: RuntimeType + 'static>(
    operation: IAsyncOperation<T>,
    timeout: Duration,
) -> Option<T> {
    let deadline = Instant::now() + timeout;
    while operation.Status().ok()? == AsyncStatus::Started {
        if Instant::now() >= deadline {
            let _ = operation.Cancel();
            return None;
        }
        std::thread::sleep(POLL);
    }
    operation.GetResults().ok()
}

fn wait_action(operation: IAsyncAction, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while operation.Status().ok() == Some(AsyncStatus::Started) {
        if Instant::now() >= deadline {
            let _ = operation.Cancel();
            return false;
        }
        std::thread::sleep(POLL);
    }
    operation.GetResults().is_ok()
}

fn first_wifi_adapter() -> Option<WiFiAdapter> {
    let access = wait_operation(WiFiAdapter::RequestAccessAsync().ok()?, BLUETOOTH_TIMEOUT)?;
    if access != WiFiAccessStatus::Allowed {
        return None;
    }
    let adapters = wait_operation(WiFiAdapter::FindAllAdaptersAsync().ok()?, BLUETOOTH_TIMEOUT)?;
    adapters.GetAt(0).ok()
}

/// Scans every available Wi-Fi network once. Hidden/empty SSIDs are ignored.
#[must_use]
pub fn wifi_networks() -> Vec<WifiNetwork> {
    if !com_ready() {
        return Vec::new();
    }
    let Some(adapter) = first_wifi_adapter() else {
        return Vec::new();
    };
    if let Ok(scan) = adapter.ScanAsync() {
        let _ = wait_action(scan, WIFI_TIMEOUT);
    }
    let Ok(report) = adapter.NetworkReport() else {
        return Vec::new();
    };
    let Ok(networks) = report.AvailableNetworks() else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for network in networks {
        let Ok(ssid) = network.Ssid() else {
            continue;
        };
        let ssid = ssid.to_string();
        if ssid.trim().is_empty() || !seen.insert(ssid.clone()) {
            continue;
        }
        let signal_bars = network.SignalBars().unwrap_or(0).min(5);
        rows.push(WifiNetwork { ssid, signal_bars });
    }
    rows.sort_by(|a, b| {
        b.signal_bars
            .cmp(&a.signal_bars)
            .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });
    rows
}

/// Attempts to join one visible network. Secured networks have no credential here and
/// normally fail; callers fall back to Windows Wi-Fi settings.
#[must_use]
pub fn connect_wifi(ssid: &str) -> bool {
    if !com_ready() {
        return false;
    }
    let Some(adapter) = first_wifi_adapter() else {
        return false;
    };
    if let Ok(scan) = adapter.ScanAsync() {
        let _ = wait_action(scan, WIFI_TIMEOUT);
    }
    let Ok(report) = adapter.NetworkReport() else {
        return false;
    };
    let Ok(networks) = report.AvailableNetworks() else {
        return false;
    };
    for network in networks {
        if network.Ssid().is_ok_and(|value| value == ssid) {
            let Ok(operation) = adapter.ConnectAsync(&network, WiFiReconnectionKind::Automatic)
            else {
                return false;
            };
            let Some(result) = wait_operation(operation, WIFI_TIMEOUT) else {
                return false;
            };
            return result
                .ConnectionStatus()
                .is_ok_and(|status| status == WiFiConnectionStatus::Success);
        }
    }
    false
}

/// Enumerates paired classic and Bluetooth LE devices without connecting to them.
#[must_use]
pub fn bluetooth_peers() -> Vec<BluetoothPeer> {
    if !com_ready() {
        return Vec::new();
    }
    let mut selectors = Vec::new();
    if let Ok(selector) = BluetoothDevice::GetDeviceSelectorFromPairingState(true) {
        selectors.push(selector);
    }
    if let Ok(selector) = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true) {
        selectors.push(selector);
    }

    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for selector in selectors {
        let Ok(operation) = DeviceInformation::FindAllAsyncAqsFilter(&selector) else {
            continue;
        };
        let Some(devices) = wait_operation(operation, BLUETOOTH_TIMEOUT) else {
            continue;
        };
        for info in devices {
            let name = info
                .Name()
                .map(|value| value.to_string())
                .unwrap_or_default();
            let name = name.trim().to_owned();
            if name.is_empty() || !seen.insert(name.to_lowercase()) {
                continue;
            }
            rows.push(BluetoothPeer { name });
        }
    }
    rows.sort_by_key(|row| row.name.to_lowercase());
    rows
}
