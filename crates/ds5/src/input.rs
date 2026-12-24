//! Input reports: USB `0x01` (body at +1) and Bluetooth `0x31` (body at +2).

pub const REPORT_USB: u8 = 0x01;
pub const REPORT_BT: u8 = 0x31;

/// Accelerometer counts per g.
pub const ACCEL_PER_G: f32 = 8192.0;
/// Touchpad coordinate range.
pub const TOUCH_RANGE: (u16, u16) = (1920, 1080);

mod body {
    pub const STICK_LX: usize = 0;
    pub const STICK_LY: usize = 1;
    pub const STICK_RX: usize = 2;
    pub const STICK_RY: usize = 3;
    pub const TRIGGER_L: usize = 4;
    pub const TRIGGER_R: usize = 5;
    pub const SEQUENCE: usize = 6;
    pub const KEYS: usize = 7;
    pub const GYRO: usize = 15;
    pub const ACCEL: usize = 21;
    pub const TOUCH: usize = 32;
    pub const STATUS0: usize = 52;
    pub const STATUS1: usize = 53;
}

/// Every button, in a fixed order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Button {
    Square, Cross, Circle, Triangle,
    L1, R1, L2, R2, Create, Options, L3, R3,
    Ps, Touchpad, Mute,
    Up, Down, Left, Right,
}

impl Button {
    pub const ALL: [Button; 19] = [
        Button::Square, Button::Cross, Button::Circle, Button::Triangle,
        Button::L1, Button::R1, Button::L2, Button::R2, Button::Create, Button::Options,
        Button::L3, Button::R3, Button::Ps, Button::Touchpad, Button::Mute,
        Button::Up, Button::Down, Button::Left, Button::Right,
    ];

    /// Same names as the Python app and the controller artwork layers.
    pub fn name(self) -> &'static str {
        match self {
            Button::Square => "square", Button::Cross => "cross", Button::Circle => "circle",
            Button::Triangle => "triangle", Button::L1 => "l1", Button::R1 => "r1",
            Button::L2 => "l2", Button::R2 => "r2", Button::Create => "create",
            Button::Options => "options", Button::L3 => "l3", Button::R3 => "r3",
            Button::Ps => "ps", Button::Touchpad => "touchpad", Button::Mute => "mute",
            Button::Up => "up", Button::Down => "down", Button::Left => "left", Button::Right => "right",
        }
    }

    fn bit(self) -> u32 {
        1 << (self as u32)
    }
}

/// One snapshot of the controller.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InputState {
    pub report_id: u8,
    buttons: u32,
    /// `(x, y)` in -1.0..=1.0, centre at 0.
    pub left_stick: (f32, f32),
    pub right_stick: (f32, f32),
    /// Raw 0..=255.
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub sequence: u8,
    pub gyro: [i16; 3],
    pub accel: [i16; 3],
    /// Active fingers only, `(x, y)` in [`TOUCH_RANGE`].
    pub touches: Vec<(u16, u16)>,
    /// Percent (level*10+5, the same value the kernel reports).
    pub battery: Option<u8>,
    pub charging: bool,
    pub headphones: bool,
    pub mic_muted: bool,
}

impl InputState {
    pub fn is_pressed(&self, button: Button) -> bool {
        self.buttons & button.bit() != 0
    }

    pub fn pressed(&self) -> Vec<Button> {
        Button::ALL.into_iter().filter(|&b| self.is_pressed(b)).collect()
    }

    pub fn dpad(&self) -> Vec<Button> {
        [Button::Up, Button::Down, Button::Left, Button::Right]
            .into_iter()
            .filter(|&b| self.is_pressed(b))
            .collect()
    }

    pub fn accel_g(&self) -> [f32; 3] {
        self.accel.map(|v| v as f32 / ACCEL_PER_G)
    }

    fn set(&mut self, button: Button, down: bool) {
        if down {
            self.buttons |= button.bit();
        } else {
            self.buttons &= !button.bit();
        }
    }
}

fn axis(value: u8) -> f32 {
    2.0 * value as f32 / 255.0 - 1.0
}

/// Decodes a raw report. `None` for anything that is not a full input report.
pub fn parse(data: &[u8]) -> Option<InputState> {
    let (&report_id, _) = data.split_first()?;
    let (shift, min_len) = match report_id {
        REPORT_USB => (1, 63),
        REPORT_BT => (2, 78),
        _ => return None,
    };
    if data.len() < min_len {
        return None;
    }
    let at = |field: usize| field + shift;
    let i16_at = |off: usize| i16::from_le_bytes([data[off], data[off + 1]]);

    let mut s = InputState { report_id, ..Default::default() };
    s.left_stick = (axis(data[at(body::STICK_LX)]), axis(data[at(body::STICK_LY)]));
    s.right_stick = (axis(data[at(body::STICK_RX)]), axis(data[at(body::STICK_RY)]));
    s.left_trigger = data[at(body::TRIGGER_L)];
    s.right_trigger = data[at(body::TRIGGER_R)];
    s.sequence = data[at(body::SEQUENCE)];

    let keys = at(body::KEYS);
    let (k0, k1, k2) = (data[keys], data[keys + 1], data[keys + 2]);
    for (button, byte, bit) in [
        (Button::Square, k0, 0x10), (Button::Cross, k0, 0x20),
        (Button::Circle, k0, 0x40), (Button::Triangle, k0, 0x80),
        (Button::L1, k1, 0x01), (Button::R1, k1, 0x02), (Button::L2, k1, 0x04),
        (Button::R2, k1, 0x08), (Button::Create, k1, 0x10), (Button::Options, k1, 0x20),
        (Button::L3, k1, 0x40), (Button::R3, k1, 0x80),
        (Button::Ps, k2, 0x01), (Button::Touchpad, k2, 0x02), (Button::Mute, k2, 0x04),
    ] {
        s.set(button, byte & bit != 0);
    }
    // Hat: 0 = up, clockwise; 8 = released.
    let (up, right, down, left) = match k0 & 0x0F {
        0 => (true, false, false, false),
        1 => (true, true, false, false),
        2 => (false, true, false, false),
        3 => (false, true, true, false),
        4 => (false, false, true, false),
        5 => (false, false, true, true),
        6 => (false, false, false, true),
        7 => (true, false, false, true),
        _ => (false, false, false, false),
    };
    s.set(Button::Up, up);
    s.set(Button::Right, right);
    s.set(Button::Down, down);
    s.set(Button::Left, left);

    let g = at(body::GYRO);
    s.gyro = [i16_at(g), i16_at(g + 2), i16_at(g + 4)];
    let a = at(body::ACCEL);
    s.accel = [i16_at(a), i16_at(a + 2), i16_at(a + 4)];

    // Two fingers, 4 bytes each. Bit 7 of the id byte means "no contact";
    // x/y are two 12-bit fields packed in three bytes.
    let touch = at(body::TOUCH);
    for finger in 0..2 {
        let base = touch + finger * 4;
        if base + 3 >= data.len() {
            break;
        }
        if data[base] & 0x80 != 0 {
            continue;
        }
        let x = (((data[base + 2] & 0x0F) as u16) << 8) | data[base + 1] as u16;
        let y = ((data[base + 3] as u16) << 4) | (data[base + 2] >> 4) as u16;
        s.touches.push((x, y));
    }

    if let Some(&raw) = data.get(at(body::STATUS0)) {
        // Level 0..=10; the kernel and dualsensectl report the middle of
        // the band (level*10+5) -- measured: level 8 shows as 85% in both.
        s.battery = Some(((raw & 0x0F) * 10 + 5).min(100));
        // 0x0 discharging, 0x1 charging, 0x2 full.
        s.charging = matches!(raw >> 4, 0x1 | 0x2);
    }
    if let Some(&raw) = data.get(at(body::STATUS1)) {
        // Bit 1 is a microphone on the jack (as in the kernel's driver).
        s.headphones = raw & 0x01 != 0;
        s.mic_muted = raw & 0x04 != 0;
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    /// A real idle report captured from a DualSense (Python test_input.py).
    fn real() -> Vec<u8> {
        hex(concat!(
            "017e83797f000001080000002bd54dc10200fdff",
            "fcff58fdfc1eeb01ed27ec451181477443800000",
            "003f090900000000008c2eec45181000e115c2fb",
            "6c79e7ed"
        ))
    }

    /// A 64-byte USB report with sticks centred, d-pad released and no touches.
    fn usb(fields: &[(usize, u8)]) -> Vec<u8> {
        let mut d = vec![0u8; 64];
        d[0] = REPORT_USB;
        d[1..5].fill(0x80);
        d[8] = 0x08;
        d[33] = 0x80;
        d[37] = 0x80;
        for &(off, v) in fields {
            d[off] = v;
        }
        d
    }

    #[test]
    fn the_real_packet_parses_idle() {
        let s = parse(&real()).unwrap();
        assert_eq!(s.report_id, REPORT_USB);
        assert!(s.pressed().is_empty());
        assert!(s.touches.is_empty());
        assert!(s.left_stick.0.abs() < 0.1 && s.right_stick.1.abs() < 0.1);
        assert_eq!((s.left_trigger, s.right_trigger), (0, 0));
        assert_eq!(s.battery, Some(85));
        assert!(s.charging);
        let g = s.accel_g();
        let magnitude = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
        assert!((magnitude - 1.0).abs() < 0.1, "{magnitude}");
        assert!(s.gyro.iter().all(|v| v.abs() < 50));
    }

    #[test]
    fn the_jack_and_the_mute_have_their_own_bits() {
        let of = |raw: u8| parse(&usb(&[(1 + body::STATUS1, raw)])).map(|s| (s.headphones, s.mic_muted)).unwrap();
        assert_eq!((of(0x01), of(0x02), of(0x04)), ((true, false), (false, false), (false, true)));
    }

    #[test]
    fn face_shoulder_and_system_buttons() {
        for (off, bit, button) in [
            (8, 0x10, Button::Square), (8, 0x20, Button::Cross), (8, 0x40, Button::Circle),
            (8, 0x80, Button::Triangle), (9, 0x01, Button::L1), (9, 0x02, Button::R1),
            (9, 0x10, Button::Create), (9, 0x20, Button::Options), (9, 0x40, Button::L3),
            (9, 0x80, Button::R3), (10, 0x01, Button::Ps), (10, 0x02, Button::Touchpad),
            (10, 0x04, Button::Mute),
        ] {
            let mut d = usb(&[]);
            d[off] |= bit;
            assert!(parse(&d).unwrap().is_pressed(button), "{button:?}");
        }
    }

    #[test]
    fn the_hat_becomes_directions_without_leaking() {
        let s = parse(&usb(&[(8, 0x01)])).unwrap();
        assert_eq!(s.dpad(), vec![Button::Up, Button::Right]);
        assert!(!s.is_pressed(Button::Square) && !s.is_pressed(Button::Cross));
        assert!(parse(&usb(&[])).unwrap().dpad().is_empty());
    }

    #[test]
    fn sticks_do_not_swap_and_reach_the_ends() {
        let s = parse(&usb(&[(1, 0x00), (3, 0xFF)])).unwrap();
        assert!((s.left_stick.0 + 1.0).abs() < 0.01);
        assert!((s.right_stick.0 - 1.0).abs() < 0.01);
    }

    #[test]
    fn triggers_are_raw_bytes() {
        let s = parse(&usb(&[(5, 200), (6, 37)])).unwrap();
        assert_eq!((s.left_trigger, s.right_trigger), (200, 37));
    }

    fn touch(d: &mut [u8], finger: usize, x: u16, y: u16) {
        let base = 33 + finger * 4;
        d[base] = 0;
        d[base + 1] = (x & 0xFF) as u8;
        d[base + 2] = (((y & 0x0F) << 4) | ((x >> 8) & 0x0F)) as u8;
        d[base + 3] = ((y >> 4) & 0xFF) as u8;
    }

    #[test]
    fn touches_unpack_twelve_bit_fields() {
        let mut d = usb(&[]);
        touch(&mut d, 0, 100, 200);
        touch(&mut d, 1, 1919, 1079);
        assert_eq!(parse(&d).unwrap().touches, vec![(100, 200), (1919, 1079)]);
    }

    #[test]
    fn bluetooth_reports_are_shifted_by_one() {
        let usb_report = usb(&[(5, 99), (8, 0x28)]);
        let mut bt = vec![0u8; 78];
        bt[0] = REPORT_BT;
        bt[2..65].copy_from_slice(&usb_report[1..64]);
        let s = parse(&bt).unwrap();
        assert_eq!(s.left_trigger, 99);
        assert!(s.is_pressed(Button::Cross));
    }

    #[test]
    fn short_or_foreign_reports_are_refused() {
        assert!(parse(&[]).is_none());
        assert!(parse(&usb(&[])[..40]).is_none());
        assert!(parse(&[0x05; 64]).is_none());
    }
}
