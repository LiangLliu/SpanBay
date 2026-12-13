//! The one-call network checks Settings runs on request: a CA bundle file and a proxy route.
//!
//! Single responsibility: answer "does this work?" with a result the page can show inline. A
//! check that finds a problem returns it in the result (`ok: false` and a sentence); only a
//! malformed request is an error. Nothing is stored and no secret is echoed.

use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use spanbay_base::ca_bundle::{CaBundleError, read_pem_bytes};
use spanbay_base::error::AppError;
use spanbay_base::proxy_url::{mask as mask_proxy_url, validate_proxy_url};

use spanbay_app_state::AppState;

/// What a CA bundle file holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaBundleInfoDto {
    /// The file is a usable bundle with at least one certificate.
    pub ok: bool,
    /// Certificates found (0 when the file is unusable).
    pub certificates: u32,
    /// What is wrong with the file; absent when `ok`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
fn bundle_problem(error: impl Into<String>) -> CaBundleInfoDto {
    CaBundleInfoDto {
        ok: false,
        certificates: 0,
        error: Some(error.into()),
    }
}

/// Reads the PEM bundle at `path` and counts its certificates, checking that each one can serve as
/// a trusted root. Blocking: it reads the file.
///
/// # Errors
/// [`AppError::Validation`] when `path` is blank, not absolute, over 1024 bytes or holds control
/// characters (the rules of the `network.ca_bundle_path` setting); every problem with the file
/// itself is reported in the result.
pub fn network_ca_test_impl(path: &str) -> Result<CaBundleInfoDto, AppError> {
    let path = path.trim();
    if path.is_empty()
        || path.len() > 1024
        || path.chars().any(char::is_control)
        || !Path::new(path).is_absolute()
    {
        return Err(AppError::validation(
            "the CA bundle path must be an absolute path of at most 1024 bytes without control characters",
        ));
    }
    let bytes = match read_pem_bytes(path) {
        Ok(bytes) => bytes,
        Err(CaBundleError::Io(kind)) => {
            return Ok(bundle_problem(format!(
                "The file could not be read: {kind}"
            )));
        }
        Err(CaBundleError::TooLarge) => {
            return Ok(bundle_problem("The file is larger than 8 MiB"));
        }
        Err(CaBundleError::NoCertificates) => {
            return Ok(bundle_problem("No certificates found in this file"));
        }
    };
    let Ok(certificates) = reqwest::Certificate::from_pem_bundle(&bytes) else {
        return Ok(bundle_problem("No certificates found in this file"));
    };
    if certificates.is_empty() {
        return Ok(bundle_problem("No certificates found in this file"));
    }
    let count = u32::try_from(certificates.len()).unwrap_or(u32::MAX);
    let usable = certificates
        .into_iter()
        .try_fold(reqwest::Client::builder(), |builder, certificate| {
            Some(builder.add_root_certificate(certificate))
        })
        .is_some_and(|builder| builder.build().is_ok());
    if !usable {
        return Ok(bundle_problem(
            "The certificates in this file cannot be used as trusted roots",
        ));
    }
    Ok(CaBundleInfoDto {
        ok: true,
        certificates: count,
        error: None,
    })
}

/// Where a proxy test sends its one request: any HTTP answer means the route works.
const PROXY_TEST_TARGET: &str = "https://api.openai.com/v1/models";

/// How a proxy test ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyTestOutcome {
    /// The target answered through the route.
    Connected,
    /// The proxy could not be reached.
    ProxyUnreachable,
    /// The proxy asked for credentials (407).
    ProxyAuth,
    /// The proxy refused the tunnel.
    ProxyRefused,
    /// The proxy (or the direct route) worked, the target did not answer in time or at all.
    TargetNoResponse,
}

/// The result of "Test connection" on Settings › Network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyTestDto {
    /// How the test ended.
    pub outcome: ProxyTestOutcome,
    /// The route taken: `system`, `direct` or `custom`.
    pub route: String,
    /// The host the test called.
    pub target: String,
    /// Time until the answer or the failure.
    pub elapsed_ms: u64,
    /// The transport failure's stable name when the target did not answer (`dns`, `tls`...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Sends one request through the proxy value `proxy_url` as typed (empty: the system proxy,
/// `direct`: none; the stored masked form stands for the stored URL), with the rest of Settings ›
/// Network (no-proxy hosts, CA file). Nothing is stored.
///
/// # Errors
/// [`AppError::Validation`] when `proxy_url` is not a usable proxy value.
pub async fn network_proxy_test_impl(
    state: &AppState,
    proxy_url: &str,
) -> Result<ProxyTestDto, AppError> {
    use spanbay_llm::llm::safe_http::client::ReqwestSafeHttp;
    use spanbay_llm::llm::safe_http::{SafeHttp, SafeMethod, SafeRequest, SafeTransportError as E};
    let mut network = state.effective_llm_network();
    let typed = proxy_url.trim();
    if typed != mask_proxy_url(&network.proxy_url) {
        validate_proxy_url(typed)?;
        typed.clone_into(&mut network.proxy_url);
    }
    let http = ReqwestSafeHttp::for_network(&network, PROXY_TEST_TARGET, "")?;
    let route = http.route().name().to_owned();
    let started = Instant::now();
    let request = SafeRequest {
        method: SafeMethod::Get,
        url: PROXY_TEST_TARGET.to_owned(),
        headers: Vec::new(),
        body: None,
        timeout: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(5),
        max_body: 1024,
        allow_private: false,
    };
    let result = http
        .send(request, &spanbay_base::cancel::CancelToken::new())
        .await;
    let (outcome, detail) = match result {
        Ok(_) => (ProxyTestOutcome::Connected, None),
        Err(E::ProxyUnreachable) => (ProxyTestOutcome::ProxyUnreachable, None),
        Err(E::ProxyAuth) => (ProxyTestOutcome::ProxyAuth, None),
        Err(E::ProxyRefused) => (ProxyTestOutcome::ProxyRefused, None),
        Err(other) => (
            ProxyTestOutcome::TargetNoResponse,
            Some(other.kind().to_owned()),
        ),
    };
    Ok(ProxyTestDto {
        outcome,
        route,
        target: "api.openai.com".to_owned(),
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        detail,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const CA_PEM: &str = "-----BEGIN CERTIFICATE-----\n\
        MIIBbDCCARKgAwIBAgIUbULgTdgKYCXtb5wwubnW/Qe8m/QwCgYIKoZIzj0EAwIw\n\
        GzEZMBcGA1UEAwwQUGluZ0RlY2sgVGVzdCBDQTAgFw0yNjExMDcwMzE5NDBaGA8y\n\
        MTI2MTAxNDAzMTk0MFowGzEZMBcGA1UEAwwQUGluZ0RlY2sgVGVzdCBDQTBZMBMG\n\
        ByqGSM49AgEGCCqGSM49AwEHA0IABLh3RvPPORoiGPEZxBstSzPPUuK6EQ/j9SED\n\
        aJfhq1ECR8wMiMOfJRZdk9GyCSOO1ZiskXPrNUjRmJAfIcPZUN6jMjAwMB0GA1Ud\n\
        DgQWBBS4NkpL3tMKMOR7CVQENr9wYVIYlDAPBgNVHRMBAf8EBTADAQH/MAoGCCqG\n\
        SM49BAMCA0gAMEUCIHE5xb5q/IDl2D3H0VEiuGjCT2MdDNHzGS+hpB67pYZHAiEA\n\
        5dUWvwluv2JTKEbWs+grsNRfav5Pv6D2zUlgafX7Ih8=\n\
        -----END CERTIFICATE-----\n";

    /// A `.pem` file holding `contents`, removed when the returned path drops.
    fn temp_file(contents: &[u8]) -> tempfile::TempPath {
        let path = tempfile::Builder::new()
            .suffix(".pem")
            .tempfile()
            .unwrap()
            .into_temp_path();
        std::fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn a_bundle_reports_how_many_certificates_it_holds() {
        let one = temp_file(CA_PEM.as_bytes());
        let two = temp_file(format!("{CA_PEM}\n{CA_PEM}").as_bytes());
        let first = network_ca_test_impl(one.to_str().unwrap()).unwrap();
        assert_eq!(
            first,
            CaBundleInfoDto {
                ok: true,
                certificates: 1,
                error: None
            }
        );
        assert_eq!(
            network_ca_test_impl(two.to_str().unwrap())
                .unwrap()
                .certificates,
            2
        );
    }

    #[test]
    fn a_file_without_certificates_or_unreadable_is_reported_not_raised() {
        let text = temp_file(b"not a certificate");
        let result = network_ca_test_impl(text.to_str().unwrap()).unwrap();
        assert!(!result.ok && result.certificates == 0);
        assert_eq!(
            result.error.as_deref(),
            Some("No certificates found in this file")
        );

        let missing = network_ca_test_impl("/no/such/bundle.pem").unwrap();
        assert!(!missing.ok);
        assert!(
            missing
                .error
                .unwrap()
                .starts_with("The file could not be read")
        );
    }

    #[test]
    fn a_malformed_path_is_a_validation_error() {
        for bad in ["", "  ", "relative.pem", "/tmp/a\u{0}b.pem"] {
            assert!(
                matches!(network_ca_test_impl(bad), Err(AppError::Validation { .. })),
                "{bad:?}"
            );
        }
    }
}
