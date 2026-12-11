//! The shared upstream HTTP clients of [`LlmRuntime`]: proxy routing and the CA bundle.
//!
//! Single responsibility: pick (and lazily build) the `reqwest` client for one upstream URL. The
//! routing rule is the one of every outbound client (`proxy_url::route`): a provider's
//! own proxy first (`direct`: none); otherwise a local host or a host on `network.no_proxy` goes
//! direct; every other host uses the global `network.proxy_url` (`direct`: none), else the
//! system proxy. Every
//! client trusts `network.ca_bundle_path` besides the system roots and resolves names through the
//! [`TimedResolver`], which refuses link-local and metadata answers.

use std::collections::HashMap;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use spanbay_base::ca_bundle::{FileStamp, bundle_stamp, load_ca_pem_stamped};
use spanbay_base::error::AppError;
use spanbay_base::net_guard::{self, HostClass};
use spanbay_base::proxy_url::{ProxyRoute, mask as mask_proxy_url, route, validate_proxy_url};
use spanbay_llm_ops::llm::timing::{ConnLedger, ConnectTimer, TimedResolver};

use super::LlmRuntime;

fn load_ca_roots_stamped(
    path: &str,
) -> Result<(Vec<reqwest::Certificate>, Option<FileStamp>), AppError> {
    let (pem, stamp) = load_ca_pem_stamped(path)?;
    if pem.is_empty() {
        return Ok((Vec::new(), stamp));
    }
    let roots = reqwest::Certificate::from_pem_bundle(&pem)
        .ok()
        .filter(|roots| !roots.is_empty())
        .ok_or_else(|| {
            AppError::validation("the CA bundle (network.ca_bundle_path) holds no certificate")
        })?;
    Ok((roots, stamp))
}
/// Minimum interval between `stat()` checks of an active CA bundle path.
const CA_CHECK_INTERVAL: Duration = Duration::from_secs(5);
/// Backoff after a CA bundle load/build failure so broken bundles are not re-read on every call.
const CA_FAILURE_BACKOFF: Duration = Duration::from_secs(5);

/// Builder shared by every upstream client. Redirects are never followed: reqwest would replay
/// the credential headers (`x-api-key`, extra headers) to whatever host the upstream names, so a
/// 3xx surfaces as a plain status error instead. DNS and connect go through the timing resolver
/// and connector layer. `roots` are added alongside the system roots.
fn http_builder(
    ledger: &Arc<ConnLedger>,
    roots: &[reqwest::Certificate],
) -> reqwest::ClientBuilder {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(Arc::new(TimedResolver::new(Arc::clone(ledger))))
        .connector_layer(ConnectTimer::new(Arc::clone(ledger)));
    for root in roots {
        builder = builder.add_root_certificate(root.clone());
    }
    builder
}

/// A recent CA bundle build failure cached for [`CA_FAILURE_BACKOFF`] so every incoming request
/// does not synchronously retry `stat`/read/parse while the bundle file is missing or broken.
struct BuildFailure {
    ca_bundle: String,
    retry_after: Instant,
    error: AppError,
}

/// The clients built for one CA bundle path and file stamp; a changed path or replaced/removed
/// bundle file rebuilds the whole set (checked at most once every [`CA_CHECK_INTERVAL`]).
pub(super) struct SharedClients {
    ca_bundle: String,
    ca_stamp: Option<FileStamp>,
    roots: Vec<reqwest::Certificate>,
    next_check: Instant,
    last_failure: Option<BuildFailure>,
    system: reqwest::Client,
    direct: reqwest::Client,
    /// Clients per explicit proxy URL.
    proxied: HashMap<String, reqwest::Client>,
}

impl SharedClients {
    /// The system-proxy and direct clients for `ca_bundle` (blank: system roots only). Reads the
    /// CA bundle at most once and constructs both clients from the same parsed certificates.
    pub(super) fn build(ledger: &Arc<ConnLedger>, ca_bundle: &str) -> Result<Self, AppError> {
        let (roots, ca_stamp) = load_ca_roots_stamped(ca_bundle)?;
        let build = |builder: reqwest::ClientBuilder| {
            builder.build().map_err(|error| {
                AppError::internal(format!("cannot build the HTTP client: {error}"))
            })
        };
        let system = build(http_builder(ledger, &roots))?;
        let direct = build(http_builder(ledger, &roots).no_proxy())?;
        Ok(Self {
            ca_bundle: ca_bundle.to_owned(),
            ca_stamp,
            roots,
            next_check: Instant::now() + CA_CHECK_INTERVAL,
            last_failure: None,
            system,
            direct,
            proxied: HashMap::new(),
        })
    }
}

enum ClientLookup {
    Hit(reqwest::Client),
    BuildProxied {
        proxy: String,
        roots: Vec<reqwest::Certificate>,
    },
    RecheckStamp(Option<FileStamp>),
    Rebuild,
}

enum RebuiltRoute {
    Ready(reqwest::Client),
    NeedProxied(String, Vec<reqwest::Certificate>),
}

impl LlmRuntime {
    /// Whether a request to `url` dials an explicit proxy (a refused or unresolvable peer
    /// is then the proxy).
    #[must_use]
    pub fn proxied_for(&self, url: &str, provider_proxy: &str) -> bool {
        let host = url::Url::parse(url)
            .ok()
            .and_then(|parsed| parsed.host_str().map(str::to_owned))
            .unwrap_or_default();
        let network = self.effective_network();
        matches!(
            route(provider_proxy, &network.proxy_url, &network.no_proxy, &host),
            ProxyRoute::Proxy(_)
        )
    }

    /// The HTTP client for `url`.
    ///
    /// Proxy choice: [`route`] (the provider's own `provider_proxy`, `direct` for none; direct for
    /// a local host or one on `network.no_proxy`; the global `network.proxy_url`; the system
    /// proxy). The clients trust
    /// `network.ca_bundle_path`; a path or file-stamp change rebuilds them on the next call.
    /// A link-local or metadata IP literal is refused here; a name resolving there is refused
    /// by the client's resolver (behind a proxy only literals can be checked).
    ///
    /// # Errors
    /// [`AppError::Validation`] when the URL's host is a link-local or metadata literal, the
    /// chosen proxy URL is not usable, or the CA bundle cannot be loaded.
    pub fn http_for(&self, url: &str, provider_proxy: &str) -> Result<reqwest::Client, AppError> {
        let parsed = url::Url::parse(url).ok();
        let host = parsed
            .as_ref()
            .and_then(url::Url::host_str)
            .unwrap_or_default();
        if net_guard::classify_host_literal(host) == Some(HostClass::LinkLocalOrMetadata) {
            return Err(AppError::validation(
                "refusing to connect to a link-local, cloud metadata or reserved address",
            ));
        }
        let network = self.effective_network();
        let ca_bundle = network.ca_bundle_path.trim();
        let route_choice = route(provider_proxy, &network.proxy_url, &network.no_proxy, host);
        let now = Instant::now();

        let lookup = {
            let clients = self
                .http_clients
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(failed) = clients.last_failure.as_ref()
                && failed.ca_bundle == ca_bundle
                && now < failed.retry_after
            {
                return Err(failed.error.clone());
            }
            if clients.ca_bundle != ca_bundle
                || (!ca_bundle.is_empty() && clients.ca_stamp.is_none())
            {
                ClientLookup::Rebuild
            } else if !ca_bundle.is_empty() && now >= clients.next_check {
                ClientLookup::RecheckStamp(clients.ca_stamp)
            } else {
                match &route_choice {
                    ProxyRoute::Direct => ClientLookup::Hit(clients.direct.clone()),
                    ProxyRoute::System => ClientLookup::Hit(clients.system.clone()),
                    ProxyRoute::Proxy(proxy) => match clients.proxied.get(proxy) {
                        Some(client) => ClientLookup::Hit(client.clone()),
                        None => ClientLookup::BuildProxied {
                            proxy: proxy.clone(),
                            roots: clients.roots.clone(),
                        },
                    },
                }
            }
        };

        let (proxy_to_build, roots) = match lookup {
            ClientLookup::Hit(client) => return Ok(client),
            ClientLookup::BuildProxied { proxy, roots } => (proxy, roots),
            ClientLookup::RecheckStamp(previous_stamp) => {
                // Perform `stat()` outside the lock so concurrent callers never block on disk I/O.
                let current_stamp = bundle_stamp(ca_bundle);
                let reused = if current_stamp.is_some() && current_stamp == previous_stamp {
                    let mut clients = self
                        .http_clients
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    if clients.ca_bundle == ca_bundle && clients.ca_stamp == previous_stamp {
                        clients.next_check = Instant::now() + CA_CHECK_INTERVAL;
                        Some(match &route_choice {
                            ProxyRoute::Direct => RebuiltRoute::Ready(clients.direct.clone()),
                            ProxyRoute::System => RebuiltRoute::Ready(clients.system.clone()),
                            ProxyRoute::Proxy(proxy) => match clients.proxied.get(proxy) {
                                Some(client) => RebuiltRoute::Ready(client.clone()),
                                None => {
                                    RebuiltRoute::NeedProxied(proxy.clone(), clients.roots.clone())
                                }
                            },
                        })
                    } else {
                        None
                    }
                } else {
                    None
                };
                match reused {
                    Some(RebuiltRoute::Ready(client)) => return Ok(client),
                    Some(RebuiltRoute::NeedProxied(proxy, roots)) => (proxy, roots),
                    None => match self.rebuild_clients_off_lock(ca_bundle, &route_choice)? {
                        RebuiltRoute::Ready(client) => return Ok(client),
                        RebuiltRoute::NeedProxied(proxy, roots) => (proxy, roots),
                    },
                }
            }
            ClientLookup::Rebuild => {
                match self.rebuild_clients_off_lock(ca_bundle, &route_choice)? {
                    RebuiltRoute::Ready(client) => return Ok(client),
                    RebuiltRoute::NeedProxied(proxy, roots) => (proxy, roots),
                }
            }
        };

        // Build the proxied client outside the lock using the already-loaded roots.
        validate_proxy_url(&proxy_to_build)?;
        let client = http_builder(&self.conn_ledger, &roots)
            .proxy(reqwest::Proxy::all(&proxy_to_build).map_err(|_| {
                AppError::validation(format!(
                    "invalid proxy URL {}",
                    mask_proxy_url(&proxy_to_build)
                ))
            })?)
            .build()
            .map_err(|error| {
                AppError::validation(format!(
                    "cannot use proxy {}: {}",
                    mask_proxy_url(&proxy_to_build),
                    error.without_url()
                ))
            })?;
        let mut clients = self
            .http_clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if clients.ca_bundle == ca_bundle {
            clients.proxied.insert(proxy_to_build, client.clone());
        }
        Ok(client)
    }

    /// Rebuilds the shared clients outside `http_clients`'s lock, then swaps them in briefly.
    /// Failures record a [`CA_FAILURE_BACKOFF`] entry so callers do not hammer disk on every call.
    fn rebuild_clients_off_lock(
        &self,
        ca_bundle: &str,
        route_choice: &ProxyRoute,
    ) -> Result<RebuiltRoute, AppError> {
        match SharedClients::build(&self.conn_ledger, ca_bundle) {
            Ok(built) => {
                let mut clients = self
                    .http_clients
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                *clients = built;
                Ok(match route_choice {
                    ProxyRoute::Direct => RebuiltRoute::Ready(clients.direct.clone()),
                    ProxyRoute::System => RebuiltRoute::Ready(clients.system.clone()),
                    ProxyRoute::Proxy(proxy) => {
                        RebuiltRoute::NeedProxied(proxy.clone(), clients.roots.clone())
                    }
                })
            }
            Err(error) => {
                let mut clients = self
                    .http_clients
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if clients.ca_bundle == ca_bundle {
                    clients.ca_stamp = None;
                }
                clients.last_failure = Some(BuildFailure {
                    ca_bundle: ca_bundle.to_owned(),
                    retry_after: Instant::now() + CA_FAILURE_BACKOFF,
                    error: error.clone(),
                });
                Err(error)
            }
        }
    }

    #[cfg(test)]
    pub(super) fn expire_ca_timers_for_test(&self) {
        let now = Instant::now();
        let mut clients = self
            .http_clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        clients.next_check = now;
        if let Some(failed) = clients.last_failure.as_mut() {
            failed.retry_after = now;
        }
    }
}

#[cfg(test)]
mod tests;
