//! One clock for a transport stream that was put together from several.
//!
//! When a stream breaks off and is opened again, its clock can stand anywhere: some seconds back, at zero, or hours on.
//! A player then shows the picture of one moment with the sound of another. Here every time in the stream is moved so
//! that the clock just goes on. Sound and picture are moved by the same amount, so they stay together.

/// The size of a packet, in bytes.
pub const PACKET: usize = 188;
/// The clock of a stream, in ticks for each second.
const SECOND: u64 = 90_000;
/// The clock starts again at zero after this many ticks, which is 26.5 hours.
const WRAP: u64 = 1 << 33;
/// How far the clock may move from one packet that has it to the next. More is another clock.
const LARGEST_STEP: u64 = 5 * SECOND;
/// How far it goes on where two streams are joined.
const JOINT: u64 = SECOND / 25;

/// Moves the times in the packets of a stream.
#[derive(Debug, Default)]
pub struct Clock {
    /// What is added to every time.
    offset: u64,
    /// The packets that carry the clock. Others are not looked at.
    carrier: Option<u16>,
    /// The last time as it came.
    last: Option<u64>,
    is_joined: bool,
}

fn after(earlier: u64, later: u64) -> u64 {
    later.wrapping_sub(earlier) % WRAP
}

impl Clock {
    /// Says that what follows comes from another connection.
    pub fn join(&mut self) {
        self.is_joined = self.last.is_some();
        self.carrier = None;
    }

    /// Moves the times in whole packets.
    pub fn pass(&mut self, packets: &mut [u8]) {
        for packet in packets.as_chunks_mut::<PACKET>().0 {
            self.packet(packet);
        }
    }

    fn packet(&mut self, packet: &mut [u8]) {
        if packet[0] != 0x47 || packet[3] & 0xc0 != 0 {
            return;
        }
        let kind = u16::from(packet[1] & 0x1f) << 8 | u16::from(packet[2]);
        let mut place = 4;
        if packet[3] & 0x20 != 0 {
            let length = usize::from(packet[4]);
            if length >= 7 && packet[5] & 0x10 != 0 {
                let time = read_clock(&packet[6..11]);
                if *self.carrier.get_or_insert(kind) == kind {
                    self.follow(time);
                }
                write_clock(&mut packet[6..11], (time + self.offset) % WRAP);
            }
            place += 1 + length;
        }
        if packet[1] & 0x40 != 0 && packet[3] & 0x10 != 0 {
            self.times(packet, place);
        }
    }

    /// Follows the clock, and joins it to the last one when it is another.
    fn follow(&mut self, time: u64) {
        if let Some(last) = self.last {
            let step = after(last, time);
            if self.is_joined || step > LARGEST_STEP {
                let goes_on = (last + self.offset + JOINT) % WRAP;
                self.offset = after(time, goes_on);
            }
        }
        self.is_joined = false;
        self.last = Some(time);
    }

    /// Moves the times at the start of a piece of picture, sound or subtitles.
    fn times(&self, packet: &mut [u8], place: usize) {
        let Some(head) = packet.get_mut(place..) else {
            return;
        };
        if head.len() < 9
            || head[..3] != [0, 0, 1]
            || !matches!(head[3], 0xbd | 0xc0..=0xef | 0xfd)
            || head[6] & 0xc0 != 0x80
        {
            return;
        }
        let flags = head[7] >> 6;
        for (is_there, from) in [(flags & 2 != 0, 9), (flags == 3, 14)] {
            if is_there && let Some(time) = head.get_mut(from..from + 5) {
                let moved = (read_time(time) + self.offset) % WRAP;
                write_time(time, moved);
            }
        }
    }
}

fn read_clock(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0, |clock, byte| clock << 8 | u64::from(*byte))
        >> 7
}

fn write_clock(bytes: &mut [u8], time: u64) {
    let rest = u64::from(bytes[4] & 0x7f);
    bytes.copy_from_slice(&(time << 7 | rest).to_be_bytes()[3..]);
}

fn read_time(bytes: &[u8]) -> u64 {
    let part = |place: usize, mask: u8| u64::from(bytes[place] & mask);
    part(0, 0x0e) << 29
        | part(1, 0xff) << 22
        | part(2, 0xfe) << 14
        | part(3, 0xff) << 7
        | part(4, 0xfe) >> 1
}

fn write_time(bytes: &mut [u8], time: u64) {
    let bits = |value: u64| value.to_be_bytes()[7];
    bytes[0] = bytes[0] & 0xf1 | bits(time >> 29 & 0x0e);
    bytes[1] = bits(time >> 22 & 0xff);
    bytes[2] = bytes[2] & 1 | bits(time >> 14 & 0xfe);
    bytes[3] = bits(time >> 7 & 0xff);
    bytes[4] = bytes[4] & 1 | bits(time << 1 & 0xfe);
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// A packet with the clock, and the start of a piece that has a time.
    fn packet(kind: u16, clock: Option<u64>, time: Option<u64>) -> Vec<u8> {
        let mut packet = vec![0xff; PACKET];
        packet[0] = 0x47;
        packet[1] = u8::try_from(kind >> 8).unwrap() | if time.is_some() { 0x40 } else { 0 };
        packet[2] = u8::try_from(kind & 0xff).unwrap();
        packet[3] = 0x10;
        let mut place = 4;
        if let Some(clock) = clock {
            packet[3] = 0x30;
            packet[4] = 7;
            packet[5] = 0x10;
            write_clock(&mut packet[6..11], clock);
            place = 12;
        }
        if let Some(time) = time {
            packet[place..place + 9].copy_from_slice(&[0, 0, 1, 0xe0, 0, 0, 0x80, 0x80, 5]);
            packet[place + 9..place + 14].copy_from_slice(&[0x21, 0, 1, 0, 1]);
            write_time(&mut packet[place + 9..place + 14], time);
        }
        packet
    }

    /// What comes out for a packet with a clock and a time that is a second later.
    fn passed(clock: &mut Clock, at: u64) -> (u64, u64) {
        let mut packet = packet(256, Some(at), Some((at + SECOND) % WRAP));
        clock.pass(&mut packet);
        (read_clock(&packet[6..11]), read_time(&packet[21..26]))
    }

    #[test]
    fn leaves_a_sound_stream_alone() {
        let mut clock = Clock::default();
        for at in [0, SECOND, 5 * SECOND, WRAP - 1] {
            clock = Clock::default();
            assert_eq!(passed(&mut clock, at), (at, (at + SECOND) % WRAP));
        }
        assert_eq!(
            passed(&mut clock, SECOND - 1),
            (SECOND - 1, 2 * SECOND - 1),
            "past the largest value"
        );
    }

    #[test]
    fn goes_on_where_the_last_connection_ended() {
        for next in [
            0,
            99 * SECOND,
            100 * SECOND,
            100 * SECOND - 1,
            50_000 * SECOND,
            WRAP - 5,
        ] {
            let mut clock = Clock::default();
            passed(&mut clock, 100 * SECOND);
            clock.join();
            assert_eq!(
                passed(&mut clock, next),
                (100 * SECOND + JOINT, 101 * SECOND + JOINT),
                "{next}"
            );
            assert_eq!(
                passed(&mut clock, (next + 9) % WRAP).0,
                100 * SECOND + JOINT + 9
            );
        }
    }

    #[test]
    fn joins_another_clock_in_the_same_connection() {
        let mut clock = Clock::default();
        passed(&mut clock, 100 * SECOND);
        assert_eq!(passed(&mut clock, 7).0, 100 * SECOND + JOINT);
        assert_eq!(passed(&mut clock, 7 + SECOND).0, 101 * SECOND + JOINT);
        assert_eq!(passed(&mut clock, 900 * SECOND).0, 101 * SECOND + 2 * JOINT);
    }

    #[test]
    fn sound_and_picture_move_together() {
        let mut clock = Clock::default();
        passed(&mut clock, 100 * SECOND);
        clock.join();
        passed(&mut clock, 3 * SECOND);
        let mut sound = packet(257, None, Some(3 * SECOND + 77));
        clock.pass(&mut sound);
        assert_eq!(read_time(&sound[13..18]), 100 * SECOND + JOINT + 77);
    }

    #[test]
    fn follows_one_clock_of_several() {
        let mut clock = Clock::default();
        passed(&mut clock, 100 * SECOND);
        let mut other = packet(300, Some(5_000 * SECOND), None);
        clock.pass(&mut other);
        assert_eq!(read_clock(&other[6..11]), 5_000 * SECOND);
        assert_eq!(passed(&mut clock, 101 * SECOND).0, 101 * SECOND);
    }

    proptest! {
        #[test]
        fn never_fails_on_anything(bytes in proptest::collection::vec(any::<u8>(), PACKET), field: u8, flags: u8, length: u8) {
            let mut bytes = bytes;
            bytes[0] = 0x47;
            bytes[3] = field & 0x3f;
            bytes[4] = length;
            bytes[5] = flags;
            let mut clock = Clock::default();
            clock.pass(&mut bytes);
            clock.join();
            clock.pass(&mut bytes);
            prop_assert_eq!(bytes[0], 0x47);
        }

        #[test]
        fn a_time_reads_as_it_was_written(time in 0..WRAP) {
            let mut bytes = [0x21, 0, 1, 0, 1];
            write_time(&mut bytes, time);
            prop_assert_eq!(read_time(&bytes), time);
            prop_assert_eq!((bytes[0] & 0xf1, bytes[2] & 1, bytes[4] & 1), (0x21, 1, 1));
            let mut clock = [0, 0, 0, 0, 0x7e];
            write_clock(&mut clock, time);
            prop_assert_eq!((read_clock(&clock), clock[4] & 0x7f), (time, 0x7e));
        }
    }
}
