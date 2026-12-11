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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock before epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pipelinegen-hash-{}-{nanos}-{name}",
            std::process::id()
        ));
        std::fs::write(&path, bytes).expect("write hash fixture");
        path
    }

    #[test]
    fn sha256_bytes_matches_known_vectors() {
        assert_eq!(
            sha256_bytes(b"").expect("empty digest"),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_bytes(b"abc").expect("abc digest"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn sha256_file_streams_empty_small_and_multichunk_files() {
        let empty = temp_file("empty", b"");
        let small = temp_file("small", b"abc");
        // 300_000 bytes crosses the 64 KiB read buffer several times; the
        // expected digest is the published SHA-256 of 300000 zero bytes.
        let multichunk = temp_file("multichunk", &vec![0u8; 300_000]);

        assert_eq!(
            sha256_file(empty.to_str().unwrap()).expect("empty file digest"),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_file(small.to_str().unwrap()).expect("small file digest"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_file(multichunk.to_str().unwrap()).expect("multichunk digest"),
            "886715e4051e827f4fe215df3053af3f85ad0d352db2c829c7487af6d78efe30"
        );
        assert_eq!(
            sha256_file(multichunk.to_str().unwrap()).expect("multichunk digest"),
            sha256_bytes(&vec![0u8; 300_000]).expect("in-memory digest")
        );

        for path in [empty, small, multichunk] {
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn sha256_file_reports_a_missing_path() {
        let missing = std::env::temp_dir().join(format!(
            "pipelinegen-hash-missing-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&missing);
        assert!(sha256_file(missing.to_str().unwrap()).is_err());
    }

    #[test]
    fn is_lower_sha256_is_strict() {
        let valid = "a".repeat(64);
        assert!(is_lower_sha256(&valid));
        assert!(!is_lower_sha256(&"A".repeat(64)));
        assert!(!is_lower_sha256(&"a".repeat(63)));
        assert!(!is_lower_sha256(&"a".repeat(65)));
        assert!(!is_lower_sha256(&format!("{}g", "a".repeat(63))));
    }
}
