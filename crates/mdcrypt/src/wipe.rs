use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{Ordering, compiler_fence};

/// Clearing a secret in a way the compiler may not remove.
///
/// Copies made earlier, by a `Vec` that grew for example, are out of reach.
pub trait Wipe {
    fn wipe(&mut self);
}

fn wipe_raw(start: *mut u8, len: usize) {
    for at in 0..len {
        // SAFETY: the callers below pass memory they borrow mutably, `len` bytes long.
        unsafe { start.add(at).write_volatile(0) };
    }
    compiler_fence(Ordering::SeqCst);
}

impl Wipe for [u8] {
    fn wipe(&mut self) {
        wipe_raw(self.as_mut_ptr(), self.len());
    }
}

impl Wipe for [u32] {
    fn wipe(&mut self) {
        wipe_raw(self.as_mut_ptr().cast(), size_of_val(self));
    }
}

/// Clears the whole allocation, spare capacity included, and leaves the vector empty.
impl Wipe for Vec<u8> {
    fn wipe(&mut self) {
        self.clear();
        wipe_raw(self.as_mut_ptr(), self.capacity());
    }
}

/// Clears the whole allocation, spare capacity included, and leaves the string empty.
impl Wipe for String {
    fn wipe(&mut self) {
        // SAFETY: an empty vector is valid UTF-8.
        unsafe { self.as_mut_vec() }.wipe();
    }
}

/// A secret that is wiped when dropped, and that `Debug` does not print.
#[derive(Clone, Default)]
pub struct Wiping<T: Wipe>(T);

impl<T: Wipe> Wiping<T> {
    pub fn new(secret: T) -> Self {
        Self(secret)
    }
}

impl<T: Wipe> Deref for Wiping<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Wipe> DerefMut for Wiping<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<T: Wipe> Drop for Wiping<T> {
    fn drop(&mut self) {
        self.0.wipe();
    }
}

impl<T: Wipe> fmt::Debug for Wiping<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

#[cfg(test)]
mod tests {
    use super::{Wipe, Wiping};

    #[test]
    fn the_whole_allocation_is_cleared() {
        let mut secret = Vec::with_capacity(64);
        secret.extend_from_slice(&[0xaa; 64]);
        secret.truncate(3);
        secret.wipe();
        assert!(secret.is_empty());
        assert!(secret.capacity() >= 64);
        // SAFETY: `wipe` wrote every byte of the capacity.
        unsafe { secret.set_len(64) };
        assert_eq!(secret, [0; 64]);

        let mut words = [u32::MAX; 5];
        words.wipe();
        assert_eq!(words, [0; 5]);
    }

    #[test]
    fn a_wiping_value_is_wiped_on_drop_and_not_printed() {
        struct Probe<'a>(&'a std::cell::Cell<bool>);
        impl Wipe for Probe<'_> {
            fn wipe(&mut self) {
                self.0.set(true);
            }
        }
        let wiped = std::cell::Cell::new(false);
        drop(Wiping::new(Probe(&wiped)));
        assert!(wiped.get());

        let mut secret = Wiping::new(String::from("hunter2"));
        secret.push('!');
        assert_eq!(*secret, "hunter2!");
        assert_eq!(format!("{secret:?}"), "<redacted>");
    }
}
