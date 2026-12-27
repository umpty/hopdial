use std::collections::HashMap;

/// The packets of a transport stream have this size.
const PACKET: usize = 188;
const CLOCK: u64 = 90_000;
const WRAP: u64 = 1 << 33;

/// A short transport stream that is repeated for ever, with times that go on.
pub struct Stream {
    bytes: &'static [u8],
    /// How long one round is, in ticks of 90 kHz.
    ticks: u64,
    round: u64,
    place: usize,
    start: u64,
    counters: HashMap<u16, u8>,
}

impl Stream {
    /// Repeats a stream of whole seconds. `start` is added to every time, in seconds.
    pub fn new(bytes: &'static [u8], seconds: u64, start: u64) -> Self {
        assert!(bytes.len().is_multiple_of(PACKET) && !bytes.is_empty());
        Self {
            bytes,
            ticks: seconds * CLOCK,
            round: 0,
            place: 0,
            start: start * CLOCK,
            counters: HashMap::new(),
        }
    }

    /// How many bytes one second has.
    pub fn rate(&self) -> f64 {
        #[expect(clippy::cast_precision_loss, reason = "small numbers")]
        (self.bytes.len() as f64 / (self.ticks / CLOCK) as f64)
    }

    /// The next packets.
    pub fn take(&mut self, count: usize) -> Vec<u8> {
        let mut result = Vec::with_capacity(count * PACKET);
        for _ in 0..count {
            let packet = &self.bytes[self.place..self.place + PACKET];
            let from = result.len();
            result.extend_from_slice(packet);
            retime(&mut result[from..], self.start + self.round * self.ticks);
            // Each kind of packet is counted, and the count goes on in the next round.
            let packet = &mut result[from..];
            let kind = u16::from(packet[1] & 0x1f) << 8 | u16::from(packet[2]);
            if packet[3] & 0x10 != 0 {
                let counter = self.counters.entry(kind).or_insert(15);
                *counter = (*counter + 1) % 16;
                packet[3] = packet[3] & 0xf0 | *counter;
            }
            self.place += PACKET;
            if self.place == self.bytes.len() {
                self.place = 0;
                self.round += 1;
            }
        }
        result
    }
}

/// Adds ticks to every time in a packet: that of the clock, and those of pictures and sound.
pub fn retime(packet: &mut [u8], ticks: u64) {
    let has_field = packet[3] & 0x20 != 0;
    let has_payload = packet[3] & 0x10 != 0;
    let mut place = 4;
    if has_field {
        let length = usize::from(packet[4]);
        if length >= 7 && packet[5] & 0x10 != 0 {
            let clock = packet[6..11]
                .iter()
                .fold(0_u64, |clock, byte| clock << 8 | u64::from(*byte));
            // 33 bits of the clock, 6 that are not used, and 9 of a finer one.
            let base = ((clock >> 7) + ticks) % WRAP;
            let clock = base << 7 | (clock & 0x7f);
            packet[6..11].copy_from_slice(&clock.to_be_bytes()[3..]);
        }
        place += 1 + length;
    }
    let begins = packet[1] & 0x40 != 0;
    if !(has_payload && begins && packet.get(place..place + 3) == Some(&[0, 0, 1])) {
        return;
    }
    let stream = packet[place + 3];
    if !(0xc0..=0xef).contains(&stream) && stream != 0xbd {
        return;
    }
    let flags = packet[place + 7] >> 6;
    if flags & 2 != 0 {
        shift(&mut packet[place + 9..place + 14], ticks);
    }
    if flags == 3 {
        shift(&mut packet[place + 14..place + 19], ticks);
    }
}

fn shift(time: &mut [u8], ticks: u64) {
    let byte = |place: usize| u64::from(time[place]);
    let value = (byte(0) >> 1 & 7) << 30
        | byte(1) << 22
        | (byte(2) >> 1) << 15
        | byte(3) << 7
        | byte(4) >> 1;
    let value = (value + ticks) % WRAP;
    let part = |shift: u32, mask: u64| u8::try_from(value >> shift & mask).unwrap_or(0);
    time[0] = time[0] & 0xf1 | part(30, 7) << 1;
    time[1] = part(22, 0xff);
    time[2] = part(15, 0x7f) << 1 | 1;
    time[3] = part(7, 0xff);
    time[4] = part(0, 0x7f) << 1 | 1;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_a_time_past_its_largest_value() {
        let mut time = [0x2f, 0xff, 0xff, 0xff, 0xff];
        shift(&mut time, 1);
        assert_eq!(time, [0x21, 0, 1, 0, 1]);
        shift(&mut time, CLOCK);
        shift(&mut time, WRAP - CLOCK);
        assert_eq!(time, [0x21, 0, 1, 0, 1]);
    }
}
