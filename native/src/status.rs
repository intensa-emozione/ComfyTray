use windows::core::w;
use windows::Win32::{
    Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_INVALID_NAME, ERROR_INVALID_PARAMETER, ERROR_NOT_FOUND,
        NO_ERROR,
    },
    Globalization::{GetLocaleInfoW, LOCALE_SISO639LANGNAME},
    NetworkManagement::{
        IpHelper::{
            ConvertInterfaceAliasToLuid, FreeMibTable, GetIfEntry2, GetIfTable2, MIB_IF_ROW2,
            MIB_IF_TABLE2,
        },
        Ndis::IfOperStatusUp,
    },
    Networking::NetworkListManager::{INetworkListManager, NetworkListManager},
    System::Com::{CoCreateInstance, CLSCTX_ALL},
    UI::{
        Input::KeyboardAndMouse::GetKeyboardLayout,
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    },
};

pub fn language_id() -> Option<u32> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let thread = GetWindowThreadProcessId(hwnd, None);
        if thread == 0 {
            return None;
        }
        // The low word of HKL is the language ID; use the default sort order.
        let locale = GetKeyboardLayout(thread).0 as u32 & 0xffff;
        (locale != 0).then_some(locale)
    }
}

pub fn language(locale: u32) -> Option<String> {
    // ISO 639 codes may contain three letters. The returned length includes NUL.
    let mut code = [0u16; 4];
    let len = unsafe { GetLocaleInfoW(locale, LOCALE_SISO639LANGNAME, Some(&mut code)) };
    if !(3..=4).contains(&len) {
        return None;
    }
    let mut name = String::from_utf16(&code[..len as usize - 1]).ok()?;
    name.make_ascii_uppercase();
    Some(name)
}

#[test]
fn language_accepts_iso_codes_of_two_and_three_letters() {
    assert_eq!(language(0x0409).as_deref(), Some("EN"));
    assert_eq!(language(0x0464).as_deref(), Some("FIL"));
}

/// The calling thread must already have initialized COM.
#[derive(Default)]
pub struct Internet(Option<INetworkListManager>);
impl Internet {
    pub fn connected(&mut self) -> Option<bool> {
        unsafe {
            if self.0.is_none() {
                self.0 = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL).ok();
            }
            let result = self.0.as_ref()?.IsConnectedToInternet().ok();
            if result.is_none() {
                self.0 = None;
            }
            result.map(|v| v.0 != 0)
        }
    }
}

pub fn vpn() -> Option<bool> {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    unsafe {
        if GetIfTable2(&mut table) != NO_ERROR || table.is_null() {
            crate::details::reset_traffic();
            return tunnel_up(w!("quattro-tun")).filter(|up| *up);
        }
        // Table is a variable-length array owned by IP Helper.
        let rows = std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        );
        let active = crate::details::traffic(rows);
        FreeMibTable(table.cast());
        Some(active)
    }
}

pub(crate) fn active_vpn(row: &MIB_IF_ROW2) -> bool {
    if row.OperStatus != IfOperStatusUp {
        return false;
    }
    let text = |s: &[u16]| {
        let end = s.iter().position(|&ch| ch == 0).unwrap_or(s.len());
        let mut value = String::from_utf16_lossy(&s[..end]);
        value.make_ascii_lowercase();
        value
    };
    vpn_adapter(&text(&row.Alias), &text(&row.Description))
}

fn vpn_adapter(alias: &str, description: &str) -> bool {
    // Both strings are lowercased. A virtual switch can inherit a VPN-like name.
    let names = [alias, description];
    if names.iter().any(|name| {
        name.starts_with("vethernet")
            || ["hyper-v", "virtualbox", "vmware", "wsl", "docker"]
                .iter()
                .any(|marker| name.contains(*marker))
    }) {
        return false;
    }
    // PPP alone can be PPPoE, and Windows also has non-VPN tunnels (Teredo).
    names.iter().any(|name| {
        *name == "quattro-tun"
            || name
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|word| {
                    matches!(
                        word,
                        "vpn"
                            | "happ"
                            | "happtun"
                            | "incy"
                            | "incytun"
                            | "v2raytun"
                            | "wireguard"
                            | "wintun"
                            | "openvpn"
                            | "ovpn"
                            | "tailscale"
                            | "nordlynx"
                            | "nordvpn"
                            | "protonvpn"
                            | "expressvpn"
                            | "mullvad"
                            | "surfshark"
                            | "amneziawg"
                            | "amneziavpn"
                            | "anyconnect"
                            | "globalprotect"
                            | "fortissl"
                            | "softether"
                    )
                })
            || [
                "tap-windows",
                "tap-win32",
                "cloudflare warp",
                "outline-tun",
                "v2ray-tun",
                "v2ray tun",
                "wan miniport (ikev2)",
                "wan miniport (sstp)",
                "wan miniport (l2tp)",
                "wan miniport (pptp)",
            ]
            .iter()
            .any(|marker| name.contains(*marker))
    })
}

fn tunnel_up(alias: windows::core::PCWSTR) -> Option<bool> {
    unsafe {
        let mut row = MIB_IF_ROW2::default();
        match ConvertInterfaceAliasToLuid(alias, &mut row.InterfaceLuid) {
            NO_ERROR => {}
            // Windows 11 can return 87 when the Wintun adapter has been removed.
            ERROR_NOT_FOUND
            | ERROR_FILE_NOT_FOUND
            | ERROR_INVALID_NAME
            | ERROR_INVALID_PARAMETER => return Some(false),
            _ => return None,
        }
        match GetIfEntry2(&mut row) {
            NO_ERROR => Some(row.OperStatus == IfOperStatusUp),
            ERROR_NOT_FOUND => Some(false),
            _ => None,
        }
    }
}

#[test]
fn named_tunnels_require_a_live_adapter() {
    for alias in [
        "Happ",
        "happ-tun",
        "Incy",
        "IncyTun",
        "v2rayTun",
        "V2Ray-TUN",
    ] {
        let mut row = MIB_IF_ROW2::default();
        for (dst, ch) in row.Alias.iter_mut().zip(alias.encode_utf16()) {
            *dst = ch;
        }
        assert!(!active_vpn(&row));
        row.OperStatus = IfOperStatusUp;
        assert!(active_vpn(&row), "{alias}");
    }
    assert!(!vpn_adapter("happy", "ethernet"));
    assert!(!vpn_adapter("vethernet (happ)", "hyper-v"));
}

#[test]
fn absent_tunnel_is_off() {
    assert_eq!(tunnel_up(w!("ComfyTrayAbsentAdapter")), Some(false));
}

#[test]
fn vpn_requires_an_active_adapter() {
    let mut row = MIB_IF_ROW2::default();
    for (dst, ch) in row.Alias.iter_mut().zip("Quattro-TUN".encode_utf16()) {
        *dst = ch;
    }
    assert!(!active_vpn(&row));
    row.OperStatus = IfOperStatusUp;
    assert!(active_vpn(&row));
    for driver in [
        "wireguard tunnel",
        "wintun userspace tunnel",
        "tap-windows adapter v9",
        "openvpn data channel offload",
        "wan miniport (ikev2)",
        "cisco anyconnect",
    ] {
        assert!(vpn_adapter("office", driver), "{driver}");
    }
}

#[test]
fn virtual_networks_and_generic_tunnels_are_not_vpns() {
    for (alias, driver) in [
        ("vethernet (wsl)", "hyper-v virtual ethernet adapter"),
        ("vethernet (vpn)", "virtual ethernet"),
        ("wireguard", "hyper-v virtual ethernet adapter #2"),
        ("wsl vpn", "ethernet"),
        ("ethernet", "virtualbox host-only ethernet adapter"),
        ("myvpnprinter", "ethernet"),
        ("tunnel", "teredo tunneling pseudo-interface"),
        ("broadband", "wan miniport (pppoe)"),
    ] {
        assert!(!vpn_adapter(alias, driver), "{alias}: {driver}");
    }
}
