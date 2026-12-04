//! What the devices Slate drives over Bluetooth itself understand: which advertised names they
//! go by, where their commands are written, and the bytes of each command. No Bluetooth here,
//! only the bytes, so all of it can be tested.
//!
//! Taken from the Buttplug project's device configuration and protocol code (BSD 3-Clause),
//! which Intiface uses for the same devices: `thehandy`, `thehandy-v3` and `svakom-sam2`.

use std::time::Duration;

use uuid::{uuid, Uuid};

/// A device Slate knows how to drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The Handy on firmware 3: Buttplug-shaped protobuf messages ("handyplug").
    Handy3,
    /// The Handy on firmware 4 and later: Handy's own RPC protobuf.
    Handy4,
    /// Svakom Sam Neo 2 and Sam Neo 2 Pro: vibration and suction.
    SamNeo2,
}

/// Where a device takes its commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub service: Uuid,
    pub tx: Uuid,
    /// Where the device answers, subscribed to when there is one.
    pub rx: Option<Uuid>,
}

/// What a device is asked to do. Several asks between two writes come down to the last one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Want {
    /// Move to `position` (0 to 1) over `duration_ms`.
    Move { position: f64, duration_ms: u32 },
    /// Run at `level` (0 to 1).
    Level(f64),
    Stop,
}

/// How long a device may go without a write before it is sent something to keep it awake.
pub const KEEPALIVE: Duration = Duration::from_secs(1);

/// The kind of device that advertises itself as `name`, if Slate can drive it.
pub fn identify(name: &str) -> Option<Kind> {
    let name = name.trim();
    if name == "The Handy" {
        return Some(Kind::Handy3);
    }
    // Firmware 4 advertises "OHD_hw<model>_<serial>"; hw1 is the Oh!, a vibrator, not a Handy.
    if let Some(rest) = name.strip_prefix("OHD_hw") {
        let model = rest.split('_').next().unwrap_or("");
        return matches!(model, "0" | "2" | "3" | "4").then_some(Kind::Handy4);
    }
    matches!(name, "Sam Neo 2" | "Sam Neo 2 Pro").then_some(Kind::SamNeo2)
}

impl Kind {
    /// The name shown for a device of this kind that advertised `advertised`.
    pub fn display_name(self, advertised: &str) -> String {
        match self {
            Kind::Handy3 => "The Handy".to_string(),
            Kind::Handy4 => match advertised.trim().strip_prefix("OHD_hw").and_then(|r| r.split('_').next()) {
                Some("4") => "The Handy 2 Pro".to_string(),
                Some("3") => "The Handy 2".to_string(),
                _ => "The Handy".to_string(),
            },
            Kind::SamNeo2 => format!("Svakom {}", advertised.trim()),
        }
    }

    pub fn link(self) -> Link {
        match self {
            Kind::Handy3 => Link {
                service: uuid!("1775244d-6b43-439b-877c-060f2d9bed07"),
                tx: uuid!("1775ff55-6b43-439b-877c-060f2d9bed07"),
                rx: None,
            },
            Kind::Handy4 => Link {
                service: uuid!("77834d26-40f7-11ee-be56-0242ac120002"),
                tx: uuid!("77835032-40f7-11ee-be56-0242ac120002"),
                rx: Some(uuid!("77835410-40f7-11ee-be56-0242ac120002")),
            },
            Kind::SamNeo2 => Link {
                service: uuid!("0000ffe0-0000-1000-8000-00805f9b34fb"),
                tx: uuid!("0000ffe1-0000-1000-8000-00805f9b34fb"),
                rx: None,
            },
        }
    }

    /// Strokers move to a place; the rest run at a level.
    pub fn moves(self) -> bool {
        matches!(self, Kind::Handy3 | Kind::Handy4)
    }

    /// The kinds of level a device that does not move has, as Intiface names them.
    pub fn scalars(self) -> Vec<String> {
        match self {
            Kind::SamNeo2 => vec!["Vibrate".to_string(), "Constrict".to_string()],
            Kind::Handy3 | Kind::Handy4 => Vec::new(),
        }
    }
}

/// The writes that make a device of `kind` ready, right after connecting.
pub fn hello(kind: Kind, seq: &mut u32) -> Vec<Vec<u8>> {
    match kind {
        // Direct streaming: the mode the position commands are for.
        Kind::Handy4 => vec![handy4_request(next(seq), 701, &varint_field(1, 2))],
        Kind::Handy3 | Kind::SamNeo2 => Vec::new(),
    }
}

/// The writes for `want`. `seq` numbers the Handy 4's requests. Empty when the device has no
/// such command.
pub fn encode(kind: Kind, want: Want, seq: &mut u32) -> Vec<Vec<u8>> {
    match (kind, want) {
        (Kind::Handy3, Want::Move { position, duration_ms }) => vec![handy3_linear(position, duration_ms)],
        (Kind::Handy4, Want::Move { position, duration_ms }) => {
            let mut xpt = Vec::new();
            float_field(&mut xpt, 1, position.clamp(0.0, 1.0) as f32);
            if duration_ms > 0 {
                xpt.extend(varint_field(2, duration_ms as u64));
            }
            vec![handy4_request(next(seq), 744, &xpt)]
        }
        (Kind::Handy4, Want::Stop) => vec![handy4_request(next(seq), 746, &[])],
        (Kind::SamNeo2, Want::Level(level)) => sam_neo2(level),
        (Kind::SamNeo2, Want::Stop) => sam_neo2(0.0),
        _ => Vec::new(),
    }
}

/// What keeps a device of `kind` awake when nothing was written for `KEEPALIVE`; `last` is the
/// last thing it was asked.
pub fn keepalive(kind: Kind, last: Option<Want>, seq: &mut u32) -> Vec<Vec<u8>> {
    match kind {
        // Ping { Id: 999 } in a handyplug Payload.
        Kind::Handy3 => vec![len_field(1, &len_field(102, &varint_field(1, 999)))],
        // Asking for its capabilities is the lightest request it answers.
        Kind::Handy4 => vec![handy4_request(next(seq), 713, &[])],
        // The Sam stops unless its last command keeps coming.
        Kind::SamNeo2 => sam_neo2(match last {
            Some(Want::Level(level)) => level,
            _ => 0.0,
        }),
    }
}

fn next(seq: &mut u32) -> u32 {
    *seq = seq.wrapping_add(1);
    *seq
}

/// Vibration (0 to 10) and suction (0 to 5) both follow `level`.
fn sam_neo2(level: f64) -> Vec<Vec<u8>> {
    let level = level.clamp(0.0, 1.0);
    let vibrate = (level * 10.0).round() as u8;
    let suck = (level * 5.0).round() as u8;
    vec![
        vec![0x55, 0x03, 0x00, 0x00, if vibrate == 0 { 0x00 } else { 0x05 }, vibrate, 0x00],
        vec![0x55, 0x09, 0x00, 0x00, if suck == 0 { 0x00 } else { 0x01 }, suck, 0x00],
    ]
}

/// handyplug `Payload { Messages: [Message { LinearCmd { Id: 2, Vectors: [{ Duration, Position }] } }] }`.
fn handy3_linear(position: f64, duration_ms: u32) -> Vec<u8> {
    let mut vector = Vec::new();
    if duration_ms > 0 {
        vector.extend(varint_field(2, duration_ms as u64));
    }
    let position = position.clamp(0.0, 1.0);
    if position != 0.0 {
        key(&mut vector, 3, 1);
        vector.extend(position.to_le_bytes());
    }
    let mut linear = varint_field(1, 2);
    linear.extend(len_field(3, &vector));
    len_field(1, &len_field(403, &linear))
}

/// Handy RPC `RpcMessage { type: REQUEST, request: Request { <field>: params, id } }`.
fn handy4_request(id: u32, field: u32, params: &[u8]) -> Vec<u8> {
    let mut request = len_field(field, params);
    request.extend(varint_field(2, id as u64));
    let mut message = varint_field(1, 1);
    message.extend(len_field(2, &request));
    message
}

// The few pieces of protobuf's wire format these messages need.

fn varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8 & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn key(out: &mut Vec<u8>, field: u32, wire: u8) {
    varint(out, ((field as u64) << 3) | wire as u64);
}

fn varint_field(field: u32, value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    key(&mut out, field, 0);
    varint(&mut out, value);
    out
}

fn len_field(field: u32, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    key(&mut out, field, 2);
    varint(&mut out, bytes.len() as u64);
    out.extend_from_slice(bytes);
    out
}

fn float_field(out: &mut Vec<u8>, field: u32, value: f32) {
    if value != 0.0 {
        key(out, field, 5);
        out.extend(value.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_known_by_their_advertised_names() {
        assert_eq!(identify("The Handy"), Some(Kind::Handy3));
        assert_eq!(identify("OHD_hw4_A1B2C3"), Some(Kind::Handy4));
        assert_eq!(identify("OHD_hw1_A1B2C3"), None, "the Oh! is a vibrator, not a Handy");
        assert_eq!(identify("Sam Neo 2 Pro"), Some(Kind::SamNeo2));
        assert_eq!(identify("Sam Neo"), None, "the first Sam Neo speaks another protocol");
        assert_eq!(identify("Keyboard"), None);
    }

    #[test]
    fn the_names_shown_say_which_device_it_is() {
        assert_eq!(Kind::Handy4.display_name("OHD_hw4_A1B2"), "The Handy 2 Pro");
        assert_eq!(Kind::SamNeo2.display_name("Sam Neo 2 Pro"), "Svakom Sam Neo 2 Pro");
    }

    // The expected bytes below were worked out by hand from the .proto files, not by this
    // encoder: field numbers, wire types and little-endian floats.

    #[test]
    fn a_handy_on_firmware_4_is_sent_a_direct_streaming_move() {
        let mut seq = 0;
        let out = encode(Kind::Handy4, Want::Move { position: 0.25, duration_ms: 1500 }, &mut seq);
        // RpcMessage{type=1, request{request_hdsp_xp_t_set(744){xp=0.25, t=1500}, id=1}}
        let expected = [
            0x08, 0x01, 0x12, 0x0D, 0xC2, 0x2E, 0x08, 0x0D, 0x00, 0x00, 0x80, 0x3E, 0x10, 0xDC, 0x0B, 0x10, 0x01,
        ];
        assert_eq!(out, [expected.to_vec()]);
    }

    #[test]
    fn a_handy_on_firmware_4_is_put_in_direct_streaming_mode_first() {
        let mut seq = 0;
        // RpcMessage{type=1, request{request_mode_set(701){mode=HDSP(2)}, id=1}}
        assert_eq!(hello(Kind::Handy4, &mut seq), [vec![0x08, 0x01, 0x12, 0x07, 0xEA, 0x2B, 0x02, 0x08, 0x02, 0x10, 0x01]]);
    }

    #[test]
    fn a_handy_on_firmware_3_is_sent_a_handyplug_linear_command() {
        let out = encode(Kind::Handy3, Want::Move { position: 0.5, duration_ms: 400 }, &mut 0);
        // Payload{Messages[Message{LinearCmd(403){Id=2, Vectors[{Duration=400, Position=0.5}]}}]}
        let vector = [0x10, 0x90, 0x03, 0x19, 0, 0, 0, 0, 0, 0, 0xE0, 0x3F];
        let mut linear = vec![0x08, 0x02, 0x1A, vector.len() as u8];
        linear.extend(vector);
        let mut message = vec![0x9A, 0x19, linear.len() as u8];
        message.extend(&linear);
        let mut payload = vec![0x0A, message.len() as u8];
        payload.extend(&message);
        assert_eq!(out, [payload]);
    }

    #[test]
    fn a_handy_on_firmware_3_is_pinged_to_stay_connected() {
        // Payload{Messages[Message{Ping(102){Id=999}}]}
        assert_eq!(keepalive(Kind::Handy3, None, &mut 0), [vec![0x0A, 0x06, 0xB2, 0x06, 0x03, 0x08, 0xE7, 0x07]]);
    }

    #[test]
    fn a_sam_neo_2_vibrates_and_sucks_with_the_level() {
        let out = encode(Kind::SamNeo2, Want::Level(0.5), &mut 0);
        assert_eq!(out, [vec![0x55, 0x03, 0, 0, 0x05, 5, 0], vec![0x55, 0x09, 0, 0, 0x01, 3, 0]]);
    }

    #[test]
    fn a_sam_neo_2_stops_with_both_off() {
        let out = encode(Kind::SamNeo2, Want::Stop, &mut 0);
        assert_eq!(out, [vec![0x55, 0x03, 0, 0, 0, 0, 0], vec![0x55, 0x09, 0, 0, 0, 0, 0]]);
    }

    #[test]
    fn a_sam_neo_2_is_kept_at_its_last_level() {
        let out = keepalive(Kind::SamNeo2, Some(Want::Level(1.0)), &mut 0);
        assert_eq!(out[0][5], 10);
        assert_eq!(out[1][5], 5);
    }

    #[test]
    fn a_device_is_not_sent_what_it_cannot_do() {
        assert!(encode(Kind::SamNeo2, Want::Move { position: 1.0, duration_ms: 100 }, &mut 0).is_empty());
        assert!(encode(Kind::Handy3, Want::Level(0.5), &mut 0).is_empty());
    }
}
