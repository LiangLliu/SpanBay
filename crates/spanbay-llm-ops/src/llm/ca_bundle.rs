//! The `network.ca_bundle_path` PEM bundle as extra trusted roots of the LLM HTTP clients.
//!
//! Single responsibility: read the file once into [`reqwest::Certificate`]s. The shared upstream
//! clients (`LlmRuntime::http_for`) and the safe transport (`ReqwestSafeHttp`, used by balance,
//! model refresh, key test and the sniffer) both trust the same bundle.

use std::io::Read;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use spanbay_base::error::AppError;

/// Short revalidation ceiling so even a same-tick, same-inode, same-size in-place edit cannot stay
/// cached indefinitely, while bursts of sniffer/balance checks avoid repeated disk reads.
const CACHE_TTL: Duration = Duration::from_secs(5);

/// The parsed bundle of the last file read, keyed by path, file identity/timestamps and size.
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
    fn of(meta: &std::fs::Metadata) -> Self {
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
}

struct CachedBundle {
    path: String,
    stamp: FileStamp,
    loaded_at: Instant,
    roots: Vec<reqwest::Certificate>,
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

/// The certificates of the PEM file at `path` alongside its [`FileStamp`]; a blank path yields no
/// roots and `None`.
///
/// # Errors
/// [`AppError::Validation`] when the file cannot be read or holds no certificate.
pub fn load_ca_roots_stamped(
    path: &str,
) -> Result<(Vec<reqwest::Certificate>, Option<FileStamp>), AppError> {
    let path = path.trim();
    if path.is_empty() {
        return Ok((Vec::new(), None));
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
            return Ok((bundle.roots.clone(), Some(stamp)));
        }
    }
    let mut file = std::fs::File::open(path).map_err(|error| {
        AppError::validation(format!(
            "cannot read the CA bundle (network.ca_bundle_path): {}",
            error.kind()
        ))
    })?;
    let stamp = file.metadata().ok().map(|meta| FileStamp::of(&meta));
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|error| {
        AppError::validation(format!(
            "cannot read the CA bundle (network.ca_bundle_path): {}",
            error.kind()
        ))
    })?;
    let roots = reqwest::Certificate::from_pem_bundle(&bytes)
        .ok()
        .filter(|roots| !roots.is_empty())
        .ok_or_else(|| {
            AppError::validation("the CA bundle (network.ca_bundle_path) holds no certificate")
        })?;
    if let Some(stamp) = stamp {
        *LAST_BUNDLE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(CachedBundle {
            path: path.to_owned(),
            stamp,
            loaded_at: Instant::now(),
            roots: roots.clone(),
        });
    }
    Ok((roots, stamp))
}

/// The certificates of the PEM file at `path`; a blank path is no bundle.
///
/// # Errors
/// [`AppError::Validation`] when the file cannot be read or holds no certificate.
pub fn load_ca_roots(path: &str) -> Result<Vec<reqwest::Certificate>, AppError> {
    load_ca_roots_stamped(path).map(|(roots, _)| roots)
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

    fn write_pem(name: &str, contents: &str) -> String {
        let path = std::env::temp_dir().join(format!("pd-ca-{name}-{}.pem", std::process::id()));
        std::fs::write(&path, contents).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn a_blank_path_is_no_bundle_and_a_good_file_yields_its_roots() {
        assert!(load_ca_roots("  ").unwrap().is_empty());
        assert_eq!(
            load_ca_roots(&write_pem("good", TEST_CA_PEM))
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn a_changed_bundle_file_is_read_again() {
        let path = write_pem("changing", TEST_CA_PEM);
        assert_eq!(load_ca_roots(&path).unwrap().len(), 1);
        // Same path, different content: the cache must not hide the change.
        std::fs::write(&path, format!("{TEST_CA_PEM}\n{TEST_CA_PEM}")).unwrap();
        assert_eq!(load_ca_roots(&path).unwrap().len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_same_size_same_mtime_atomic_replacement_misses_the_cache() {
        let path = write_pem("atomic", TEST_CA_PEM);
        assert_eq!(load_ca_roots(&path).unwrap().len(), 1);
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
            load_ca_roots(&path).is_err(),
            "replaced file with identical length and mtime must not serve cached roots"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_missing_or_certificate_free_file_is_a_validation_error() {
        for path in [
            "/nonexistent/pd-ca.pem".to_owned(),
            write_pem("empty", "no certificate here"),
        ] {
            let error = load_ca_roots(&path).unwrap_err();
            assert!(matches!(error, AppError::Validation { .. }), "{path}");
            assert!(error.message().contains("ca_bundle_path"), "{path}");
        }
    }
}
