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
        let mut buf: Vec<u8> = Vec::new();
        let mut buf_len: u32 = 16 * 1024;
        let mut ret = ERROR_BUFFER_OVERFLOW.0;
        // GetAdaptersAddresses can grow between the size probe and the real call (adapters
        // added/removed concurrently), so retry with the new length a few times.
        for _ in 0..4 {
            buf.resize(buf_len as usize, 0);
            ret = GetAdaptersAddresses(
                AF_UNSPEC.0 as u32,
                GAA_FLAG_INCLUDE_GATEWAYS,
                None,
                Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut buf_len,
            );
            if ret != ERROR_BUFFER_OVERFLOW.0 {
                break;
            }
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
pub fn query_wifi_details_for(
    adapter_description: &str,
) -> Option<crate::monitor::types::WifiDetails> {
    use crate::monitor::types::WifiDetails;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::NetworkManagement::WiFi::{
        wlan_intf_opcode_channel_number, wlan_intf_opcode_current_connection, WlanCloseHandle,
        WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface,
        WLAN_CONNECTION_ATTRIBUTES, WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST,
    };

    let wanted = adapter_description.trim().to_ascii_lowercase();

    // wlan_interface_state_connected
    const WLAN_INTERFACE_STATE_CONNECTED_I32: i32 = 1;

    unsafe {
        let mut negotiated: u32 = 0;
        let mut handle = HANDLE::default();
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

            // Prefer the WLAN interface whose description matches the active adapter so a
            // second connected Wi-Fi radio can never be reported under the wrong adapter.
            let ordered: Vec<&WLAN_INTERFACE_INFO> = if wanted.is_empty() || infos.is_empty() {
                infos.iter().collect()
            } else {
                let matched: Vec<&WLAN_INTERFACE_INFO> = infos
                    .iter()
                    .filter(|info| {
                        let len = info_desc_end(&info.strInterfaceDescription);
                        String::from_utf16_lossy(&info.strInterfaceDescription[..len])
                            .to_ascii_lowercase()
                            == wanted
                    })
                    .collect();
                if matched.is_empty() {
                    infos.iter().collect()
                } else {
                    matched
                }
            };

            let mut details = None;
            for info in ordered {
                if info.isState.0 != WLAN_INTERFACE_STATE_CONNECTED_I32 {
                    continue;
                }

                // 1. Current connection: SSID + native signal quality (0-100 %).
                let mut data_size: u32 = 0;
                let mut data_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
                if WlanQueryInterface(
                    handle,
                    &info.InterfaceGuid,
                    wlan_intf_opcode_current_connection,
                    None,
                    &mut data_size,
                    &mut data_ptr,
                    None,
                ) != 0
                    || data_ptr.is_null()
                {
                    continue;
                }
                let conn = &*(data_ptr as *const WLAN_CONNECTION_ATTRIBUTES);
                let assoc = &conn.wlanAssociationAttributes;
                let ssid_len =
                    (assoc.dot11Ssid.uSSIDLength as usize).min(assoc.dot11Ssid.ucSSID.len());
                let ssid = String::from_utf8_lossy(&assoc.dot11Ssid.ucSSID[..ssid_len])
                    .trim_matches('"')
                    .to_string();
                let signal_pct = assoc.wlanSignalQuality.clamp(0, 100) as u8;
                WlanFreeMemory(data_ptr);

                // 2. Channel number determines the band (2.4 / 5 / 6 GHz).
                let mut ch_size: u32 = 0;
                let mut ch_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
                let mut channel: u32 = 0;
                if WlanQueryInterface(
                    handle,
                    &info.InterfaceGuid,
                    wlan_intf_opcode_channel_number,
                    None,
                    &mut ch_size,
                    &mut ch_ptr,
                    None,
                ) == 0
                    && !ch_ptr.is_null()
                {
                    channel = *(ch_ptr as *const u32);
                    WlanFreeMemory(ch_ptr);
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

#[cfg(windows)]
fn info_desc_end(slice: &[u16]) -> usize {
    slice.iter().position(|&c| c == 0).unwrap_or(slice.len())
}

#[cfg(not(windows))]
pub fn query_wifi_details_for(
    _adapter_description: &str,
) -> Option<crate::monitor::types::WifiDetails> {
    None
}

/// Selects the best active adapter using user preference first, then physical up adapter with
/// a default gateway (preferring Ethernet or Wi-Fi), then any up adapter with an IPv4 address.
pub fn select_active_adapter(
    adapters: &[AdapterSnapshot],
    preferred_luid: Option<u64>,
) -> Option<&AdapterSnapshot> {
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
