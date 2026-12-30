use crate::Wipe;

/// The RC4 stream cipher. Encrypting and decrypting are the same operation.
pub struct Rc4 {
    state: [u8; 256],
    i: u8,
    j: u8,
}

impl Rc4 {
    /// `key` must be 1 to 256 bytes long.
    ///
    /// # Panics
    ///
    /// If it is not.
    #[must_use]
    pub fn new(key: &[u8]) -> Self {
        assert!((1..=256).contains(&key.len()), "RC4 key length");
        let mut state = [0; 256];
        for (value, byte) in (0..=255).zip(&mut state) {
            *byte = value;
        }
        let mut j = 0u8;
        for i in 0..256 {
            j = j.wrapping_add(state[i]).wrapping_add(key[i % key.len()]);
            state.swap(i, usize::from(j));
        }
        Self { state, i: 0, j: 0 }
    }

    /// Applies the next `data.len()` bytes of the key stream.
    pub fn apply(&mut self, data: &mut [u8]) {
        for byte in data {
            self.i = self.i.wrapping_add(1);
            let a = self.state[usize::from(self.i)];
            self.j = self.j.wrapping_add(a);
            let b = self.state[usize::from(self.j)];
            self.state.swap(usize::from(self.i), usize::from(self.j));
            *byte ^= self.state[usize::from(a.wrapping_add(b))];
        }
    }
}

impl Drop for Rc4 {
    fn drop(&mut self) {
        self.state.wipe();
    }
}

#[cfg(test)]
mod tests {
    use super::Rc4;

    #[test]
    fn rfc_6229_key_stream() {
        let mut stream = [0; 4112];
        Rc4::new(&[1, 2, 3, 4, 5]).apply(&mut stream);
        for (at, expected) in [
            (0, 0xb239_6305_f03d_c027_ccc3_524a_0a11_18a8_u128),
            (16, 0x6982_944f_18fc_82d5_89c4_03a4_7a0d_0919),
            (4096, 0xff25_b589_9599_6707_e51f_bdf0_8b34_d875),
        ] {
            assert_eq!(stream[at..at + 16], expected.to_be_bytes(), "at {at}");
        }
    }

    #[test]
    fn the_stream_continues_between_calls() {
        let mut whole = [0; 100];
        Rc4::new(b"key").apply(&mut whole);
        let mut pieces = [0; 100];
        let mut cipher = Rc4::new(b"key");
        for piece in pieces.chunks_mut(7) {
            cipher.apply(piece);
        }
        assert_eq!(pieces, whole);
    }
}
