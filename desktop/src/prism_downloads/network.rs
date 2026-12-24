//! What of this machine's network a site may have minded: a VPN or tunnel that
//! is up, or a proxy. Read from Windows' own tables when a download was turned
//! away, and never otherwise; nothing is sent anywhere.

use zephium_core::ids::ProfileId;
use zephium_prism::{NetworkSeen, PrismProxyMode};

/// Adapters of VPNs and tunnels: what their names hold, and what they are
/// called. One that carries all traffic comes before one that links devices.
const TUNNELS: &[(&str, &str)] = &[
    ("cloudflare warp", "Cloudflare WARP"),
    ("cloudflarewarp", "Cloudflare WARP"),
    ("nordlynx", "NordVPN"),
    ("nordvpn", "NordVPN"),
    ("proton", "Proton VPN"),
    ("mullvad", "Mullvad VPN"),
    ("expressvpn", "ExpressVPN"),
    ("surfshark", "Surfshark"),
    ("openvpn", "OpenVPN"),
    ("tap-windows", "OpenVPN"),
    ("wireguard", "WireGuard"),
    ("zerotier", "ZeroTier"),
    ("tailscale", "Tailscale"),
    ("wintun", "VPN"),
    ("vpn", "VPN"),
];

/// The tunnel among the adapters that are up, given their names.
fn tunnel_in<'a>(adapters: impl IntoIterator<Item = &'a str>) -> Option<&'static str> {
    let names: Vec<String> = adapters.into_iter().map(str::to_lowercase).collect();
    TUNNELS
        .iter()
        .find(|(part, _)| names.iter().any(|name| name.contains(part)))
        .map(|(_, called)| *called)
}

pub(super) fn seen(profile: ProfileId) -> NetworkSeen {
    let proxy = match super::proxy_for(profile).mode {
        PrismProxyMode::Manual => true,
        PrismProxyMode::Direct => false,
        PrismProxyMode::System => system_proxy(),
    };
    NetworkSeen {
        vpn: tunnel_in(adapters_up().iter().map(String::as_str)).map(ToOwned::to_owned),
        proxy,
    }
}

#[cfg(not(target_os = "windows"))]
fn adapters_up() -> Vec<String> {
    Vec::new()
}

#[cfg(not(target_os = "windows"))]
fn system_proxy() -> bool {
    false
}

/// The names of the adapters that are up.
#[cfg(target_os = "windows")]
fn adapters_up() -> Vec<String> {
    use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, GAA_FLAG_SKIP_UNICAST, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;

    const AF_UNSPEC: u32 = 0;
    const MOST: u32 = 1 << 20;
    let flags = GAA_FLAG_SKIP_UNICAST
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    // An adapter may come up between two calls; a third settles it.
    for _ in 0..3 {
        // Whole u64s, for the list's alignment.
        let mut room = vec![0u64; (size as usize).div_ceil(8)];
        let first = room.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: `first` leads to `size` writable, aligned bytes.
        let answer =
            unsafe { GetAdaptersAddresses(AF_UNSPEC, flags, None, Some(first), &mut size) };
        if answer == ERROR_BUFFER_OVERFLOW.0 && size <= MOST {
            continue;
        }
        if answer != ERROR_SUCCESS.0 {
            return Vec::new();
        }
        let mut names = Vec::new();
        let mut next = first.cast_const();
        // SAFETY: Windows linked the entries within `room`, which outlives
        // the walk, and ended their strings.
        while let Some(adapter) = unsafe { next.as_ref() } {
            if adapter.OperStatus == IfOperStatusUp {
                for name in [adapter.Description, adapter.FriendlyName] {
                    if !name.is_null() {
                        names.extend(unsafe { name.to_string() });
                    }
                }
            }
            next = adapter.Next;
        }
        return names;
    }
    Vec::new()
}

/// Whether Windows sends the person's traffic through a proxy.
#[cfg(target_os = "windows")]
fn system_proxy() -> bool {
    use windows::core::w;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    };
    let settings = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings");
    let mut on = 0u32;
    let mut size = 4u32;
    // SAFETY: a value of four bytes into four; the strings are static.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            settings,
            w!("ProxyEnable"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut on).cast()),
            Some(&mut size),
        )
    };
    if read == ERROR_SUCCESS && on != 0 {
        return true;
    }
    // A script that names the proxy; its length alone says there is one.
    let mut length = 0u32;
    // SAFETY: only the size is asked for.
    let script = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            settings,
            w!("AutoConfigURL"),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut length),
        )
    };
    script == ERROR_SUCCESS && length > 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tunnel_is_known_by_its_adapter() {
        for (adapter, called) in [
            ("Cloudflare WARP Interface Tunnel", "Cloudflare WARP"),
            ("WireGuard Tunnel", "WireGuard"),
            ("Wintun Userspace Tunnel", "VPN"),
            ("TAP-Windows Adapter V9", "OpenVPN"),
            ("Tailscale Tunnel", "Tailscale"),
            ("Contoso VPN", "VPN"),
        ] {
            assert_eq!(tunnel_in([adapter]), Some(called));
        }
        // What carries all traffic is named before what links devices.
        assert_eq!(
            tunnel_in(["Tailscale Tunnel", "Cloudflare WARP Interface Tunnel"]),
            Some("Cloudflare WARP")
        );
        for ordinary in [
            "Realtek RTL8852BE WiFi 6 802.11ax PCIe Adapter",
            "VirtualBox Host-Only Ethernet Adapter",
            "Hyper-V Virtual Ethernet Adapter",
            "Microsoft Teredo Tunneling Adapter",
            "Software Loopback Interface 1",
        ] {
            assert_eq!(tunnel_in([ordinary]), None, "{ordinary}");
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_names_its_adapters() {
        // The loopback one is always up.
        assert!(!adapters_up().is_empty());
        let _ = system_proxy();
    }
}
