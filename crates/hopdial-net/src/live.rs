use bytes::{Bytes, BytesMut};
use hopdial_core::sniff;
use hopdial_core::transport::{Clock, PACKET};

/// Passes a transport stream on in whole packets and with one clock, so that a stream that broke off can be joined to
/// the next one.
#[derive(Default)]
pub(crate) struct Packets {
    rest: BytesMut,
    clock: Clock,
}

impl Packets {
    /// Takes the next bytes and gives the whole packets so far.
    pub(crate) fn take(&mut self, bytes: &[u8]) -> Bytes {
        self.rest.extend_from_slice(bytes);
        let mut whole = self.rest.len() / PACKET * PACKET;
        if whole > 0 && self.rest[whole - PACKET] != 0x47 {
            // Bytes were lost on the way. The packets begin somewhere else now.
            if let Some(place) = sniff::packet(&self.rest) {
                let _ = self.rest.split_to(place);
                whole = self.rest.len() / PACKET * PACKET;
            }
        }
        let mut packets = self.rest.split_to(whole);
        self.clock.pass(&mut packets);
        packets.freeze()
    }

    /// Forgets the half packet of a stream that broke off.
    pub(crate) fn restart(&mut self) {
        self.rest.clear();
        self.clock.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(count: usize) -> Vec<u8> {
        (0..count)
            .flat_map(|number| {
                std::iter::once(0x47)
                    .chain(std::iter::repeat_n(u8::try_from(number % 64).unwrap(), 187))
            })
            .collect()
    }

    #[test]
    fn gives_whole_packets_however_they_arrive() {
        let whole = stream(40);
        for size in [1, 7, 187, 188, 189, 5000] {
            let mut packets = Packets::default();
            let passed: Vec<u8> = whole
                .chunks(size)
                .flat_map(|piece| packets.take(piece).to_vec())
                .collect();
            assert_eq!(passed, whole, "{size}");
        }
    }

    #[test]
    fn a_half_packet_does_not_get_through() {
        let whole = stream(4);
        let mut packets = Packets::default();
        assert_eq!(packets.take(&whole[..300]).len(), 188);
        packets.restart();
        assert_eq!(packets.take(&whole), whole);
    }

    #[test]
    fn finds_the_packets_again_after_a_loss() {
        let whole = stream(30);
        let mut packets = Packets::default();
        packets.take(&whole[..188 * 5]);
        let passed = packets.take(&whole[188 * 5 + 50..]);
        assert_eq!(passed.len() % 188, 0);
        assert!(passed.len() > 188 * 15);
        assert!(passed.chunks(188).all(|packet| packet[0] == 0x47));
    }
}
