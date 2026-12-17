pub const MAGIC: &[u8; 4] = b"YTAL";
pub const VERSION: u8 = 3;
pub const SAMPLE_COUNT: usize = 32;
pub const LEFT_SAMPLE_COUNT: usize = 16;

pub const PACKET_FRAME: u8 = 1;
pub const PACKET_CONFIG: u8 = 2;
pub const PACKET_INACTIVE: u8 = 3;

pub const FRAME_PACKET_SIZE: usize = 172;
pub const CONFIG_PACKET_SIZE: usize = 54;
pub const INACTIVE_PACKET_SIZE: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendModePref {
    Auto = 0,
    Additive = 1,
    SoftTint = 2,
}

impl BlendModePref {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Additive,
            2 => Self::SoftTint,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FramePacket {
    pub active: bool,
    pub sample_from_desktop: bool,
    pub pre_processed: bool,
    pub video_left_ratio: f32,
    pub video_right_ratio: f32,
    pub video_top_px: f32,
    pub video_height_px: f32,
    pub top_chrome_hint_px: u16,
    pub left_chrome_hint_px: u16,
    pub samples: [[u8; 3]; SAMPLE_COUNT],
    pub left_samples: [[u8; 3]; LEFT_SAMPLE_COUNT],
}

impl Default for FramePacket {
    fn default() -> Self {
        Self {
            active: false,
            sample_from_desktop: false,
            pre_processed: false,
            video_left_ratio: 0.0,
            video_right_ratio: 1.0,
            video_top_px: 56.0,
            video_height_px: 540.0,
            top_chrome_hint_px: 0,
            left_chrome_hint_px: 0,
            samples: [[0; 3]; SAMPLE_COUNT],
            left_samples: [[0; 3]; LEFT_SAMPLE_COUNT],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyncedConfig {
    pub enabled: bool,
    pub direction_top: bool,
    pub direction_left: bool,
    pub direction_right: bool,
    pub is_dark_theme: bool,
    pub fixed_position: bool,
    pub hide_tab_on_hover: bool,
    pub blend_mode: BlendModePref,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub blur2: f32,
    pub spread: f32,
    pub spread_fade_start: f32,
    pub spread_fade_curve: f32,
    pub frame_fading: f32,
    pub flicker_reduction: f32,
    pub bar_opacity: f32,
    pub framerate_limit: u16,
}

impl Default for SyncedConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            direction_top: true,
            direction_left: true,
            direction_right: true,
            is_dark_theme: true,
            fixed_position: false,
            hide_tab_on_hover: true,
            blend_mode: BlendModePref::Auto,
            brightness: 100.0,
            contrast: 100.0,
            saturation: 100.0,
            vibrance: 100.0,
            blur2: 30.0,
            spread: 17.0,
            spread_fade_start: 15.0,
            spread_fade_curve: 35.0,
            frame_fading: 1.5,
            flicker_reduction: 0.0,
            bar_opacity: 100.0,
            framerate_limit: 60,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Packet {
    Frame(FramePacket),
    Config(SyncedConfig),
    Inactive,
}

fn read_f32(buf: &[u8], offset: usize) -> f32 {
    let v = f32::from_le_bytes([
        buf[offset],
        buf[offset + 1],
        buf[offset + 2],
        buf[offset + 3],
    ]);
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

fn read_u16(buf: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([buf[offset], buf[offset + 1]])
}

pub fn parse_packet(buf: &[u8]) -> Option<Packet> {
    if buf.len() < INACTIVE_PACKET_SIZE {
        return None;
    }
    if &buf[0..4] != MAGIC || buf[4] != VERSION {
        return None;
    }

    match buf[5] {
        PACKET_FRAME => {
            if buf.len() < FRAME_PACKET_SIZE {
                return None;
            }
            let active = (buf[6] & 0x01) != 0;
            let sample_from_desktop = (buf[6] & 0x02) != 0;
            let pre_processed = (buf[6] & 0x04) != 0;
            let video_left_ratio = read_f32(buf, 8);
            let video_right_ratio = read_f32(buf, 12);
            let video_top_px = read_f32(buf, 16);
            let video_height_px = read_f32(buf, 20);
            let top_chrome_hint_px = read_u16(buf, 24);
            let left_chrome_hint_px = read_u16(buf, 26);

            let mut samples = [[0u8; 3]; SAMPLE_COUNT];
            for (i, sample) in samples.iter_mut().enumerate() {
                let base = 28 + i * 3;
                sample[0] = buf[base];
                sample[1] = buf[base + 1];
                sample[2] = buf[base + 2];
            }

            let mut left_samples = [[0u8; 3]; LEFT_SAMPLE_COUNT];
            for (i, sample) in left_samples.iter_mut().enumerate() {
                let base = 124 + i * 3;
                sample[0] = buf[base];
                sample[1] = buf[base + 1];
                sample[2] = buf[base + 2];
            }

            Some(Packet::Frame(FramePacket {
                active,
                sample_from_desktop,
                pre_processed,
                video_left_ratio,
                video_right_ratio,
                video_top_px,
                video_height_px,
                top_chrome_hint_px,
                left_chrome_hint_px,
                samples,
                left_samples,
            }))
        }
        PACKET_CONFIG => {
            if buf.len() < CONFIG_PACKET_SIZE {
                return None;
            }
            let flags = buf[6];
            let blend_mode = BlendModePref::from_u8(buf[7]);

            Some(Packet::Config(SyncedConfig {
                enabled: (flags & (1 << 0)) != 0,
                direction_top: (flags & (1 << 1)) != 0,
                direction_left: (flags & (1 << 2)) != 0,
                direction_right: (flags & (1 << 3)) != 0,
                is_dark_theme: (flags & (1 << 4)) != 0,
                fixed_position: (flags & (1 << 5)) != 0,
                hide_tab_on_hover: (flags & (1 << 6)) != 0,
                blend_mode,
                brightness: read_f32(buf, 8).clamp(0.0, 400.0),
                contrast: read_f32(buf, 12).clamp(0.0, 400.0),
                saturation: read_f32(buf, 16).clamp(0.0, 400.0),
                vibrance: read_f32(buf, 20).clamp(0.0, 200.0),
                blur2: read_f32(buf, 24).clamp(0.0, 100.0),
                spread: read_f32(buf, 28).clamp(0.0, 400.0),
                spread_fade_start: read_f32(buf, 32).clamp(-50.0, 100.0),
                spread_fade_curve: read_f32(buf, 36).clamp(1.0, 100.0),
                frame_fading: read_f32(buf, 40).clamp(0.0, 25.0),
                flicker_reduction: read_f32(buf, 44).clamp(0.0, 100.0),
                bar_opacity: read_f32(buf, 48).clamp(0.0, 200.0),
                framerate_limit: read_u16(buf, 52).min(120),
            }))
        }
        PACKET_INACTIVE => Some(Packet::Inactive),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_frame_packet() {
        let mut buf = [0u8; FRAME_PACKET_SIZE];
        buf[0..4].copy_from_slice(MAGIC);
        buf[4] = VERSION;
        buf[5] = PACKET_FRAME;
        buf[6] = 1;
        buf[8..12].copy_from_slice(&0.15f32.to_le_bytes());
        buf[12..16].copy_from_slice(&0.85f32.to_le_bytes());
        buf[16..20].copy_from_slice(&56.0f32.to_le_bytes());
        buf[20..24].copy_from_slice(&720.0f32.to_le_bytes());
        buf[24..26].copy_from_slice(&88u16.to_le_bytes());
        buf[26..28].copy_from_slice(&240u16.to_le_bytes());
        buf[28] = 250;
        buf[29] = 120;
        buf[30] = 40;
        buf[28 + 31 * 3] = 10;
        buf[28 + 31 * 3 + 1] = 20;
        buf[28 + 31 * 3 + 2] = 30;
        buf[124] = 77;
        buf[125] = 88;
        buf[126] = 99;

        let parsed = parse_packet(&buf).expect("valid frame packet");
        match parsed {
            Packet::Frame(f) => {
                assert!(f.active);
                assert!((f.video_left_ratio - 0.15).abs() < 1e-6);
                assert!((f.video_right_ratio - 0.85).abs() < 1e-6);
                assert!((f.video_top_px - 56.0).abs() < 1e-6);
                assert!((f.video_height_px - 720.0).abs() < 1e-6);
                assert_eq!(f.top_chrome_hint_px, 88);
                assert_eq!(f.left_chrome_hint_px, 240);
                assert_eq!(f.samples[0], [250, 120, 40]);
                assert_eq!(f.samples[31], [10, 20, 30]);
                assert_eq!(f.left_samples[0], [77, 88, 99]);
            }
            _ => panic!("expected frame packet"),
        }
    }

    #[test]
    fn parses_config_packet() {
        let mut buf = [0u8; CONFIG_PACKET_SIZE];
        buf[0..4].copy_from_slice(MAGIC);
        buf[4] = VERSION;
        buf[5] = PACKET_CONFIG;
        buf[6] = 0b0111_1111;
        buf[7] = 2; // SoftTint
        buf[8..12].copy_from_slice(&135.0f32.to_le_bytes());
        buf[12..16].copy_from_slice(&110.0f32.to_le_bytes());
        buf[16..20].copy_from_slice(&125.0f32.to_le_bytes());
        buf[20..24].copy_from_slice(&150.0f32.to_le_bytes());
        buf[24..28].copy_from_slice(&45.0f32.to_le_bytes());
        buf[28..32].copy_from_slice(&80.0f32.to_le_bytes());
        buf[32..36].copy_from_slice(&10.0f32.to_le_bytes());
        buf[36..40].copy_from_slice(&40.0f32.to_le_bytes());
        buf[40..44].copy_from_slice(&1.5f32.to_le_bytes());
        buf[44..48].copy_from_slice(&25.0f32.to_le_bytes());
        buf[48..52].copy_from_slice(&120.0f32.to_le_bytes());
        buf[52..54].copy_from_slice(&30u16.to_le_bytes());

        let parsed = parse_packet(&buf).expect("valid config packet");
        match parsed {
            Packet::Config(c) => {
                assert!(c.enabled && c.direction_top && c.direction_left && c.direction_right);
                assert!(c.is_dark_theme && c.fixed_position && c.hide_tab_on_hover);
                assert_eq!(c.blend_mode, BlendModePref::SoftTint);
                assert!((c.brightness - 135.0).abs() < 1e-6);
                assert!((c.vibrance - 150.0).abs() < 1e-6);
                assert!((c.frame_fading - 1.5).abs() < 1e-6);
                assert_eq!(c.framerate_limit, 30);
            }
            _ => panic!("expected config packet"),
        }
    }

    #[test]
    fn rejects_invalid_or_truncated_packets() {
        assert_eq!(parse_packet(b"BAD!"), None);
        assert_eq!(parse_packet(b"YTAL\x03\x01\x01\x00"), None);
        assert_eq!(parse_packet(b"YTAL\x03\x02\x01\x00"), None);
        assert_eq!(
            parse_packet(b"YTAL\x03\x03\x00\x00"),
            Some(Packet::Inactive)
        );
    }
}
