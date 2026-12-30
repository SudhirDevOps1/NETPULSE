use crate::error::Result;
use crate::monitor::types::{AdapterKind, AdapterSnapshot};

/// Enumerates active and physical network interfaces using the real Windows IP Helper API
/// (`GetIfTable2` + `GetAdaptersAddresses`).
///
/// Filters out loopback, software-only tunnel, and non-hardware filter adapters so that
/// interface throughput is never double-counted by virtual miniports.
#[cfg(windows)]
pub fn enumerate_adapters() -> Result<Vec<AdapterSnapshot>> {
    use crate::error::NetPulseError;
    use std::collections::HashMap;
    use std::net::{Ipv4Addr, Ipv6Addr};
    use windows::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
    use windows::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetAdaptersAddresses, GetIfTable2, GAA_FLAG_INCLUDE_GATEWAYS,
        IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL,
        IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2, MIB_IF_TABLE2,
    };
    use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, NET_IF_ADMIN_STATUS_UP};
    use windows::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6,
    };

    // Step 1: Collect IPv4, IPv6, and default gateway addresses keyed by LUID via GetAdaptersAddresses.
    let mut ip_map: HashMap<u64, (String, String, String)> = HashMap::new();
    unsafe {
        let mut buf_len: u32 = 16 * 1024;
        let mut buf: Vec<u8> = vec![0u8; buf_len as usize];
        let mut ret = GetAdaptersAddresses(
            AF_UNSPEC.0 as u32,
            GAA_FLAG_INCLUDE_GATEWAYS,
            None,
            Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
            &mut buf_len,
        );
        if ret == ERROR_BUFFER_OVERFLOW.0 {
            buf.resize(buf_len as usize, 0);
            ret = GetAdaptersAddresses(
                AF_UNSPEC.0 as u32,
                GAA_FLAG_INCLUDE_GATEWAYS,
                None,
                Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut buf_len,
            );
        }
        if ret == 0 {
            let mut ptr = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
            while !ptr.is_null() {
                let adapter = &*ptr;
                let luid = adapter.Luid.Value;
                let mut ipv4 = String::new();
                let mut ipv6 = String::new();
                let mut gateway = String::new();

                let mut uni = adapter.FirstUnicastAddress;
                while !uni.is_null() {
                    let sa = (*uni).Address.lpSockaddr;
                    if !sa.is_null() {
                        match (*sa).sa_family {
                            f if f == AF_INET && ipv4.is_empty() => {
                                let sin = &*(sa as *const SOCKADDR_IN);
                                ipv4 = Ipv4Addr::from(u32::from_be(sin.sin_addr.S_un.S_addr))
                                    .to_string();
                            }
                            f if f == AF_INET6 && ipv6.is_empty() => {
                                let sin6 = &*(sa as *const SOCKADDR_IN6);
                                ipv6 = Ipv6Addr::from(sin6.sin6_addr.u.Byte).to_string();
                            }
                            _ => {}
                        }
                    }
                    uni = (*uni).Next;
                }

                let mut gw = adapter.FirstGatewayAddress;
                while !gw.is_null() {
                    let sa = (*gw).Address.lpSockaddr;
                    if !sa.is_null() && (*sa).sa_family == AF_INET && gateway.is_empty() {
                        let sin = &*(sa as *const SOCKADDR_IN);
                        gateway =
                            Ipv4Addr::from(u32::from_be(sin.sin_addr.S_un.S_addr)).to_string();
                    }
                    gw = (*gw).Next;
                }

                ip_map.insert(luid, (ipv4, ipv6, gateway));
                ptr = adapter.Next;
            }
        }
    }

    // Step 2: Read real 64-bit byte counters via GetIfTable2 (MIB_IF_ROW2).
    let mut adapters = Vec::new();
    unsafe {
        let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        let status = GetIfTable2(&mut table_ptr);
        if status.is_err() || table_ptr.is_null() {
            return Err(NetPulseError::WindowsApi(format!(
                "GetIfTable2 failed with status: {status:?}"
            )));
        }

        let table = &*table_ptr;
        let rows: &[MIB_IF_ROW2] =
            std::slice::from_raw_parts(table.Table.as_ptr(), table.NumEntries as usize);

        for row in rows {
            // Skip loopback, tunnels, and non-hardware filter interfaces to prevent double counting.
            if row.Type == IF_TYPE_SOFTWARE_LOOPBACK || row.Type == IF_TYPE_TUNNEL {
                continue;
            }
            let is_physical = row.InterfaceAndOperStatusFlags._bitfield & 0x01 != 0;
            let is_filter = row.InterfaceAndOperStatusFlags._bitfield & 0x02 != 0;
            if is_filter {
                continue;
            }

            let kind = match row.Type {
                IF_TYPE_IEEE80211 => AdapterKind::Wifi,
                IF_TYPE_ETHERNET_CSMACD => AdapterKind::Ethernet,
                243 | 244 => AdapterKind::Cellular, // IF_TYPE_WWANPP / WWANPP2
                _ => AdapterKind::Other,
            };

            let name = utf16_slice_to_string(&row.Alias);
            let description = utf16_slice_to_string(&row.Description);

            // Exclude known virtual loopback / hyper-v / filter pseudo-adapters unless explicitly up with IP
            let desc_lower = description.to_ascii_lowercase();
            if !is_physical
                && (desc_lower.contains("qos packet scheduler")
                    || desc_lower.contains("wfp")
                    || desc_lower.contains("npcap")
                    || desc_lower.contains("miniport"))
            {
                continue;
            }

            let mac_len = (row.PhysicalAddressLength as usize).min(row.PhysicalAddress.len());
            let mac_address = row.PhysicalAddress[..mac_len]
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(":");

            let luid = row.InterfaceLuid.Value;
            let (ipv4_address, ipv6_address, gateway_address) =
                ip_map.get(&luid).cloned().unwrap_or_default();

            let is_up =
                row.OperStatus == IfOperStatusUp && row.AdminStatus == NET_IF_ADMIN_STATUS_UP;

            adapters.push(AdapterSnapshot {
                luid,
                name,
                description,
                kind,
                is_up,
                is_physical,
                mac_address,
                ipv4_address,
                ipv6_address,
                gateway_address,
                link_speed_bps: row.ReceiveLinkSpeed.max(row.TransmitLinkSpeed),
                in_octets: row.InOctets,
                out_octets: row.OutOctets,
            });
        }

        FreeMibTable(table_ptr as *const _);
    }

    Ok(adapters)
}

#[cfg(windows)]
fn utf16_slice_to_string(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end])
}

/// Non-Windows fallback that returns an empty list rather than fabricated speeds.
/// Unit tests on non-Windows hosts test ThroughputCalculator and Database layers directly.
#[cfg(not(windows))]
pub fn enumerate_adapters() -> Result<Vec<AdapterSnapshot>> {
    Ok(Vec::new())
}

/// Queries the native Windows WLAN API (wlanapi.dll) for the first connected Wi-Fi
/// interface and returns real SSID, band and signal strength. Returns None when no
/// wireless interface is connected or on non-Windows hosts — never fabricated.
#[cfg(windows)]
pub fn query_wifi_details() -> Option<crate::monitor::types::WifiDetails> {
    use crate::monitor::types::WifiDetails;
    use windows::Win32::NetworkManagement::WiFi::{
        WlanCloseHandle, WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface,
        WLAN_CONNECTION_ATTRIBUTES, WLAN_HANDLE, WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST,
        WLAN_INTF_OPCODE, WLAN_OPCODE_VALUE_TYPE,
    };

    const WLAN_INTF_OPCODE_CURRENT_CONNECTION: WLAN_INTF_OPCODE = WLAN_INTF_OPCODE(0x0003_0002);
    const WLAN_INTF_OPCODE_CHANNEL_NUMBER: WLAN_INTF_OPCODE = WLAN_INTF_OPCODE(0x0003_0003);
    const WLAN_INTERFACE_STATE_CONNECTED: u32 = 1; // wlan_interface_state_connected

    unsafe {
        let mut negotiated: u32 = 0;
        let mut handle: WLAN_HANDLE = 0;
        if WlanOpenHandle(2u32, None, &mut negotiated, &mut handle) != 0 {
            return None;
        }

        let result = (|| {
            let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
            if WlanEnumInterfaces(handle, None, &mut list_ptr) != 0 || list_ptr.is_null() {
                return None;
            }

            let list = &*list_ptr;
            let count = list.dwNumberOfItems as usize;
            let infos: &[WLAN_INTERFACE_INFO] =
                std::slice::from_raw_parts(list.InterfaceInfo.as_ptr(), count);

            let mut details = None;
            for info in infos {
                if info.isState.0 != WLAN_INTERFACE_STATE_CONNECTED {
                    continue;
                }

                // 1. Current connection: SSID + RSSI.
                let mut data_size: u32 = 0;
                let mut data_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
                if WlanQueryInterface(
                    handle,
                    &info.InterfaceGuid,
                    WLAN_INTF_OPCODE_CURRENT_CONNECTION,
                    None,
                    &mut data_size,
                    &mut data_ptr,
                    Some(&mut WLAN_OPCODE_VALUE_TYPE::default()),
                ) != 0
                    || data_ptr.is_null()
                {
                    continue;
                }
                let conn = &*(data_ptr as *const WLAN_CONNECTION_ATTRIBUTES);
                let assoc = &conn.wlanAssociationAttributes;
                let ssid_len = (conn.wlanAssociationAttributes.dot11Ssid.uOctetCount as usize)
                    .min(assoc.dot11Ssid.ucOctets.len());
                let ssid = String::from_utf8_lossy(&assoc.dot11Ssid.ucOctets[..ssid_len])
                    .trim_matches('"')
                    .to_string();
                let rssi = assoc.ulRssi as i32;
                let signal_pct: u8 = if rssi >= -50 {
                    100
                } else if rssi <= -100 {
                    0
                } else {
                    (2 * (rssi + 100)).clamp(0, 100) as u8
                };
                WlanFreeMemory(data_ptr as *const _);

                // 2. Channel number determines the band (2.4 / 5 / 6 GHz).
                let mut ch_size: u32 = 0;
                let mut ch_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
                let mut channel: u32 = 0;
                if WlanQueryInterface(
                    handle,
                    &info.InterfaceGuid,
                    WLAN_INTF_OPCODE_CHANNEL_NUMBER,
                    None,
                    &mut ch_size,
                    &mut ch_ptr,
                    Some(&mut WLAN_OPCODE_VALUE_TYPE::default()),
                ) == 0
                    && !ch_ptr.is_null()
                {
                    channel = *(ch_ptr as *const u32);
                    WlanFreeMemory(ch_ptr as *const _);
                }

                let band_ghz = match channel {
                    0 => 0.0,
                    c if (1..=14).contains(&c) => 2.4,
                    c if (33..=196).contains(&c) => 5.0,
                    _ => 6.0,
                };

                details = Some(WifiDetails {
                    signal_pct,
                    band_ghz,
                    ssid,
                });
                break;
            }

            WlanFreeMemory(list_ptr as *const _);
            details
        })();

        let _ = WlanCloseHandle(handle, None);
        result
    }
}

#[cfg(not(windows))]
pub fn query_wifi_details() -> Option<crate::monitor::types::WifiDetails> {
    None
}

/// Selects the best active adapter using user preference first, then physical up adapter with
/// a default gateway (preferring Ethernet or Wi-Fi), then any up adapter with an IPv4 address.
pub fn select_active_adapter<'a>(
    adapters: &'a [AdapterSnapshot],
    preferred_luid: Option<u64>,
) -> Option<&'a AdapterSnapshot> {
    if let Some(pref) = preferred_luid {
        if let Some(found) = adapters.iter().find(|a| a.luid == pref && a.is_up) {
            return Some(found);
        }
    }

    adapters
        .iter()
        .filter(|a| a.is_up && !a.gateway_address.is_empty())
        .max_by_key(|a| {
            let physical_score = if a.is_physical { 100 } else { 0 };
            let kind_score = match a.kind {
                AdapterKind::Ethernet => 30,
                AdapterKind::Wifi => 25,
                AdapterKind::Cellular => 15,
                AdapterKind::Other => 5,
            };
            let ip_score = if !a.ipv4_address.is_empty() { 10 } else { 0 };
            physical_score + kind_score + ip_score
        })
        .or_else(|| {
            adapters
                .iter()
                .find(|a| a.is_up && !a.ipv4_address.is_empty())
        })
}
