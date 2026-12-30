// Copyright (c) Sean Lawlor
//
// This source code is licensed under both the MIT license found in the
// LICENSE-MIT file in the root directory of this source tree.

//! Hashing utilities mainly used around challenge computation

pub(crate) const DIGEST_BYTES: usize = 32;
pub(crate) type Digest = [u8; DIGEST_BYTES];

/// Compute a challenge digest without allocating a plaintext copy of the secret.
pub(crate) fn challenge_digest(secret: &'_ str, challenge: u32) -> Digest {
    use sha2::Digest as ShaDigest;

    let mut hasher = sha2::Sha256::new();
    hasher.update(challenge.to_be_bytes());
    hasher.update(secret.as_bytes());
    hasher.finalize().into()
}

/// Compare two byte slices in constant time with respect to their contents.
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&lhs, &rhs) in a.iter().zip(b.iter()) {
        diff |= lhs ^ rhs;
    }
    std::hint::black_box(diff) == 0
}

#[cfg(test)]
mod tests {

    use super::challenge_digest;
    use super::DIGEST_BYTES;

    #[test]
    fn test_challenge_digest_generation() {
        let secret = "cookie";
        let challenge: u32 = 42;
        let digest = challenge_digest(secret, challenge);
        assert_eq!(DIGEST_BYTES, digest.len());
        assert_eq!(
            digest,
            [
                20, 62, 0, 217, 211, 179, 29, 157, 36, 69, 47, 133, 172, 4, 68, 137, 83, 8, 26, 2,
                237, 2, 39, 46, 89, 44, 91, 19, 205, 66, 46, 247
            ]
        );
    }

    #[test]
    fn test_constant_time_eq() {
        use super::constant_time_eq;

        assert!(constant_time_eq(&[], &[]));
        assert!(constant_time_eq(&[1, 2, 3, 4], &[1, 2, 3, 4]));
        assert!(!constant_time_eq(&[1, 2, 3, 4], &[1, 2, 3, 5]));
        assert!(!constant_time_eq(&[1, 2, 3], &[1, 2, 3, 4]));
    }
}
