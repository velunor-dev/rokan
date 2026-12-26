//! Byte ring for session output and replay history. Each ring counts its own absolute offsets.
//! Reserve capacity without touching unused pages. Slices stop at the physical boundary, so
//! callers must resume at the next offset.

pub struct Buffer {
    data: Vec<u8>,
    capacity: usize,
    end: u64,
}

impl Buffer {
    pub fn new(capacity: usize) -> Buffer {
        Buffer {
            data: Vec::with_capacity(capacity),
            capacity,
            end: 0,
        }
    }

    pub fn start(&self) -> u64 {
        self.end - self.data.len() as u64
    }

    pub fn end(&self) -> u64 {
        self.end
    }

    pub fn push(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let taken = if self.data.len() < self.capacity {
                let taken = bytes.len().min(self.capacity - self.data.len());
                self.data.extend_from_slice(&bytes[..taken]);
                taken
            } else {
                let at = (self.end % self.capacity as u64) as usize;
                let taken = bytes.len().min(self.capacity - at);
                self.data[at..at + taken].copy_from_slice(&bytes[..taken]);
                taken
            };
            self.end = self.end.saturating_add(taken as u64);
            bytes = &bytes[taken..];
        }
    }

    pub fn slice(&self, from: u64, max: usize) -> &[u8] {
        let from = from.clamp(self.start(), self.end);
        let at = (from % self.capacity as u64) as usize;
        let length = ((self.end - from) as usize).min(max).min(self.data.len() - at);
        &self.data[at..at + length]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(buffer: &Buffer, mut from: u64, max: usize) -> Vec<u8> {
        let mut out = Vec::new();
        while from < buffer.end() {
            let part = buffer.slice(from, max);
            assert!(!part.is_empty());
            out.extend_from_slice(part);
            from = from.max(buffer.start()) + part.len() as u64;
        }
        out
    }

    #[test]
    fn offsets_are_absolute_and_a_slice_never_wraps() {
        let mut buffer = Buffer::new(8);
        assert_eq!((buffer.start(), buffer.end()), (0, 0));
        assert_eq!(buffer.slice(0, 8), b"");
        let all: Vec<u8> = (0..=40).collect();
        let mut pushed = 0;
        for size in [1, 5, 3, 7, 2, 7, 6] {
            buffer.push(&all[pushed..pushed + size]);
            pushed += size;
            let start = pushed.saturating_sub(8);
            assert_eq!((buffer.start(), buffer.end()), (start as u64, pushed as u64));
            assert_eq!(read(&buffer, 0, 3), all[start..pushed]);
            assert_eq!(read(&buffer, start as u64, 100), all[start..pushed]);
            assert_eq!(read(&buffer, pushed as u64 - 1, 100), [all[pushed - 1]]);
            let wrap = (pushed - pushed % 8) as u64;
            if wrap > start as u64 && wrap < pushed as u64 {
                assert_eq!(buffer.slice(start as u64, 100), &all[start..wrap as usize]);
                assert_eq!(buffer.slice(wrap, 100), &all[wrap as usize..pushed]);
            }
            assert_eq!(buffer.slice(pushed as u64, 100), b"");
            assert_eq!(buffer.slice(u64::MAX, 100), b"");
        }
    }

    #[test]
    fn a_push_larger_than_the_capacity_keeps_the_tail() {
        let mut buffer = Buffer::new(8);
        buffer.push(b"ab");
        let big: Vec<u8> = (100..120).collect();
        buffer.push(&big);
        assert_eq!((buffer.start(), buffer.end()), (14, 22));
        assert_eq!(read(&buffer, 0, 100), big[12..]);
        buffer.push(&big[..8]);
        assert_eq!((buffer.start(), buffer.end()), (22, 30));
        assert_eq!(read(&buffer, 0, 100), big[..8]);
    }
}
