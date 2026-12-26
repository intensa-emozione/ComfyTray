use super::*;

// Simulate the taskbar being to the left of or above the primary monitor.
// Includes 4:3, 16:10, 16:9, ultrawide, portrait, and UHD displays.
pub(crate) const DISPLAYS: &[(i32, i32, i32)] = &[
    (1024, 768, 96),
    (1280, 720, 96),
    (1280, 720, 192),
    (1280, 720, 216),
    (1280, 800, 120),
    (1366, 768, 144),
    (1600, 1200, 144),
    (1920, 1080, 120),
    (1920, 1200, 168),
    (2560, 1440, 168),
    (3440, 1440, 144),
    (1080, 1920, 192),
    (3840, 2160, 192),
    (3840, 2160, 288),
];

#[test]
fn taskbar_cards_fit_hd_through_uhd() {
    let items = vec![
        ("Наушники".into(), "17%!".into(), Accent::Battery(17)),
        ("Мышь".into(), "100%".into(), Accent::Battery(100)),
        ("CPU".into(), "102°C".into(), Accent::Cpu(Some(102))),
        ("GPU".into(), "84°C".into(), Accent::Gpu(Some(84))),
        ("VPN".into(), "вкл".into(), Accent::Vpn(Some(true))),
        ("26.12.2026".into(), "13:45".into(), Accent::Clock),
    ];
    for &(width, height, dpi) in DISPLAYS {
        let bar_height = px(48, dpi);
        for style in (0..settings::DESIGNS.len()).flat_map(|design| {
            (0..=appearance::ICONS).map(move |display| Style {
                design: design as u8,
                display,
                ..Style::default()
            })
        }) {
            for room in [width / 3, width - px(120, dpi)] {
                let (cards, used) =
                    unsafe { styled_layout(items.clone(), room, bar_height, dpi, style) };
                assert!(used <= room && used >= 0);
                assert!(
                    !cards.is_empty(),
                    "{width}x{height} at {dpi} dpi, {room}px available"
                );
                assert!(cards.iter().any(|card| card.accent == Accent::Clock));
                let mut end = 0;
                for card in cards {
                    let b = card.bounds;
                    assert!(end <= b.left && b.left < b.right && b.right <= used);
                    assert!(b.top >= 0 && b.top < b.bottom && b.bottom <= bar_height);
                    end = b.right;
                }
            }
        }
    }
}
