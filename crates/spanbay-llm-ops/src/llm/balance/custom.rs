//! The run of the user's own balance query: the host rule, the request with the provider key in
//! the chosen auth style and the resolved headers. The stored form and its validation live in
//! `spanbay_llm_domain::llm::balance_state`; resolved header values never become part of a
//! report.

use serde_json::Value;

use spanbay_llm_domain::llm::balance_state::BalanceErrorKind;
use spanbay_llm_domain::llm::balance_state::BalanceReport;
use spanbay_llm_domain::llm::balance_state::CustomBalanceQuery;
use spanbay_llm_domain::llm::balance_state::UnitName;

use super::BalanceTarget;
use super::error::BalanceError;
use super::fetch::Session;
use super::report::seal;
use super::rules::{DivisorSpec, ExtractRules, UnitSpec};
use super::target::{host_of, normalise_origin, require_key};

/// The parts of a saved query's run that need the extraction rules and the session.
trait QueryRun {
    fn rules(&self) -> ExtractRules;

    /// The headers of the request to `self.url`, after every check and before anything is sent.
    fn prepare(
        &self,
        session: &mut Session<'_>,
        target: &BalanceTarget<'_>,
    ) -> Result<Vec<(String, String)>, BalanceError>;
}

impl QueryRun for CustomBalanceQuery {
    fn rules(&self) -> ExtractRules {
        ExtractRules {
            remaining: self.remaining_path.clone(),
            used: self.used_path.clone(),
            total: self.total_path.clone(),
            scope: self.scope.unwrap_or_default(),
            unit: UnitSpec::Fixed(self.unit),
            divisor: self.divisor.map(DivisorSpec::Number),
            unlimited_when: None,
            envelope: None,
            labels: Vec::new(),
        }
    }

    fn prepare(
        &self,
        session: &mut Session<'_>,
        target: &BalanceTarget<'_>,
    ) -> Result<Vec<(String, String)>, BalanceError> {
        let blocked = |message: String| BalanceError::new(BalanceErrorKind::Blocked, message);
        self.validate().map_err(blocked)?;
        if self.is_cross_host(&target.allowed_origins()) {
            if !self.cross_host {
                return Err(blocked(
                    "The query host is not one of the provider's endpoints and was not confirmed"
                        .to_owned(),
                ));
            }
            // The one place a key may leave the stored origins: the user confirmed this host.
            session
                .allow_origin(normalise_origin(&self.url).map_err(|error| blocked(error.message))?);
        }
        let mut headers = Vec::new();
        if let Some(header) = self.auth.header(require_key(target, self.auth)?) {
            headers.push(header);
        }
        for declared in &self.headers {
            let value = self
                .resolved_headers
                .0
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&declared.name))
                .map(|(_, value)| value)
                .ok_or_else(|| {
                    blocked(format!(
                        "Header {} has no value; nothing was sent",
                        declared.name
                    ))
                })?;
            if value.chars().any(char::is_control) {
                return Err(blocked(format!(
                    "Header {} has an invalid value",
                    declared.name
                )));
            }
            session.add_secrets([value.as_str()]);
            headers.push((declared.name.clone(), value.clone()));
        }
        Ok(headers)
    }
}

/// Runs the saved custom query.
///
/// # Errors
/// [`BalanceErrorKind::Blocked`] for an invalid query, an unconfirmed host or an unresolved
/// header (nothing is sent), the failure classes of the request, and a schema mismatch (the reason
/// as [`Session::safe_text`], like "Test query") when the paths do not match the body.
pub(super) async fn query(
    session: &mut Session<'_>,
    target: &BalanceTarget<'_>,
    custom: &CustomBalanceQuery,
    now_ms: i64,
) -> Result<BalanceReport, BalanceError> {
    let headers = custom.prepare(session, target)?;
    let url = &custom.url;
    let fetched = session.get(url, headers).await?;
    let endpoint = session.endpoint_label(url);
    reading(session, custom, &fetched.text, &fetched.json, url, now_ms)
        .map_err(|message| BalanceError::schema(session.safe_text(&message), &endpoint))
}

fn reading(
    session: &Session<'_>,
    custom: &CustomBalanceQuery,
    text: &str,
    json: &Value,
    url: &str,
    now_ms: i64,
) -> Result<BalanceReport, String> {
    let host = host_of(url).unwrap_or_default();
    let mut report = custom.rules().evaluate(text, &host, None)?;
    report.source_endpoint = Some(session.endpoint_label(url));
    if custom.unit == UnitName::Custom {
        report.unit_label = custom
            .unit_label
            .as_ref()
            .map(|label| label.trim().to_owned());
    }
    Ok(seal(report, json, session.secrets(), now_ms))
}
