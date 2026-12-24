//! Output reports: the 47-byte state block, wrapped as USB report 0x02 or
//! Bluetooth report 0x31.
//!
//! Only the sections whose "allow" flag is set are acted on by the
//! controller, so an [`Output`] with nothing set changes nothing.

use crate::trigger::{TriggerEffect, BLOCK};

pub const STATE_SIZE: usize = 47;
pub const USB_REPORT_ID: u8 = 0x02;
pub const USB_REPORT_SIZE: usize = 1 + STATE_SIZE;
pub const BT_REPORT_ID: u8 = 0x31;
pub const BT_REPORT_SIZE: usize = 78;

// flags0
const RUMBLE_EMULATION: u8 = 1 << 0;
/// The actuators follow the two motors, not the audio channels. Alone, with
/// no motor values, it leaves the motors as they are.
const RUMBLE_NOT_AUDIO: u8 = 1 << 1;
const ALLOW_RIGHT_TRIGGER: u8 = 1 << 2;
const ALLOW_LEFT_TRIGGER: u8 = 1 << 3;
// flags1
const ALLOW_LED_COLOR: u8 = 1 << 2;
const RESET_LIGHTS: u8 = 1 << 3;
const ALLOW_PLAYER_INDICATORS: u8 = 1 << 4;
// byte 38
const ALLOW_LIGHT_BRIGHTNESS: u8 = 1 << 0;
/// In place of [`RUMBLE_EMULATION`]; firmware 2.21 and newer.
const RUMBLE_EMULATION_2: u8 = 1 << 2;

const OFF_FLAGS0: usize = 0;
const OFF_FLAGS1: usize = 1;
const OFF_RUMBLE_RIGHT: usize = 2;
const OFF_RUMBLE_LEFT: usize = 3;
const OFF_RIGHT_TRIGGER: usize = 10;
const OFF_LEFT_TRIGGER: usize = 21;
const OFF_TIMESTAMP: usize = 32;
const OFF_FLAGS38: usize = 38;
const OFF_BRIGHTNESS: usize = 42;
const OFF_PLAYER_LEDS: usize = 43;
const OFF_LED_RED: usize = 44;

/// The five white player LEDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerLeds {
    /// 0..=5 lit the way the PS5 itself does it.
    Player(u8),
    /// A raw 5-bit bitmap.
    Raw(u8),
}

impl PlayerLeds {
    pub fn bitmap(self) -> u8 {
        match self {
            PlayerLeds::Player(n) => match n {
                0 => 0x00,
                1 => 0x04,
                2 => 0x06,
                3 => 0x15,
                4 => 0x1B,
                _ => 0x1F,
            },
            PlayerLeds::Raw(bits) => bits & 0x1F,
        }
    }
}

/// How a report speaks of the motors. [`crate::DualSense`] decides it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Motors {
    /// The way of newer firmware, which the kernel and SDL prefer. The old
    /// one is 1.6 times as strong (measured on the cable).
    pub modern: bool,
    /// In a report without motor values: leave them on if they are, for
    /// another program may be driving them. The sound does not vibrate
    /// again until a report that says nothing.
    pub keep: bool,
}

/// What to change on the controller. Every field is optional.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// Lightbar colour (the brightness of the lightbar is done by scaling
    /// the colour; see [`scale_color`]).
    pub lightbar: Option<(u8, u8, u8)>,
    /// Player-LED brightness: 0 bright, 1 mid, 2 dim. Dims only the player
    /// LEDs, not the lightbar.
    pub led_brightness: Option<u8>,
    pub player_leds: Option<PlayerLeds>,
    /// `(right, left)`: right is the light motor, left the heavy one. A
    /// report without it stops them: see [`crate::DualSense::send`].
    pub rumble: Option<(u8, u8)>,
    pub right_trigger: Option<TriggerEffect>,
    pub left_trigger: Option<TriggerEffect>,
    /// Releases the LEDs from the wireless firmware. Send it once per
    /// connection, in its own report: combined with a colour the colour
    /// came out wrong.
    pub reset_lights: bool,
    pub timestamp: u32,
}

impl Output {
    pub fn state(&self) -> [u8; STATE_SIZE] {
        self.state_with(Motors::default())
    }

    pub fn state_with(&self, motors: Motors) -> [u8; STATE_SIZE] {
        let mut s = [0u8; STATE_SIZE];
        let (mut f0, mut f1, mut f38) = (0u8, 0u8, 0u8);

        if let Some((right, left)) = self.rumble {
            s[OFF_RUMBLE_RIGHT] = right;
            s[OFF_RUMBLE_LEFT] = left;
            // Rumble emulated on the haptic actuators (a DualSense has no
            // rotating weights).
            // To stop, one bit only: the audio gets the actuators back.
            if (right, left) == (0, 0) {
                f0 |= RUMBLE_EMULATION;
            } else {
                f0 |= RUMBLE_NOT_AUDIO;
                if motors.modern { f38 |= RUMBLE_EMULATION_2 } else { f0 |= RUMBLE_EMULATION }
            }
        } else if motors.keep {
            f0 |= RUMBLE_NOT_AUDIO;
        }
        if let Some(effect) = &self.right_trigger {
            s[OFF_RIGHT_TRIGGER..OFF_RIGHT_TRIGGER + BLOCK].copy_from_slice(&effect.block());
            f0 |= ALLOW_RIGHT_TRIGGER;
        }
        if let Some(effect) = &self.left_trigger {
            s[OFF_LEFT_TRIGGER..OFF_LEFT_TRIGGER + BLOCK].copy_from_slice(&effect.block());
            f0 |= ALLOW_LEFT_TRIGGER;
        }
        if let Some((r, g, b)) = self.lightbar {
            s[OFF_LED_RED] = r;
            s[OFF_LED_RED + 1] = g;
            s[OFF_LED_RED + 2] = b;
            f1 |= ALLOW_LED_COLOR;
        }
        if self.reset_lights {
            f1 |= RESET_LIGHTS;
        }
        if let Some(level) = self.led_brightness {
            s[OFF_BRIGHTNESS] = level.min(2);
            f38 |= ALLOW_LIGHT_BRIGHTNESS;
        }
        if let Some(leds) = self.player_leds {
            s[OFF_PLAYER_LEDS] = leds.bitmap();
            f1 |= ALLOW_PLAYER_INDICATORS;
        }
        s[OFF_FLAGS0] = f0;
        s[OFF_FLAGS1] = f1;
        s[OFF_FLAGS38] = f38;
        s[OFF_TIMESTAMP..OFF_TIMESTAMP + 4].copy_from_slice(&self.timestamp.to_le_bytes());
        s
    }

    /// USB output report (also what the DS5Dongle expects).
    pub fn usb_report(&self) -> [u8; USB_REPORT_SIZE] {
        self.usb_report_with(Motors::default())
    }

    pub fn usb_report_with(&self, motors: Motors) -> [u8; USB_REPORT_SIZE] {
        let mut r = [0u8; USB_REPORT_SIZE];
        r[0] = USB_REPORT_ID;
        r[1..].copy_from_slice(&self.state_with(motors));
        r
    }

    /// Bluetooth output report: `0x31`, sequence in the high nibble, tag
    /// `0x10`, the state block, padding, and a CRC32 of `[0xA2] + report`
    /// (the 0xA2 seed is the BT HID "output" header).
    pub fn bt_report(&self, sequence: u8) -> [u8; BT_REPORT_SIZE] {
        self.bt_report_with(sequence, Motors::default())
    }

    pub fn bt_report_with(&self, sequence: u8, motors: Motors) -> [u8; BT_REPORT_SIZE] {
        let mut r = [0u8; BT_REPORT_SIZE];
        r[0] = BT_REPORT_ID;
        r[1] = (sequence & 0x0F) << 4;
        r[2] = 0x10;
        r[3..3 + STATE_SIZE].copy_from_slice(&self.state_with(motors));
        let crc = bt_crc(&r[..BT_REPORT_SIZE - 4]);
        r[BT_REPORT_SIZE - 4..].copy_from_slice(&crc.to_le_bytes());
        r
    }
}

/// CRC32 the controller checks on Bluetooth output reports.
pub fn bt_crc(report_without_crc: &[u8]) -> u32 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&[0xA2]);
    hasher.update(report_without_crc);
    hasher.finalize()
}

/// Lightbar brightness 0..=255 applied by scaling the colour, the way
/// `dualsensectl` does it.
pub fn scale_color((r, g, b): (u8, u8, u8), brightness: u8) -> (u8, u8, u8) {
    // Rounded, like the Python app's `round(c * b / 255)`; c*b/255 never
    // lands exactly on .5, so half-up and half-even agree.
    let s = |c: u8| ((c as u32 * brightness as u32 * 2 + 255) / 510) as u8;
    (s(r), s(g), s(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_output_changes_nothing() {
        let s = Output::default().state();
        assert!(s.iter().all(|&b| b == 0));
    }

    #[test]
    fn lightbar_sets_color_and_its_flag() {
        let s = Output { lightbar: Some((1, 2, 3)), ..Default::default() }.state();
        assert_eq!(s[1], ALLOW_LED_COLOR);
        assert_eq!(&s[44..47], &[1, 2, 3]);
        assert_eq!(s[0], 0);
    }

    #[test]
    fn player_leds_use_the_ps5_patterns() {
        let s = Output { player_leds: Some(PlayerLeds::Player(3)), ..Default::default() }.state();
        assert_eq!(s[43], 0x15);
        assert_eq!(s[1], ALLOW_PLAYER_INDICATORS);
        assert_eq!(PlayerLeds::Raw(0xFF).bitmap(), 0x1F);
    }

    #[test]
    fn rumble_takes_the_actuators_and_gives_them_back() {
        let of = |rumble| Output { rumble: Some(rumble), ..Default::default() }.state();
        // Both bits, as the kernel and SDL do: without the second nothing
        // vibrates on the cable, nor with the dongle's own firmware.
        let s = of((10, 200));
        assert_eq!((s[0], s[2], s[3]), (0x03, 10, 200));
        assert_eq!(of((0, 1))[0], 0x03, "one motor is enough");
        // Stopped: the second bit would keep the sound from vibrating.
        assert_eq!(of((0, 0))[0], 0x01);
    }

    #[test]
    fn newer_firmware_has_a_bit_of_its_own() {
        let modern = Motors { modern: true, keep: false };
        let of = |rumble| Output { rumble: Some(rumble), ..Default::default() }.state_with(modern);
        let s = of((10, 200));
        assert_eq!((s[0], s[38], s[2], s[3]), (0x02, 0x04, 10, 200), "as `hid-playstation` writes it");
        assert_eq!((of((0, 0))[0], of((0, 0))[38]), (0x01, 0));
    }

    #[test]
    fn a_report_can_leave_the_motors_alone() {
        let keep = Motors { modern: true, keep: true };
        let s = Output { left_trigger: Some(TriggerEffect::Off), ..Default::default() }.state_with(keep);
        assert_eq!((s[0], s[38], s[2], s[3]), (ALLOW_LEFT_TRIGGER | 0x02, 0, 0, 0));
        // What it says about them itself counts more.
        assert_eq!(Output { rumble: Some((0, 0)), ..Default::default() }.state_with(keep)[0], 0x01);
    }

    #[test]
    fn triggers_go_to_their_blocks() {
        let weapon = TriggerEffect::from_args("weapon", &[2, 6, 8]).unwrap();
        let s = Output { right_trigger: Some(weapon.clone()), left_trigger: Some(TriggerEffect::Off), ..Default::default() }.state();
        assert_eq!(s[0], ALLOW_RIGHT_TRIGGER | ALLOW_LEFT_TRIGGER);
        assert_eq!(&s[10..21], &weapon.block());
        assert_eq!(s[21], 0x05);
    }

    #[test]
    fn brightness_is_clamped_to_dim() {
        let s = Output { led_brightness: Some(9), ..Default::default() }.state();
        assert_eq!((s[38], s[42]), (ALLOW_LIGHT_BRIGHTNESS, 2));
    }

    #[test]
    fn usb_report_is_id_plus_state() {
        let out = Output { lightbar: Some((9, 8, 7)), ..Default::default() };
        let r = out.usb_report();
        assert_eq!(r[0], 0x02);
        assert_eq!(&r[1..], &out.state());
    }

    #[test]
    fn bt_report_carries_state_and_a_valid_crc() {
        let out = Output { lightbar: Some((255, 0, 0)), ..Default::default() };
        let r = out.bt_report(3);
        assert_eq!((r[0], r[1], r[2]), (0x31, 0x30, 0x10));
        assert_eq!(&r[3..50], &out.state());
        let stored = u32::from_le_bytes(r[74..78].try_into().unwrap());
        assert_eq!(stored, bt_crc(&r[..74]));
    }

    #[test]
    fn crc_is_ieee_crc32_with_the_a2_seed() {
        // CRC-32/ISO-HDLC of the single byte 0xA2 followed by nothing.
        let mut h = crc32fast::Hasher::new();
        h.update(&[0xA2]);
        assert_eq!(bt_crc(&[]), h.finalize());
    }

    #[test]
    fn color_scaling_matches_dualsensectl() {
        assert_eq!(scale_color((255, 128, 0), 255), (255, 128, 0));
        assert_eq!(scale_color((255, 128, 0), 0), (0, 0, 0));
        assert_eq!(scale_color((200, 100, 50), 128), (100, 50, 25));
    }
}
