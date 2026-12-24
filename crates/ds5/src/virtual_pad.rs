//! Virtual controllers fed by the DualSense's input, for games that do not
//! speak DualSense:
//!
//! - [`Xbox360Pad`]: uinput, identity `045e:028e` "Microsoft X-Box 360 pad"
//!   (what `xpad` publishes), which SDL maps as an Xbox 360 controller.
//! - [`DualShock4`]: UHID, `054c:05c4`, with a real report descriptor. UHID
//!   and not uinput because a uinput device has no **hidraw** node, and
//!   PlayStation-aware games look for one; with UHID the kernel's
//!   `hid_playstation` binds it and publishes the full set (gamepad,
//!   motion, touchpad, hidraw).
//!
//! Adaptive triggers keep going through the DualSense's own hidraw, which
//! these modes never close.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

use crate::input::{Button, InputState, TOUCH_RANGE};

// ------------------------------------------------------------------ uinput

pub const UINPUT: &str = "/dev/uinput";

const fn ioc(dir: u64, ty: u8, nr: u64, size: u64) -> u64 {
    (dir << 30) | (size << 16) | ((ty as u64) << 8) | nr
}
const IOC_NONE: u64 = 0;
const IOC_WRITE: u64 = 1;
const UI_DEV_CREATE: u64 = ioc(IOC_NONE, b'U', 1, 0);
const UI_DEV_DESTROY: u64 = ioc(IOC_NONE, b'U', 2, 0);
const UI_DEV_SETUP: u64 = ioc(IOC_WRITE, b'U', 3, 92);
const UI_ABS_SETUP: u64 = ioc(IOC_WRITE, b'U', 4, 28);
const UI_SET_EVBIT: u64 = ioc(IOC_WRITE, b'U', 100, 4);
const UI_SET_KEYBIT: u64 = ioc(IOC_WRITE, b'U', 101, 4);
const UI_SET_ABSBIT: u64 = ioc(IOC_WRITE, b'U', 103, 4);

const EV_SYN: u16 = 0x00;
const EV_KEY: u16 = 0x01;
const EV_ABS: u16 = 0x03;

const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
const ABS_Z: u16 = 0x02;
const ABS_RX: u16 = 0x03;
const ABS_RY: u16 = 0x04;
const ABS_RZ: u16 = 0x05;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;

/// DualSense button -> Linux key code. Careful: on a 360, BTN_NORTH (0x133)
/// is X (left) and BTN_WEST (0x134) is Y (top).
const XBOX_BUTTONS: [(Button, u16); 11] = [
    (Button::Cross, 0x130),    // BTN_SOUTH -> A
    (Button::Circle, 0x131),   // BTN_EAST  -> B
    (Button::Triangle, 0x134), // BTN_WEST  -> Y
    (Button::Square, 0x133),   // BTN_NORTH -> X
    (Button::L1, 0x136),       // LB
    (Button::R1, 0x137),       // RB
    (Button::Create, 0x13A),   // Back
    (Button::Options, 0x13B),  // Start
    (Button::Ps, 0x13C),       // Guide
    (Button::L3, 0x13D),
    (Button::R3, 0x13E),
];

/// (code, min, max, fuzz, flat)
const XBOX_AXES: [(u16, i32, i32, i32, i32); 8] = [
    (ABS_X, -32768, 32767, 16, 128),
    (ABS_Y, -32768, 32767, 16, 128),
    (ABS_Z, 0, 255, 0, 0),
    (ABS_RX, -32768, 32767, 16, 128),
    (ABS_RY, -32768, 32767, 16, 128),
    (ABS_RZ, 0, 255, 0, 0),
    (ABS_HAT0X, -1, 1, 0, 0),
    (ABS_HAT0Y, -1, 1, 0, 0),
];

fn ioctl_value(file: &File, request: u64, value: u64) -> io::Result<()> {
    // SAFETY: these uinput requests take a plain integer argument (passing
    // a pointer to it gives EINVAL).
    let r = unsafe { libc::ioctl(file.as_raw_fd(), request as _, value as libc::c_ulong) };
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn ioctl_buffer(file: &File, request: u64, buffer: &mut [u8]) -> io::Result<()> {
    // SAFETY: the kernel reads exactly the struct size encoded in `request`,
    // which equals `buffer.len()`.
    let r = unsafe { libc::ioctl(file.as_raw_fd(), request as _, buffer.as_mut_ptr()) };
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// -1.0..=1.0 -> -32768..=32767.
pub fn stick_axis(value: f32) -> i32 {
    (value * 32767.0).round().clamp(-32768.0, 32767.0) as i32
}

fn hat(state: &InputState) -> (i32, i32) {
    let x = state.is_pressed(Button::Right) as i32 - state.is_pressed(Button::Left) as i32;
    let y = state.is_pressed(Button::Down) as i32 - state.is_pressed(Button::Up) as i32;
    (x, y)
}

/// The events an Xbox 360 pad would emit for `state`, as `(type, code, value)`.
pub fn xbox_events(state: &InputState) -> Vec<(u16, u16, i32)> {
    let mut events: Vec<(u16, u16, i32)> =
        XBOX_BUTTONS.iter().map(|&(b, code)| (EV_KEY, code, state.is_pressed(b) as i32)).collect();
    let (hx, hy) = hat(state);
    events.extend([
        (EV_ABS, ABS_X, stick_axis(state.left_stick.0)),
        (EV_ABS, ABS_Y, stick_axis(state.left_stick.1)),
        (EV_ABS, ABS_RX, stick_axis(state.right_stick.0)),
        (EV_ABS, ABS_RY, stick_axis(state.right_stick.1)),
        (EV_ABS, ABS_Z, state.left_trigger as i32),
        (EV_ABS, ABS_RZ, state.right_trigger as i32),
        (EV_ABS, ABS_HAT0X, hx),
        (EV_ABS, ABS_HAT0Y, hy),
    ]);
    events
}

pub struct Xbox360Pad {
    file: File,
    last: HashMap<(u16, u16), i32>,
}

impl Xbox360Pad {
    pub fn available() -> bool {
        OpenOptions::new().write(true).open(UINPUT).is_ok()
    }

    pub fn create() -> io::Result<Xbox360Pad> {
        let file = OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(UINPUT)?;
        ioctl_value(&file, UI_SET_EVBIT, EV_KEY as u64)?;
        ioctl_value(&file, UI_SET_EVBIT, EV_ABS as u64)?;
        for (_, code) in XBOX_BUTTONS {
            ioctl_value(&file, UI_SET_KEYBIT, code as u64)?;
        }
        for (code, min, max, fuzz, flat) in XBOX_AXES {
            ioctl_value(&file, UI_SET_ABSBIT, code as u64)?;
            // struct uinput_abs_setup { u16 code; (pad); input_absinfo }
            let mut setup = Vec::with_capacity(28);
            setup.extend_from_slice(&code.to_ne_bytes());
            setup.extend_from_slice(&[0, 0]);
            for v in [0, min, max, fuzz, flat, 0] {
                setup.extend_from_slice(&v.to_ne_bytes());
            }
            ioctl_buffer(&file, UI_ABS_SETUP, &mut setup)?;
        }
        // struct uinput_setup { input_id {bus, vendor, product, version}; name[80]; ff_effects_max }
        let mut setup = Vec::with_capacity(92);
        for v in [0x03u16, 0x045E, 0x028E, 0x0114] {
            setup.extend_from_slice(&v.to_ne_bytes());
        }
        let mut name = [0u8; 80];
        let text = b"Microsoft X-Box 360 pad";
        name[..text.len()].copy_from_slice(text);
        setup.extend_from_slice(&name);
        setup.extend_from_slice(&0u32.to_ne_bytes());
        ioctl_buffer(&file, UI_DEV_SETUP, &mut setup)?;
        ioctl_value(&file, UI_DEV_CREATE, 0)?;
        Ok(Xbox360Pad { file, last: HashMap::new() })
    }

    /// Writes only what changed: the reader delivers ~650 states per
    /// second and nearly all equal the previous one.
    pub fn publish(&mut self, state: &InputState) -> io::Result<()> {
        let mut buffer = Vec::new();
        for (ty, code, value) in xbox_events(state) {
            if self.last.get(&(ty, code)) != Some(&value) {
                self.last.insert((ty, code), value);
                buffer.extend_from_slice(&input_event(ty, code, value));
            }
        }
        if buffer.is_empty() {
            return Ok(());
        }
        buffer.extend_from_slice(&input_event(EV_SYN, 0, 0));
        self.file.write_all(&buffer)
    }
}

impl Drop for Xbox360Pad {
    fn drop(&mut self) {
        let _ = ioctl_value(&self.file, UI_DEV_DESTROY, 0);
    }
}

/// struct input_event on 64-bit: timeval (16 bytes), type, code, value.
fn input_event(ty: u16, code: u16, value: i32) -> [u8; 24] {
    let mut e = [0u8; 24];
    e[16..18].copy_from_slice(&ty.to_ne_bytes());
    e[18..20].copy_from_slice(&code.to_ne_bytes());
    e[20..24].copy_from_slice(&value.to_ne_bytes());
    e
}

// -------------------------------------------------------------------- uhid

pub const UHID: &str = "/dev/uhid";
const UHID_DESTROY: u32 = 1;
const UHID_STOP: u32 = 3;
const UHID_OUTPUT: u32 = 6;
const UHID_GET_REPORT: u32 = 9;
const UHID_GET_REPORT_REPLY: u32 = 10;
const UHID_CREATE2: u32 = 11;
const UHID_INPUT2: u32 = 12;
const UHID_SET_REPORT: u32 = 13;
const UHID_SET_REPORT_REPLY: u32 = 14;
const UHID_EVENT_SIZE: usize = 4 + 4372;

/// What a game sent to the virtual DualShock 4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ds4Output {
    /// `(right/light, left/heavy)` in the DualSense's order.
    pub rumble: Option<(u8, u8)>,
    pub lightbar: Option<(u8, u8, u8)>,
}

/// DS4 output report 0x05: flags (bit0 rumble, bit1 lightbar); byte 4 is
/// the weak (right) motor and byte 5 the strong (left) one, as the kernel's
/// `hid-sony` writes them; bytes 6-8 the lightbar.
pub fn parse_ds4_output(data: &[u8]) -> Option<Ds4Output> {
    if data.len() < 11 || data[0] != 0x05 {
        return None;
    }
    let flags = data[1];
    Some(Ds4Output {
        rumble: (flags & 0x01 != 0).then_some((data[4], data[5])),
        lightbar: (flags & 0x02 != 0).then_some((data[6], data[7], data[8])),
    })
}

/// Stick -1.0..=1.0 -> 0..=255, centre 128.
pub fn stick_byte(value: f32) -> u8 {
    ((value + 1.0) * 127.5).round().clamp(0.0, 255.0) as u8
}

const DS4_TOUCH: (u32, u32) = (1920, 942);

fn ds4_touch(x: u16, y: u16) -> (u16, u16) {
    let sx = (x as u32 * DS4_TOUCH.0 / TOUCH_RANGE.0 as u32).min(DS4_TOUCH.0 - 1);
    let sy = ((y as u32 * DS4_TOUCH.1 + TOUCH_RANGE.1 as u32 / 2) / TOUCH_RANGE.1 as u32).min(DS4_TOUCH.1 - 1);
    (sx as u16, sy as u16)
}

const GYRO_SPEED: i16 = 500;

/// Report 0x02: zero bias and a symmetric +-8192 range (8192 = 1 g). A
/// plus/minus pair equal to zero would make the driver divide by zero.
///
/// The gyro goes through as the DualSense sends it, 32768 for 2000 deg/s.
/// Drivers read `(speed + speed) / (plus - minus)` as deg/s per count, so
/// the speed that goes with +-8192 is 500.
pub fn ds4_calibration() -> [u8; 36] {
    let mut fields: Vec<i16> = vec![0, 0, 0];
    for _ in 0..3 {
        fields.extend([8192, -8192]);
    }
    fields.extend([GYRO_SPEED, GYRO_SPEED]);
    for _ in 0..3 {
        fields.extend([8192, -8192]);
    }
    let mut out = [0u8; 36];
    for (i, v) in fields.iter().enumerate() {
        out[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// The 64-byte input report 0x01 at the offsets `hid_playstation` reads.
pub fn ds4_report(state: &InputState, counter: u8) -> [u8; 64] {
    let mut r = [0u8; 64];
    r[0] = 0x01;
    r[1] = stick_byte(state.left_stick.0);
    r[2] = stick_byte(state.left_stick.1);
    r[3] = stick_byte(state.right_stick.0);
    r[4] = stick_byte(state.right_stick.1);
    let (up, right, down, left) =
        (state.is_pressed(Button::Up), state.is_pressed(Button::Right), state.is_pressed(Button::Down), state.is_pressed(Button::Left));
    r[5] = match (up, right, down, left) {
        (true, false, false, false) => 0,
        (true, true, false, false) => 1,
        (false, true, false, false) => 2,
        (false, true, true, false) => 3,
        (false, false, true, false) => 4,
        (false, false, true, true) => 5,
        (false, false, false, true) => 6,
        (true, false, false, true) => 7,
        _ => 8,
    };
    for (button, byte, bit) in [
        (Button::Square, 5, 0x10), (Button::Cross, 5, 0x20), (Button::Circle, 5, 0x40), (Button::Triangle, 5, 0x80),
        (Button::L1, 6, 0x01), (Button::R1, 6, 0x02), (Button::L2, 6, 0x04), (Button::R2, 6, 0x08),
        (Button::Create, 6, 0x10), (Button::Options, 6, 0x20), (Button::L3, 6, 0x40), (Button::R3, 6, 0x80),
        (Button::Ps, 7, 0x01), (Button::Touchpad, 7, 0x02),
    ] {
        if state.is_pressed(button) {
            r[byte] |= bit;
        }
    }
    let counter = counter & 0x3F;
    r[7] |= counter << 2;
    r[8] = state.left_trigger;
    r[9] = state.right_trigger;
    r[10..12].copy_from_slice(&((counter as u16).wrapping_mul(188)).to_le_bytes());
    r[12] = 0x1C;
    for (i, v) in state.gyro.iter().enumerate() {
        r[13 + i * 2..15 + i * 2].copy_from_slice(&v.to_le_bytes());
    }
    for (i, v) in state.accel.iter().enumerate() {
        r[19 + i * 2..21 + i * 2].copy_from_slice(&v.to_le_bytes());
    }
    // Byte 30: bit 4 = cable; low nibble = level (0-10, 11 = unknown).
    let level = state.battery.map_or(11, |b| (b / 10).min(10));
    r[30] = if state.charging { 0x10 | level } else { level };
    r[31] = (state.headphones as u8) << 1 | state.mic_muted as u8;
    r[33] = 1; // one touch packet
    r[34] = counter;
    for finger in 0..2 {
        let base = 35 + finger * 4;
        match state.touches.get(finger) {
            Some(&(x, y)) => {
                let (x, y) = ds4_touch(x, y);
                r[base] = finger as u8;
                r[base + 1] = (x & 0xFF) as u8;
                r[base + 2] = (((y & 0x0F) << 4) | ((x >> 8) & 0x0F)) as u8;
                r[base + 3] = ((y >> 4) & 0xFF) as u8;
            }
            None => r[base] = 0x80,
        }
    }
    r
}

/// A DualShock 4 on UHID, answering the feature reports the driver's probe
/// asks for (calibration 0x02, MAC 0x12/0x81, versions 0xA3). None of them
/// was read from a real DS4: they are synthesised.
pub struct DualShock4 {
    file: File,
    mac: [u8; 6],
    counter: u8,
    last: Option<[u8; 64]>,
    /// Output reports seen since the last [`DualShock4::take_output`].
    pending: Vec<Ds4Output>,
}

impl DualShock4 {
    pub fn available() -> bool {
        OpenOptions::new().read(true).write(true).open(UHID).is_ok()
    }

    /// `descriptor` is `assets/ds4/report_descriptor.bin`.
    pub fn create(descriptor: &[u8]) -> io::Result<DualShock4> {
        let file = OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open(UHID)?;
        // Locally administered, unicast and stable: a MAC that changes every
        // run makes SDL and Steam treat it as a new controller each time.
        let mut mac = [0xd5, 0x35, 0x00, 0x00, 0x00, 0x01];
        mac[0] = (mac[0] | 0x02) & 0xFE;
        let mut payload = Vec::with_capacity(128 + 64 + 64 + 20 + descriptor.len());
        let fixed = |text: &[u8], size: usize| {
            let mut field = vec![0u8; size];
            field[..text.len().min(size)].copy_from_slice(&text[..text.len().min(size)]);
            field
        };
        payload.extend(fixed(b"Wireless Controller", 128));
        payload.extend(fixed(b"", 64));
        // A filled `uniq` keeps heuristics that treat an empty one as
        // "physical" from confusing it with a real pad.
        payload.extend(fixed(b"ds5-haptics-ds4", 64));
        payload.extend_from_slice(&(descriptor.len() as u16).to_le_bytes());
        payload.extend_from_slice(&0x03u16.to_le_bytes());
        for v in [0x054Cu32, 0x05C4, 0x0111, 0] {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        payload.extend_from_slice(descriptor);
        let mut pad = DualShock4 { file, mac, counter: 0, last: None, pending: Vec::new() };
        pad.event(UHID_CREATE2, &payload)?;
        // The probe queries feature reports right away; unanswered, it times out.
        pad.pump(Duration::from_millis(400))?;
        Ok(pad)
    }

    fn event(&mut self, ty: u32, payload: &[u8]) -> io::Result<()> {
        let mut buffer = Vec::with_capacity(4 + payload.len());
        buffer.extend_from_slice(&ty.to_le_bytes());
        buffer.extend_from_slice(payload);
        self.file.write_all(&buffer)
    }

    fn feature_report(&self, number: u8) -> Vec<u8> {
        let mut reversed = self.mac;
        reversed.reverse();
        match number {
            0x02 => ds4_calibration().to_vec(),
            0x12 => {
                let mut v = reversed.to_vec();
                v.resize(15, 0);
                v
            }
            0x81 => reversed.to_vec(),
            0xA3 => {
                let mut v = vec![0u8; 48];
                v[..11].copy_from_slice(b"Sep  7 2026");
                v[35..37].copy_from_slice(&0x0100u16.to_le_bytes());
                v[41..45].copy_from_slice(&0x0100u32.to_le_bytes());
                v
            }
            // Zeros rather than an error: an error on any query can abort
            // the driver's whole probe.
            _ => vec![0u8; 63],
        }
    }

    /// Answers the kernel's queries (must be called regularly) for up to
    /// `wait`, collecting the game's output reports.
    pub fn pump(&mut self, wait: Duration) -> io::Result<()> {
        let deadline = Instant::now() + wait;
        let mut buffer = vec![0u8; UHID_EVENT_SIZE];
        loop {
            match self.file.read(&mut buffer) {
                Ok(n) if n >= 4 => self.handle(&buffer[..n])?,
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn handle(&mut self, event: &[u8]) -> io::Result<()> {
        let ty = u32::from_le_bytes(event[0..4].try_into().unwrap());
        match ty {
            UHID_GET_REPORT if event.len() >= 10 => {
                let id = u32::from_le_bytes(event[4..8].try_into().unwrap());
                let number = event[8];
                let mut body = vec![number];
                body.extend(self.feature_report(number));
                let mut reply = Vec::new();
                reply.extend_from_slice(&id.to_le_bytes());
                reply.extend_from_slice(&0u16.to_le_bytes());
                reply.extend_from_slice(&(body.len() as u16).to_le_bytes());
                reply.extend(body);
                self.event(UHID_GET_REPORT_REPLY, &reply)?;
            }
            UHID_SET_REPORT if event.len() >= 12 => {
                let id = u32::from_le_bytes(event[4..8].try_into().unwrap());
                let size = u16::from_le_bytes([event[10], event[11]]) as usize;
                let mut reply = id.to_le_bytes().to_vec();
                reply.extend_from_slice(&0u16.to_le_bytes());
                self.event(UHID_SET_REPORT_REPLY, &reply)?;
                if let Some(out) = event.get(12..12 + size).and_then(parse_ds4_output) {
                    self.pending.push(out);
                }
            }
            UHID_OUTPUT if event.len() >= 4 + 4096 + 3 => {
                let size = u16::from_le_bytes([event[4 + 4096], event[4 + 4097]]) as usize;
                if let Some(out) = parse_ds4_output(&event[4..4 + size.min(4096)]) {
                    self.pending.push(out);
                }
            }
            UHID_STOP => return Err(io::Error::other("o kernel encerrou o DS4 virtual")),
            _ => {}
        }
        Ok(())
    }

    /// Sends the state (only when it changed) and answers pending queries.
    pub fn publish(&mut self, state: &InputState) -> io::Result<()> {
        self.pump(Duration::ZERO)?;
        self.counter = (self.counter + 1) & 0x3F;
        let report = ds4_report(state, self.counter);
        if self.last.is_some_and(|l| l[1..7] == report[1..7] && l[8..10] == report[8..10] && l[13..25] == report[13..25] && l[30..] == report[30..]) {
            return Ok(());
        }
        self.last = Some(report);
        let mut payload = (report.len() as u16).to_le_bytes().to_vec();
        payload.extend_from_slice(&report);
        self.event(UHID_INPUT2, &payload)
    }

    /// Rumble and lightbar the game sent since the last call.
    pub fn take_output(&mut self) -> Vec<Ds4Output> {
        std::mem::take(&mut self.pending)
    }
}

impl Drop for DualShock4 {
    fn drop(&mut self) {
        let _ = self.event(UHID_DESTROY, &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle() -> InputState {
        crate::input::parse(&{
            let mut d = vec![0u8; 64];
            d[0] = 0x01;
            d[1..5].fill(0x80);
            d[8] = 0x08;
            d[33] = 0x80;
            d[37] = 0x80;
            d
        })
        .unwrap()
    }

    #[test]
    fn a_game_sees_the_battery_that_the_pad_has() {
        // What `hid_playstation` makes of the report: 10 % a step, the middle of it.
        let seen = |battery| {
            let mut state = idle();
            state.battery = Some(battery);
            ((ds4_report(&state, 0)[30] & 0x0F) * 10 + 5).min(100)
        };
        for battery in [5, 45, 85, 95, 100] {
            assert_eq!(seen(battery), battery);
        }
    }

    #[test]
    fn uinput_ioctl_numbers_match_linux() {
        assert_eq!(UI_DEV_CREATE, 0x5501);
        assert_eq!(UI_DEV_DESTROY, 0x5502);
        assert_eq!(UI_DEV_SETUP, 0x405c_5503);
        assert_eq!(UI_ABS_SETUP, 0x401c_5504);
        assert_eq!(UI_SET_EVBIT, 0x4004_5564);
        assert_eq!(UI_SET_KEYBIT, 0x4004_5565);
        assert_eq!(UI_SET_ABSBIT, 0x4004_5567);
    }

    #[test]
    fn xbox_maps_face_buttons_with_the_north_west_trap() {
        let mut d = vec![0u8; 64];
        d[0] = 0x01;
        d[1..5].fill(0x80);
        d[8] = 0x08 | 0x80 | 0x10; // triangle + square
        d[33] = 0x80;
        d[37] = 0x80;
        let s = crate::input::parse(&d).unwrap();
        let events = xbox_events(&s);
        let key = |code: u16| events.iter().find(|e| e.0 == EV_KEY && e.1 == code).unwrap().2;
        assert_eq!(key(0x134), 1, "triangle -> BTN_WEST (Y)");
        assert_eq!(key(0x133), 1, "square -> BTN_NORTH (X)");
        assert_eq!(key(0x130), 0);
    }

    #[test]
    fn sticks_and_hat() {
        assert_eq!(stick_axis(1.0), 32767);
        assert_eq!(stick_axis(-1.0), -32767);
        assert_eq!(stick_byte(0.0), 128);
        assert_eq!(stick_byte(-1.0), 0);
        assert_eq!(stick_byte(1.0), 255);
        let s = idle();
        assert_eq!(hat(&s), (0, 0));
    }

    #[test]
    fn ds4_report_layout() {
        let s = idle();
        let r = ds4_report(&s, 5);
        assert_eq!(r[0], 0x01);
        assert_eq!(r[5], 8, "hat released");
        assert_eq!(r[7] >> 2, 5, "counter in the high bits");
        assert_eq!((r[35], r[39]), (0x80, 0x80), "no touches");
        assert_eq!(r[33], 1);
    }

    #[test]
    fn ds4_touch_is_rescaled_to_its_shorter_pad() {
        assert_eq!(ds4_touch(1919, 1079), (1919, 941));
        assert_eq!(ds4_touch(0, 0), (0, 0));
        assert_eq!(ds4_touch(960, 540).1, 471);
    }

    #[test]
    fn calibration_is_never_zero_width() {
        let c = ds4_calibration();
        let v = |i: usize| i16::from_le_bytes([c[i * 2], c[i * 2 + 1]]);
        for axis in 0..3 {
            assert_ne!(v(3 + axis * 2), v(4 + axis * 2));
        }
    }

    #[test]
    fn the_gyro_turns_as_fast_as_the_hand() {
        let c = ds4_calibration();
        let v = |i: usize| i16::from_le_bytes([c[i * 2], c[i * 2 + 1]]) as f64;
        for axis in 0..3 {
            let per_count = (v(9) + v(10)) / (v(3 + axis * 2) - v(4 + axis * 2));
            assert!((per_count * 32768.0 - 2000.0).abs() < 1.0, "{per_count}");
        }
    }

    #[test]
    fn ds4_output_reports() {
        let mut r = [0u8; 32];
        r[0] = 0x05;
        r[1] = 0x03;
        r[4] = 10;
        r[5] = 200;
        r[6..9].copy_from_slice(&[1, 2, 3]);
        assert_eq!(parse_ds4_output(&r), Some(Ds4Output { rumble: Some((10, 200)), lightbar: Some((1, 2, 3)) }));
        assert!(parse_ds4_output(&[0x11; 32]).is_none());
    }
}
