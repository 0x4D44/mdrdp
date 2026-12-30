//! The old algorithms NTLM and RDP licensing need, and the small tools for handling secrets.
//!
//! - [`md4`], [`md5`], [`hmac_md5`] and [`Rc4`]. All are broken by modern standards: only for
//!   protocols that require them.
//! - [`fill_random`], from the operating system
//! - [`Wipe`] and [`Wiping`], which clear memory that held a secret
//! - [`ct_eq`], a comparison whose time does not depend on where the inputs differ

mod md;
mod random;
mod rc4;
mod wipe;

pub use md::{Md5, hmac_md5, md4, md5};
pub use random::fill_random;
pub use rc4::Rc4;
pub use wipe::{Wipe, Wiping};

/// Whether `a` equals `b`. Takes the same time wherever they differ; their lengths are not secret.
#[must_use]
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let difference = a
        .iter()
        .zip(b)
        .fold(0, |all, (a, b)| std::hint::black_box(all | (a ^ b)));
    std::hint::black_box(difference) == 0
}

#[cfg(test)]
mod tests {
    use super::ct_eq;

    #[test]
    fn ct_eq_sees_every_byte() {
        let a = [7u8; 20];
        assert!(ct_eq(&a, &a));
        assert!(ct_eq(&[], &[]));
        assert!(!ct_eq(&a, &a[..19]));
        for at in 0..a.len() {
            for bit in 0..8 {
                let mut b = a;
                b[at] ^= 1 << bit;
                assert!(!ct_eq(&a, &b), "byte {at} bit {bit}");
            }
        }
    }
}
