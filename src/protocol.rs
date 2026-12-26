//! Lighting packets for the ITE 8258 controller (048d:c195).
//! Protocol taken from OpenRGB's LenovoUSBController_Gen7_8 (GPL-2.0-or-later).

pub const PACKET: usize = 960;
pub const REPORT_ID: u8 = 0x07;
pub const GET_ACTIVE_PROFILE: u8 = 0xCA;
pub const SAVE_PROFILE: u8 = 0xCB;
pub const GET_PROFILE: u8 = 0xCC;
pub const GET_BRIGHTNESS: u8 = 0xCD;
pub const SET_BRIGHTNESS: u8 = 0xCE;
/// Value 0 shows LampArray colours, 1 runs the stored profile. Undocumented: found by the
/// Lenovo Legion Toolkit project (pull request 556) and checked on a 15IAX10.
pub const LIVE_LIGHTING: u8 = 0xAA;
/// Marks a report listing the colours now showing, read without sending a command.
const SHOWN: u8 = 0x03;
/// The firmware's own profiles address LEDs 1 to 26.
pub const LEDS: std::ops::RangeInclusive<u16> = 1..=26;

pub type Packet = [u8; PACKET];
pub type Rgb = [u8; 3];

pub const EFFECTS: [(&str, u8); 7] = [
    ("screw", 0x01),
    ("rainbow", 0x02),
    ("change", 0x03),
    ("pulse", 0x04),
    ("wave", 0x05),
    ("smooth", 0x06),
    ("static", 0x0B),
];

pub fn effect_name(mode: u8) -> &'static str {
    EFFECTS.iter().find(|e| e.1 == mode).map_or("unknown", |e| e.0)
}

/// Screw and rainbow always use the keyboard's built-in colours.
pub fn has_fixed_colors(mode: u8) -> bool {
    matches!(mode, 0x01 | 0x02)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub mode: u8,
    pub speed: u8,
    pub spin: u8,
    pub direction: u8,
    pub color_mode: u8,
    pub colors: Vec<Rgb>,
    pub leds: Vec<u16>,
}

impl Group {
    pub fn effect(mode: u8, speed: u8, colors: Vec<Rgb>) -> Self {
        let has_colors = !has_fixed_colors(mode);
        Group {
            mode,
            speed,
            spin: u8::from(mode == 0x01),
            direction: if matches!(mode, 0x02 | 0x05) { 0x04 } else { 0 },
            // 0 = built-in colours, 1 = random, 2 = the listed colours
            color_mode: match (has_colors, colors.is_empty()) {
                (false, _) => 0,
                (true, true) => 1,
                (true, false) => 2,
            },
            colors,
            leds: LEDS.collect(),
        }
    }
}

pub fn command(cmd: u8, payload: &[u8], len: u16) -> Packet {
    let mut p = [0; PACKET];
    p[0] = REPORT_ID;
    p[1] = cmd;
    p[2..4].copy_from_slice(&len.to_le_bytes());
    p[4..4 + payload.len()].copy_from_slice(payload);
    p
}

pub fn encode_profile(profile: u8, groups: &[Group]) -> Result<Packet, String> {
    let mut b = vec![profile, 1, 1];
    for (i, g) in groups.iter().enumerate() {
        b.extend([i as u8 + 1, 6, 1, g.mode, 2, g.speed, 3, g.spin]);
        b.extend([4, g.direction, 5, g.color_mode, 6, 0]);
        b.push(g.colors.len() as u8);
        b.extend(g.colors.iter().flatten());
        b.push(g.leds.len() as u8);
        b.extend(g.leds.iter().flat_map(|l| l.to_le_bytes()));
    }
    if groups.len() > 255 || b.len() > PACKET - 4 {
        return Err("lighting profile is too big for one packet".into());
    }
    Ok(command(SAVE_PROFILE, &b, b.len() as u16))
}

/// Reads a GET_PROFILE reply. `None` means it was malformed.
pub fn decode_profile(p: &[u8]) -> Option<Vec<Group>> {
    if p.get(..2)? != [REPORT_ID, GET_PROFILE] {
        return None;
    }
    let mut it = p.get(7..)?.iter().copied();
    let mut groups = Vec::new();
    while it.next().unwrap_or(0) != 0 {
        let mut g = Group {
            mode: 0, speed: 0, spin: 0, direction: 0, color_mode: 0,
            colors: vec![], leds: vec![],
        };
        for _ in 0..it.next()? {
            let (key, value) = (it.next()?, it.next()?);
            match key {
                1 => g.mode = value,
                2 => g.speed = value,
                3 => g.spin = value,
                4 => g.direction = value,
                5 => g.color_mode = value,
                _ => {}
            }
        }
        for _ in 0..it.next()? {
            g.colors.push([it.next()?, it.next()?, it.next()?]);
        }
        for _ in 0..it.next()? {
            g.leds.push(u16::from_le_bytes([it.next()?, it.next()?]));
        }
        groups.push(g);
    }
    Some(groups)
}

/// Reads the colour each LED is showing, after brightness is applied. LEDs count from 1.
pub fn decode_shown(p: &[u8]) -> Option<Vec<(u16, Rgb)>> {
    if p.get(..2)? != [REPORT_ID, SHOWN] {
        return None;
    }
    let end = usize::from(u16::from_le_bytes([*p.get(2)?, *p.get(3)?]));
    let (entries, _) = p.get(4..end)?.as_chunks::<5>();
    Some(
        entries
            .iter()
            .map(|&[low, high, r, g, b]| (u16::from_le_bytes([low, high]), [r, g, b]))
            .collect(),
    )
}

pub fn parse_color(s: &str) -> Result<Rgb, String> {
    let named = match s {
        "red" => "ff0000",
        "green" => "00ff00",
        "blue" => "0000ff",
        "white" => "ffffff",
        "yellow" => "ffff00",
        "cyan" => "00ffff",
        "purple" => "8000ff",
        "pink" => "ff1493",
        "orange" => "ff5000",
        _ => s.trim_start_matches('#'),
    };
    if named.len() != 6 || !named.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("'{s}' is not a colour; use a name like red, or hex like ff8800"));
    }
    let n = u32::from_str_radix(named, 16).map_err(|e| e.to_string())?;
    Ok([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Start of the reply captured from a real 15IAX10.
    fn captured() -> Vec<u8> {
        let mut p = vec![7, 0xcc, 0xc0, 3, 4, 1, 1, 1, 6, 1, 6, 2, 2, 3, 0, 4, 0, 5, 1, 6, 0, 0, 0x1a];
        p.extend(LEDS.flat_map(|l| l.to_le_bytes()));
        p.resize(PACKET, 0);
        p
    }

    #[test]
    fn decodes_captured_profile() {
        assert_eq!(decode_profile(&captured()).unwrap(), [Group::effect(6, 2, vec![])]);
    }

    #[test]
    fn encoding_matches_captured_layout() {
        let p = encode_profile(4, &decode_profile(&captured()).unwrap()).unwrap();
        assert_eq!(p[4..], captured()[4..]);
        assert_eq!(p[..4], [7, 0xcb, 71, 0]);
    }

    #[test]
    fn colours_round_trip() {
        let groups = [
            Group::effect(0x0B, 2, vec![[1, 2, 3]]),
            Group::effect(5, 3, vec![[255, 0, 0], [0, 0, 255]]),
        ];
        let mut p = encode_profile(1, &groups).unwrap();
        p[1] = GET_PROFILE;
        assert_eq!(decode_profile(&p).unwrap(), groups);
    }

    #[test]
    fn decodes_shown_colours() {
        let mut p = vec![7, 3, 14, 0, 1, 0, 0x8d, 0, 0x8d, 2, 0, 1, 2, 3];
        p.resize(PACKET, 0);
        let shown = decode_shown(&p).unwrap();
        assert_eq!(shown, [(1, [0x8d, 0, 0x8d]), (2, [1, 2, 3])]);
        p[1] = GET_PROFILE;
        assert!(decode_shown(&p).is_none());
        assert!(decode_shown(&[7, 3, 0xff, 0xff, 0]).is_none());
        assert!(decode_shown(&[7, 3]).is_none());
    }

    #[test]
    fn rejects_bad_input() {
        assert!(decode_profile(&captured()[..30]).is_none());
        assert!(decode_profile(&[0; PACKET]).is_none());
        assert!(encode_profile(1, &vec![Group::effect(6, 2, vec![]); 20]).is_err());
        for bad in ["", "12345", "gggggg", "+12345", "é1234"] {
            assert!(parse_color(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_color("#ff8800").unwrap(), [255, 136, 0]);
    }
}
