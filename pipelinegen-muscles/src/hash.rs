//! The crate-wide canonical file digest.
//!
//! One implementation owns the sha256 contract (lowercase hex, exactly 64
//! characters) for execution, canonical-plan validation, extradata
//! fingerprints and certification benches. It used to fork `sha256sum` for
//! every call — including ~40 bytes of extradata, twice per probe — which paid
//! a process spawn plus a dynamic loader on a hot path. The digest is computed
//! in-process with the same `sha2` crate the other workspace binaries already
//! link; the output shape is validated here, so callers still get exactly the
//! canonical lowercase hex string.
use crate::error::MuscleError;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufReader, Read};

/// True for the canonical digest shape (64 lowercase hex characters).
pub(crate) fn is_lower_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Formats raw digest bytes as lowercase hex and re-validates the contract.
fn encode_digest(bytes: &[u8]) -> Result<String, MuscleError> {
    let mut digest = String::with_capacity(64);
    for byte in bytes {
        write!(digest, "{byte:02x}")
            .map_err(|error| MuscleError::generic(format!("format SHA256 digest: {error}")))?;
    }
    if !is_lower_sha256(&digest) {
        return Err(MuscleError::generic(
            "SHA256 implementation returned a non-canonical digest",
        ));
    }
    Ok(digest)
}

/// Computes the lowercase SHA256 digest of `path` in-process.
pub fn sha256_file(path: &str) -> Result<String, MuscleError> {
    let file = File::open(path)
        .map_err(|error| MuscleError::generic(format!("compute SHA256 for {path}: {error}")))?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| MuscleError::generic(format!("compute SHA256 for {path}: {error}")))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    encode_digest(&hasher.finalize())
}

/// Computes the lowercase SHA256 digest of in-memory bytes (the decoded
/// ffprobe extradata) with the same implementation and validation contract.
pub(crate) fn sha256_bytes(bytes: &[u8]) -> Result<String, MuscleError> {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    encode_digest(&hasher.finalize())
}
