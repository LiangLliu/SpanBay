//! Bounded, cached reading of PEM CA bundle files (`network.ca_bundle_path` and workspace CA
//! certificates).
//!
//! Single responsibility: enforce the 8 MiB file size cap, basic PEM certificate presence,
//! filesystem identity tracking ([`FileStamp`]), and short TTL caching without depending on any
//! HTTP client crate. Callers convert the returned PEM bytes into their TLS/HTTP library's
//! certificate type (e.g., `reqwest::Certificate::from_pem_bundle`).

use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::error::AppError;

/// Largest CA bundle file read, in bytes (a system bundle is about 200 KiB).
pub const MAX_CA_BUNDLE_BYTES: u64 = 8 * 1024 * 1024;

/// Short revalidation ceiling so even a same-tick, same-inode, same-size in-place edit cannot stay
/// cached indefinitely, while bursts of sniffer/balance checks avoid repeated disk reads.
const CACHE_TTL: Duration = Duration::from_secs(5);

/// PEM certificate block marker required in any valid CA bundle.
const PEM_CERT_BEGIN: &[u8] = b"-----BEGIN CERTIFICATE-----";

/// The PEM bytes of the last `network.ca_bundle_path` file read, keyed by path, file
/// identity/timestamps, and size.
static LAST_BUNDLE: Mutex<Option<CachedBundle>> = Mutex::new(None);

/// Identity, timestamps and byte length of a CA bundle file on disk, used to detect replacements
/// or deletions of the file at `network.ca_bundle_path`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    len: u64,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    mtime: i64,
    #[cfg(unix)]
    mtime_nsec: i64,
    #[cfg(unix)]
    ctime: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
    #[cfg(not(unix))]
    modified: Option<std::time::SystemTime>,
}

impl FileStamp {
    /// Captures the file identity and timestamps from filesystem metadata.
    #[must_use]
    pub fn of(meta: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Self {
                len: meta.len(),
                dev: meta.dev(),
                ino: meta.ino(),
                mtime: meta.mtime(),
                mtime_nsec: meta.mtime_nsec(),
                ctime: meta.ctime(),
                ctime_nsec: meta.ctime_nsec(),
            }
        }
        #[cfg(not(unix))]
        {
            Self {
                len: meta.len(),
                modified: meta.modified().ok(),
            }
        }
    }

    /// Stable string token for client cache keys (`len-mtime...`).
    #[must_use]
    pub fn cache_token(&self) -> String {
        #[cfg(unix)]
        {
            format!(
                "{}-{}-{}-{}.{}-{}.{}",
                self.len,
                self.dev,
                self.ino,
                self.mtime,
                self.mtime_nsec,
                self.ctime,
                self.ctime_nsec
            )
        }
        #[cfg(not(unix))]
        {
            let mtime = self
                .modified
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            format!("{}-{mtime}", self.len)
        }
    }
}

struct CachedBundle {
    path: String,
    stamp: FileStamp,
    loaded_at: Instant,
    pem: Arc<[u8]>,
}

/// Failure when reading and pre-checking a PEM CA bundle file on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaBundleError {
    /// File could not be opened or read.
    Io(std::io::ErrorKind),
    /// File exceeds [`MAX_CA_BUNDLE_BYTES`] (8 MiB).
    TooLarge,
    /// File is empty or contains no `-----BEGIN CERTIFICATE-----` PEM block.
    NoCertificates,
}

impl CaBundleError {
    /// Formats this error for `network.ca_bundle_path` callers.
    #[must_use]
    pub fn into_setting_error(self) -> AppError {
        match self {
            Self::Io(kind) => AppError::validation(format!(
                "cannot read the CA bundle (network.ca_bundle_path): {kind}"
            )),
            Self::TooLarge => {
                AppError::validation("the CA bundle (network.ca_bundle_path) is larger than 8 MiB")
            }
            Self::NoCertificates => {
                AppError::validation("the CA bundle (network.ca_bundle_path) holds no certificate")
            }
        }
    }
}

fn contains_pem_certificate(bytes: &[u8]) -> bool {
    bytes
        .windows(PEM_CERT_BEGIN.len())
        .any(|window| window == PEM_CERT_BEGIN)
}

/// Current [`FileStamp`] of `path`, or `None` when `path` is blank or `metadata` fails.
#[must_use]
pub fn bundle_stamp(path: &str) -> Option<FileStamp> {
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    std::fs::metadata(path).ok().as_ref().map(FileStamp::of)
}

/// Reads a PEM certificate file with the [`MAX_CA_BUNDLE_BYTES`] (8 MiB) bound and verifies that
/// it contains at least one PEM certificate block. Does not use the shared cache.
///
/// # Errors
/// [`CaBundleError::Io`], [`CaBundleError::TooLarge`], or [`CaBundleError::NoCertificates`].
pub fn read_pem_file_stamped(path: &str) -> Result<(Vec<u8>, Option<FileStamp>), CaBundleError> {
    let file = std::fs::File::open(path).map_err(|error| CaBundleError::Io(error.kind()))?;
    let stamp = file.metadata().ok().map(|meta| FileStamp::of(&meta));
    let mut bytes = Vec::new();
    file.take(MAX_CA_BUNDLE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| CaBundleError::Io(error.kind()))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_CA_BUNDLE_BYTES {
        return Err(CaBundleError::TooLarge);
    }
    if bytes.is_empty() || !contains_pem_certificate(&bytes) {
        return Err(CaBundleError::NoCertificates);
    }
    Ok((bytes, stamp))
}

/// Reads a PEM certificate file with the [`MAX_CA_BUNDLE_BYTES`] (8 MiB) bound and PEM presence
/// check (uncached).
///
/// # Errors
/// [`CaBundleError::Io`], [`CaBundleError::TooLarge`], or [`CaBundleError::NoCertificates`].
pub fn read_pem_bytes(path: &str) -> Result<Vec<u8>, CaBundleError> {
    read_pem_file_stamped(path).map(|(bytes, _)| bytes)
}

/// The PEM bytes of the CA bundle at `path` alongside its [`FileStamp`]; a blank path yields empty
/// bytes and `None`. Cached by `(path, stamp)` up to [`CACHE_TTL`].
///
/// # Errors
/// [`AppError::Validation`] when the file cannot be read, exceeds 8 MiB, or holds no certificate.
pub fn load_ca_pem_stamped(path: &str) -> Result<(Arc<[u8]>, Option<FileStamp>), AppError> {
    let path = path.trim();
    if path.is_empty() {
        return Ok((Arc::from(&[][..]), None));
    }
    if let Ok(meta) = std::fs::metadata(path) {
        let stamp = FileStamp::of(&meta);
        let cached = LAST_BUNDLE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(bundle) = cached.as_ref()
            && bundle.path == path
            && bundle.stamp == stamp
            && bundle.loaded_at.elapsed() < CACHE_TTL
        {
            return Ok((Arc::clone(&bundle.pem), Some(stamp)));
        }
    }
    let (bytes, stamp) = read_pem_file_stamped(path).map_err(CaBundleError::into_setting_error)?;
    let pem: Arc<[u8]> = Arc::from(bytes);
    if let Some(stamp) = stamp {
        *LAST_BUNDLE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(CachedBundle {
            path: path.to_owned(),
            stamp,
            loaded_at: Instant::now(),
            pem: Arc::clone(&pem),
        });
    }
    Ok((pem, stamp))
}

/// The PEM bytes of the CA bundle at `path`; a blank path yields empty bytes.
///
/// # Errors
/// [`AppError::Validation`] when the file cannot be read, exceeds 8 MiB, or holds no certificate.
pub fn load_ca_pem(path: &str) -> Result<Arc<[u8]>, AppError> {
    load_ca_pem_stamped(path).map(|(pem, _)| pem)
}

/// A self-signed CA certificate for the bundle tests.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub const TEST_CA_PEM: &str = "-----BEGIN CERTIFICATE-----\n\
    MIIBbDCCARKgAwIBAgIUbULgTdgKYCXtb5wwubnW/Qe8m/QwCgYIKoZIzj0EAwIw\n\
    GzEZMBcGA1UEAwwQUGluZ0RlY2sgVGVzdCBDQTAgFw0yNjExMDcwMzE5NDBaGA8y\n\
    MTI2MTAxNDAzMTk0MFowGzEZMBcGA1UEAwwQUGluZ0RlY2sgVGVzdCBDQTBZMBMG\n\
    ByqGSM49AgEGCCqGSM49AwEHA0IABLh3RvPPORoiGPEZxBstSzPPUuK6EQ/j9SED\n\
    aJfhq1ECR8wMiMOfJRZdk9GyCSOO1ZiskXPrNUjRmJAfIcPZUN6jMjAwMB0GA1Ud\n\
    DgQWBBS4NkpL3tMKMOR7CVQENr9wYVIYlDAPBgNVHRMBAf8EBTADAQH/MAoGCCqG\n\
    SM49BAMCA0gAMEUCIHE5xb5q/IDl2D3H0VEiuGjCT2MdDNHzGS+hpB67pYZHAiEA\n\
    5dUWvwluv2JTKEbWs+grsNRfav5Pv6D2zUlgafX7Ih8=\n\
    -----END CERTIFICATE-----\n";

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes `contents` to `<dir>/<name>.pem` and returns the path as text.
    fn write_pem(dir: &tempfile::TempDir, name: &str, contents: &[u8]) -> String {
        let path = dir.path().join(format!("{name}.pem"));
        std::fs::write(&path, contents).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn a_blank_path_is_no_bundle_and_a_good_file_yields_its_pem() {
        assert!(load_ca_pem("  ").unwrap().is_empty());
        let dir = tempfile::tempdir().unwrap();
        let path = write_pem(&dir, "good", TEST_CA_PEM.as_bytes());
        assert_eq!(load_ca_pem(&path).unwrap().as_ref(), TEST_CA_PEM.as_bytes());
    }

    #[test]
    fn a_changed_bundle_file_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_pem(&dir, "changing", TEST_CA_PEM.as_bytes());
        assert_eq!(load_ca_pem(&path).unwrap().len(), TEST_CA_PEM.len());
        let doubled = format!("{TEST_CA_PEM}\n{TEST_CA_PEM}");
        std::fs::write(&path, &doubled).unwrap();
        assert_eq!(load_ca_pem(&path).unwrap().len(), doubled.len());
    }

    #[cfg(unix)]
    #[test]
    fn a_same_size_same_mtime_atomic_replacement_misses_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_pem(&dir, "atomic", TEST_CA_PEM.as_bytes());
        assert_eq!(load_ca_pem(&path).unwrap().len(), TEST_CA_PEM.len());
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();

        let replacement = format!("{path}.next");
        let same_size_garbage = "x".repeat(TEST_CA_PEM.len());
        std::fs::write(&replacement, same_size_garbage).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
        std::fs::rename(&replacement, &path).unwrap();

        assert!(
            load_ca_pem(&path).is_err(),
            "replaced file with identical length and mtime must not serve cached PEM"
        );
    }

    #[test]
    fn a_missing_empty_or_oversized_file_is_a_validation_error() {
        let dir = tempfile::tempdir().unwrap();
        let empty = write_pem(&dir, "empty", b"no certificate here");
        for path in ["/nonexistent/pd-ca.pem".to_owned(), empty.clone()] {
            let error = load_ca_pem(&path).unwrap_err();
            assert!(matches!(error, AppError::Validation { .. }), "{path}");
            assert!(error.message().contains("ca_bundle_path"), "{path}");
        }

        let oversized = write_pem(
            &dir,
            "oversized",
            &vec![b'x'; usize::try_from(MAX_CA_BUNDLE_BYTES + 1).unwrap()],
        );
        let error = load_ca_pem(&oversized).unwrap_err();
        assert!(matches!(error, AppError::Validation { .. }));
        assert!(error.message().contains("8 MiB"));
    }
}
