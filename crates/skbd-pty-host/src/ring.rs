//! The last of what a terminal wrote, addressed by how many bytes came before.

use std::collections::VecDeque;

/// The newest bytes of a stream, up to a fixed number of them.
pub struct Ring {
    kept: VecDeque<u8>,
    /// How many bytes the stream has carried in all.
    end: u64,
    room: usize,
}

impl Ring {
    pub fn new(room: usize) -> Self {
        Ring { kept: VecDeque::new(), end: 0, room }
    }

    /// The offset of the oldest byte still kept.
    pub fn start(&self) -> u64 {
        self.end - self.kept.len() as u64
    }

    /// The offset the next byte will have.
    pub fn end(&self) -> u64 {
        self.end
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.kept.extend(bytes);
        self.end += bytes.len() as u64;
        let over = self.kept.len().saturating_sub(self.room);
        self.kept.drain(..over);
    }

    /// The nearest offset to `from` that can still be read from.
    pub fn nearest(&self, from: u64) -> u64 {
        from.clamp(self.start(), self.end)
    }

    /// Up to `most` bytes from `from` on, which is an offset still kept.
    pub fn read(&self, from: u64, most: usize) -> Vec<u8> {
        let skip = (self.nearest(from) - self.start()) as usize;
        self.kept.iter().skip(skip).take(most).copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_read_back_from_the_offset_they_were_written_at() {
        let mut ring = Ring::new(8);
        ring.push(b"abcd");
        assert_eq!((ring.start(), ring.end()), (0, 4));
        assert_eq!(ring.read(0, 16), b"abcd");
        assert_eq!(ring.read(2, 1), b"c");
        assert!(ring.read(4, 16).is_empty());
    }

    #[test]
    fn the_oldest_bytes_go_first_and_the_offsets_stay() {
        let mut ring = Ring::new(8);
        ring.push(b"abcdef");
        ring.push(b"ghijkl");
        assert_eq!((ring.start(), ring.end()), (4, 12));
        assert_eq!(ring.read(4, 16), b"efghijkl");
        assert_eq!(ring.read(10, 16), b"kl");
        // One push larger than the ring keeps its tail.
        ring.push(b"0123456789");
        assert_eq!((ring.start(), ring.end()), (14, 22));
        assert_eq!(ring.read(14, 16), b"23456789");
    }

    #[test]
    fn an_offset_that_is_gone_or_not_yet_written_reads_from_the_nearest() {
        let mut ring = Ring::new(4);
        ring.push(b"abcdefgh");
        assert_eq!(ring.nearest(0), 4);
        assert_eq!(ring.nearest(6), 6);
        assert_eq!(ring.nearest(99), 8);
        assert_eq!(ring.read(0, 16), b"efgh");
        assert!(ring.read(99, 16).is_empty());
    }
}
