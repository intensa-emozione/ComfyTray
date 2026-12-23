//! Network probes are opt-in through hover. Never run on the window or status threads.
use std::{
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    ptr::null_mut,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{NetworkManagement::IpHelper::*, Networking::WinHttp::*},
};

static EPOCH: AtomicU64 = AtomicU64::new(0);
// Official Frankfurt test endpoint: https://www.kernelhost.com/en/test-server
const PING_HOST: &str = "lg.kernelhost.com";

pub fn invalidate() {
    EPOCH.fetch_add(1, Ordering::Relaxed);
}

fn ipv4_target(mut addresses: impl Iterator<Item = SocketAddr>) -> Option<u32> {
    addresses.find_map(|addr| match addr.ip() {
        IpAddr::V4(ip)
            if !ip.is_unspecified()
                && !ip.is_multicast()
                && !ip.is_broadcast()
                && !ip.is_loopback() =>
        {
            Some(u32::from_ne_bytes(ip.octets()))
        }
        _ => None,
    })
}

fn echo() -> Option<u32> {
    // Let Windows handle DNS caching and VPN-specific resolution on the probe worker.
    let address = ipv4_target((PING_HOST, 0).to_socket_addrs().ok()?)?;
    unsafe {
        let handle = IcmpCreateFile().ok()?;
        let payload = [0u8; 8];
        let mut reply = [0u64; 16];
        let n = IcmpSendEcho(
            handle,
            address,
            payload.as_ptr().cast(),
            8,
            None,
            reply.as_mut_ptr().cast(),
            std::mem::size_of_val(&reply) as u32,
            850,
        );
        let _ = IcmpCloseHandle(handle);
        let response = &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>();
        (n > 0 && response.Status == 0 && response.Address == address)
            .then_some(response.RoundTripTime)
    }
}

struct Http(*mut std::ffi::c_void);
impl Http {
    fn new(h: *mut std::ffi::c_void) -> Option<Self> {
        (!h.is_null()).then(|| Self(h))
    }
}
impl Drop for Http {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn parse_ip(body: &[u8]) -> Option<IpAddr> {
    let ip: IpAddr = std::str::from_utf8(body).ok()?.trim().parse().ok()?;
    (!ip.is_unspecified() && !ip.is_loopback() && !ip.is_multicast()).then_some(ip)
}

// Keep parents alive until the request body/timing query is complete.
fn request_headers(host: PCWSTR, method: PCWSTR) -> Option<(Http, Http, Http)> {
    unsafe {
        let session = Http::new(WinHttpOpen(
            w!("ComfyTray"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            None,
            None,
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 2000, 2000, 2000, 2500).ok()?;
        let connection = Http::new(WinHttpConnect(session.0, host, 443, 0))?;
        let request = Http::new(WinHttpOpenRequest(
            connection.0,
            method,
            w!("/"),
            None,
            None,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let disabled =
            WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disabled.to_ne_bytes()),
        )
        .ok()?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, null_mut()).ok()?;
        let mut status = 0u32;
        let mut len = 4;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some(std::ptr::addr_of_mut!(status).cast()),
            &mut len,
            null_mut(),
        )
        .ok()?;
        (status == 200).then_some((request, connection, session))
    }
}

fn address() -> Option<IpAddr> {
    let response = request_headers(w!("api64.ipify.org"), w!("GET"))?;
    let request = &response.0;
    unsafe {
        let mut body = [0u8; 64];
        let mut used = 0;
        while used < body.len() {
            let mut n = 0;
            WinHttpReadData(
                request.0,
                body[used..].as_mut_ptr().cast(),
                (body.len() - used) as u32,
                &mut n,
            )
            .ok()?;
            if n == 0 {
                return parse_ip(&body[..used]);
            }
            used += n as usize;
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Latency {
    Icmp(u32),
    Https(u32),
}

fn response_ms(start: u64, end: u64, frequency: i64) -> Option<u32> {
    if start == 0 || frequency <= 0 {
        return None;
    }
    let ms = (end.checked_sub(start)? as f64 * 1000.0 / frequency as f64).round();
    (1.0..=5000.0).contains(&ms).then_some(ms as u32)
}

fn https_latency() -> Option<u32> {
    // Measure a single HEAD from request send to response headers. WinHTTP
    // timestamps exclude DNS, proxy negotiation and the initial TLS handshake.
    let host = HSTRING::from(PING_HOST);
    let response = request_headers(PCWSTR(host.as_ptr()), w!("HEAD"))?;
    let request = &response.0;
    let mut times = WINHTTP_REQUEST_TIMES {
        cTimes: WinHttpRequestTimeLast.0 as u32,
        ..Default::default()
    };
    let mut size = std::mem::size_of_val(&times) as u32;
    let mut frequency = 0;
    unsafe {
        WinHttpQueryOption(
            request.0,
            WINHTTP_OPTION_REQUEST_TIMES,
            Some(std::ptr::addr_of_mut!(times).cast()),
            &mut size,
        )
        .ok()?;
        windows::Win32::System::Performance::QueryPerformanceFrequency(&mut frequency).ok()?;
    }
    let end = WinHttpReceiveResponseHeadersEnd.0 as usize;
    if times.cTimes as usize <= end {
        return None;
    }
    response_ms(
        times.rgullTimes[WinHttpSendRequestStart.0 as usize],
        times.rgullTimes[end],
        frequency,
    )
}

fn latency(icmp: Option<u32>, https: impl FnOnce() -> Option<u32>) -> Option<Latency> {
    match icmp {
        Some(ms) if ms > 1 => Some(Latency::Icmp(ms)),
        // Some VPN clients acknowledge echo locally even for distant targets.
        _ => https().map(Latency::Https),
    }
}

fn ping() -> Option<Latency> {
    latency(echo(), https_latency)
}

#[derive(Default)]
struct Cache<T> {
    result: Option<(u64, Instant, Option<T>)>,
    busy: bool,
}

// At most one outstanding operation of each kind. Discard replies that crossed
// a network change, even if a VPN switched while the HTTPS request was in flight.
fn lookup<T: Copy + Send + 'static>(
    cache: &'static Mutex<Cache<T>>,
    ttl: u64,
    fetch: fn() -> Option<T>,
) -> Option<Option<T>> {
    let epoch = EPOCH.load(Ordering::Relaxed);
    let mut slot = cache.lock().ok()?;
    if let Some((id, at, value)) = slot.result {
        if id == epoch && at.elapsed() < Duration::from_secs(ttl) {
            return Some(value);
        }
    }
    if !slot.busy {
        slot.busy = true;
        if std::thread::Builder::new()
            .spawn(move || {
                let value = fetch();
                if let Ok(mut slot) = cache.lock() {
                    slot.result = Some((epoch, Instant::now(), value));
                    slot.busy = false;
                }
            })
            .is_err()
        {
            slot.busy = false;
        }
    }
    // Keep the last reading on screen during a refresh on the same network.
    // Never carry it across a VPN switch or show expired IP lookups.
    slot.result
        .filter(|(id, at, _)| *id == epoch && at.elapsed() < Duration::from_secs(8))
        .map(|(_, _, value)| value)
}

fn ping_line(result: Option<Option<Latency>>) -> String {
    let ms = match result {
        Some(Some(Latency::Icmp(ms))) => format!("{ms} мс · ICMP"),
        Some(Some(Latency::Https(ms))) => format!("≈{ms} мс · HTTPS"),
        Some(None) => "нет ответа".into(),
        None => "…".into(),
    };
    format!("Пинг до Франкфурта: {ms}")
}

pub fn lines(shift: bool) -> String {
    static PING: Mutex<Cache<Latency>> = Mutex::new(Cache {
        result: None,
        busy: false,
    });
    static IP: Mutex<Cache<IpAddr>> = Mutex::new(Cache {
        result: None,
        busy: false,
    });
    let ping = ping_line(lookup(&PING, 3, ping));
    let ip = if shift {
        match lookup(&IP, 60, address) {
            Some(Some(ip)) => ip.to_string(),
            Some(None) => "недоступен".into(),
            None => "запрос…".into(),
        }
    } else {
        "удерживайте Shift · ipify.org".into()
    };
    format!("\n{ping}\nВнешний IP: {ip}")
}

#[test]
fn single_frankfurt_ping_row() {
    assert_eq!(PING_HOST, "lg.kernelhost.com");
    for (sample, expected) in [
        (None, "…"),
        (Some(None), "нет ответа"),
        (Some(Some(Latency::Icmp(64))), "64 мс · ICMP"),
        (Some(Some(Latency::Https(98))), "≈98 мс · HTTPS"),
    ] {
        assert_eq!(ping_line(sample), format!("Пинг до Франкфурта: {expected}"));
    }
}

#[test]
fn tunnel_echo_is_not_presented_as_a_game_rtt() {
    assert_eq!(
        latency(Some(67), || panic!("unnecessary HTTPS")),
        Some(Latency::Icmp(67))
    );
    for echo in [None, Some(0), Some(1)] {
        assert_eq!(latency(echo, || Some(95)), Some(Latency::Https(95)));
        assert_eq!(latency(echo, || None), None);
    }
    assert_eq!(response_ms(7_500_000, 8_450_000, 10_000_000), Some(95));
    for (a, b, f) in [
        (0, 2, 1000),
        (10, 9, 1000),
        (10, 20, 0),
        (10, 10, 1000),
        (1, 8000, 1000),
    ] {
        assert_eq!(response_ms(a, b, f), None);
    }
}

#[test]
#[ignore = "Frankfurt ICMP and HTTPS timing"]
fn live_frankfurt() {
    let icmp = echo();
    let https = https_latency();
    eprintln!("Frankfurt {PING_HOST}: ICMP {icmp:?}, HTTPS {https:?} ms");
    assert!(https.is_some());
    assert!(latency(icmp, || https).is_some());
    invalidate();
    let start = Instant::now();
    loop {
        let text = lines(false);
        assert_eq!(text.lines().count(), 3);
        assert!(text.starts_with("\nПинг до Франкфурта: "));
        assert!(text.contains("\nВнешний IP: удерживайте Shift"));
        let line = text.lines().nth(1).unwrap();
        if line.ends_with("ICMP") || line.ends_with("HTTPS") {
            eprintln!("{line}");
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(8), "{text}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn ping_uses_resolved_ipv4_in_network_order() {
    let addrs = ["[::1]:0", "0.0.0.0:0", "127.0.0.1:0", "192.0.2.17:0"].map(|s| s.parse().unwrap());
    assert_eq!(ipv4_target(addrs[..3].iter().copied()), None);
    assert_eq!(
        ipv4_target(addrs.into_iter()).unwrap().to_ne_bytes(),
        [192, 0, 2, 17]
    );
}

#[test]
fn address_requires_one_valid_ip() {
    for bad in ["", "127.0.0.1", "::", "192.0.2.1\n192.0.2.2", "<html>"] {
        assert!(parse_ip(bad.as_bytes()).is_none());
    }
    assert!(parse_ip(b"1.2.3.4\n").is_some());
    assert!(parse_ip(b"2001:db8::1").is_some());
}

#[test]
#[ignore = "Frankfurt latency and HTTPS IP lookup; no address printed"]
fn live_probes() {
    let latency = ping();
    let has_ip = address().is_some();
    eprintln!("Frankfurt: {latency:?} ms, HTTPS returned IP: {has_ip}");
    assert!(
        latency.is_some() && has_ip,
        "This test requires Frankfurt and IP lookup connectivity"
    );
}
