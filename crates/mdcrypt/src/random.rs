/// Fills `buffer` from the operating system's random number generator.
///
/// # Panics
///
/// If the operating system cannot supply random bytes: there is no safe way to go on.
pub fn fill_random(buffer: &mut [u8]) {
    os::fill(buffer);
}

#[cfg(unix)]
mod os {
    use std::ffi::c_void;

    unsafe extern "C" {
        fn arc4random_buf(buffer: *mut c_void, len: usize);
    }

    pub fn fill(buffer: &mut [u8]) {
        // SAFETY: the pointer and length describe a writable slice. This call cannot fail.
        unsafe { arc4random_buf(buffer.as_mut_ptr().cast(), buffer.len()) }
    }
}

#[cfg(windows)]
mod os {
    use std::ffi::c_void;

    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 2;

    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(algorithm: *mut c_void, buffer: *mut u8, len: u32, flags: u32) -> i32;
    }

    pub fn fill(buffer: &mut [u8]) {
        for piece in buffer.chunks_mut(1 << 30) {
            // SAFETY: the pointer and length describe a writable slice. The length fits in 32
            // bits, and a null algorithm is what this flag requires.
            let status = unsafe {
                BCryptGenRandom(
                    std::ptr::null_mut(),
                    piece.as_mut_ptr(),
                    piece.len() as u32,
                    BCRYPT_USE_SYSTEM_PREFERRED_RNG,
                )
            };
            assert!(status >= 0, "no random bytes from Windows: {status:#x}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fill_random;

    #[test]
    fn fills_the_whole_buffer_differently_each_time() {
        fill_random(&mut []);
        let mut seen = [0u8; 64];
        for _ in 0..20 {
            let mut bytes = [0; 64];
            fill_random(&mut bytes);
            for (seen, byte) in seen.iter_mut().zip(bytes) {
                *seen |= byte;
            }
        }
        // A byte that is still zero after 20 draws was never written.
        assert!(seen.iter().all(|&byte| byte != 0));
        let (mut a, mut b) = ([0; 32], [0; 32]);
        fill_random(&mut a);
        fill_random(&mut b);
        assert_ne!(a, b);
    }
}
