//! Layered `{{variable}}` scopes and template interpolation for requests.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use thiserror::Error;

use spanbay_base::id::uuid_v4;

use crate::models::{EnvironmentVariable, VariableResolutionSource};
/// Prefix of an explicit app-global variable reference (`{{global.KEY}}`), which resolves only
/// against the active Global Profile and the Global Vault (skipping workspace/collection/local).
pub const GLOBAL_NAMESPACE_PREFIX: &str = "global.";

/// Failure modes when resolving variables or interpolating a template.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VariableResolutionError {
    #[error("unresolved variables: {keys:?}")]
    UnresolvedVariables { keys: Vec<String> },
}

impl From<VariableResolutionError> for spanbay_base::error::AppError {
    fn from(error: VariableResolutionError) -> Self {
        Self::validation(error.to_string())
    }
}

/// Variable scopes ordered from broadest to narrowest:
/// app_globals, global_profile, globals (workspace), collection, environment, data, local.
#[derive(Debug, Default)]
pub struct VariableScopes {
    app_globals: Vec<EnvironmentVariable>,
    global_profile: Vec<EnvironmentVariable>,
    globals: Vec<EnvironmentVariable>,
    collection: Vec<EnvironmentVariable>,
    environment: Vec<EnvironmentVariable>,
    data: Vec<EnvironmentVariable>,
    local: Vec<EnvironmentVariable>,
    index: OnceLock<ScopeIndex>,
    lookup_count: AtomicUsize,
}

#[derive(Debug, Default)]
struct ScopeIndex {
    plain: HashMap<String, (usize, usize)>,
    global: HashMap<String, (usize, usize)>,
}

impl Clone for VariableScopes {
    fn clone(&self) -> Self {
        Self {
            app_globals: self.app_globals.clone(),
            global_profile: self.global_profile.clone(),
            globals: self.globals.clone(),
            collection: self.collection.clone(),
            environment: self.environment.clone(),
            data: self.data.clone(),
            local: self.local.clone(),
            index: OnceLock::new(),
            lookup_count: AtomicUsize::new(0),
        }
    }
}

impl PartialEq for VariableScopes {
    fn eq(&self, other: &Self) -> bool {
        self.app_globals == other.app_globals
            && self.global_profile == other.global_profile
            && self.globals == other.globals
            && self.collection == other.collection
            && self.environment == other.environment
            && self.data == other.data
            && self.local == other.local
    }
}

impl Eq for VariableScopes {}

impl VariableScopes {
    /// Creates an empty set of scopes.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the app-global vault scope, the broadest scope across all workspaces.
    #[must_use]
    pub fn with_app_globals(mut self, variables: Vec<EnvironmentVariable>) -> Self {
        self.app_globals = variables;
        self.clear_index();
        self
    }

    /// Replaces the active global profile scope, overriding app-global vault keys.
    #[must_use]
    pub fn with_global_profile_vars(mut self, variables: Vec<EnvironmentVariable>) -> Self {
        self.global_profile = variables;
        self.clear_index();
        self
    }

    /// Replaces the workspace globals scope.
    #[must_use]
    pub fn with_globals(mut self, variables: Vec<EnvironmentVariable>) -> Self {
        self.globals = variables;
        self.clear_index();
        self
    }

    /// Replaces the collection scope.
    #[must_use]
    pub fn with_collection_vars(mut self, variables: Vec<EnvironmentVariable>) -> Self {
        self.collection = variables;
        self.clear_index();
        self
    }

    /// Replaces the active-environment scope.
    #[must_use]
    pub fn with_environment_vars(mut self, variables: Vec<EnvironmentVariable>) -> Self {
        self.environment = variables;
        self.clear_index();
        self
    }

    /// Replaces the data scope (e.g. the current iteration row).
    #[must_use]
    pub fn with_data_vars(mut self, variables: Vec<EnvironmentVariable>) -> Self {
        self.data = variables;
        self.clear_index();
        self
    }

    /// Replaces the local scope, the narrowest and highest-priority one.
    #[must_use]
    pub fn with_local_vars(mut self, variables: Vec<EnvironmentVariable>) -> Self {
        self.local = variables;
        self.clear_index();
        self
    }

    /// Resolves a trimmed key from the narrowest enabled scope that defines it.
    pub fn resolve_variable(&self, key: &str) -> Result<String, VariableResolutionError> {
        let key = key.trim();

        self.resolve_plain(key)
            .ok_or_else(|| VariableResolutionError::UnresolvedVariables {
                keys: vec![key.to_owned()],
            })
    }

    /// The scopes narrowest first, each with the source a trace reports for it.
    fn layers(&self) -> [(&[EnvironmentVariable], VariableResolutionSource); 7] {
        [
            (&self.local, VariableResolutionSource::Runtime),
            (&self.data, VariableResolutionSource::Runtime),
            (&self.environment, VariableResolutionSource::Environment),
            (&self.collection, VariableResolutionSource::Collection),
            (&self.globals, VariableResolutionSource::Global),
            (
                &self.global_profile,
                VariableResolutionSource::GlobalProfile,
            ),
            (&self.app_globals, VariableResolutionSource::AppGlobal),
        ]
    }

    /// The app-global layers only (active profile overriding global vault), narrowest first.
    fn global_layers(&self) -> [(&[EnvironmentVariable], VariableResolutionSource); 2] {
        [
            (
                &self.global_profile,
                VariableResolutionSource::GlobalProfile,
            ),
            (&self.app_globals, VariableResolutionSource::AppGlobal),
        ]
    }

    fn clear_index(&mut self) {
        self.index.take();
        *self.lookup_count.get_mut() = 0;
    }

    fn lookup_index(&self) -> Option<&ScopeIndex> {
        if let Some(index) = self.index.get() {
            return Some(index);
        }
        if self
            .layers()
            .iter()
            .map(|(vars, _)| vars.len())
            .sum::<usize>()
            < 32
            || self.lookup_count.fetch_add(1, Ordering::Relaxed) == 0
        {
            return None;
        }
        Some(self.index.get_or_init(|| {
            let mut index = ScopeIndex::default();
            for (layer, (variables, _)) in self.layers().into_iter().enumerate() {
                for (row, variable) in variables.iter().enumerate().filter(|(_, v)| v.enabled) {
                    index
                        .plain
                        .entry(variable.key.clone())
                        .or_insert((layer, row));
                    if layer >= 5 {
                        index
                            .global
                            .entry(variable.key.clone())
                            .or_insert((layer, row));
                    }
                }
            }
            index
        }))
    }

    fn indexed_binding(
        &self,
        position: (usize, usize),
    ) -> (&EnvironmentVariable, VariableResolutionSource) {
        let (variables, source) = self.layers()[position.0];
        (&variables[position.1], source)
    }

    /// The narrowest enabled definition of `key` and its scope. The first enabled row decides,
    /// a secret without a value included ([`EnvironmentVariable::needs_value`]): it shadows the
    /// broader scopes instead of letting a same-named value from another layer through.
    ///
    /// Keys prefixed with `global.` resolve exclusively against `global_profile` -> `app_globals`.
    fn binding(&self, key: &str) -> Option<(&EnvironmentVariable, VariableResolutionSource)> {
        if let Some(global_key) = key.strip_prefix(GLOBAL_NAMESPACE_PREFIX) {
            if global_key.is_empty() {
                return None;
            }
            return self.global_binding(global_key);
        }
        if let Some(index) = self.lookup_index() {
            return index
                .plain
                .get(key)
                .map(|&position| self.indexed_binding(position));
        }
        self.layers().into_iter().find_map(|(variables, source)| {
            variables
                .iter()
                .find(|variable| variable.enabled && variable.key == key)
                .map(|variable| (variable, source))
        })
    }

    fn global_binding(
        &self,
        global_key: &str,
    ) -> Option<(&EnvironmentVariable, VariableResolutionSource)> {
        if let Some(index) = self.lookup_index() {
            return index
                .global
                .get(global_key)
                .map(|&position| self.indexed_binding(position));
        }
        self.global_layers()
            .into_iter()
            .find_map(|(variables, source)| {
                variables
                    .iter()
                    .find(|variable| variable.enabled && variable.key == global_key)
                    .map(|variable| (variable, source))
            })
    }

    fn resolve_plain_str(&self, key: &str) -> Option<&str> {
        self.binding(key.trim())
            .filter(|(variable, _)| !variable.needs_value())
            .and_then(|(variable, _)| variable.effective_value())
    }

    /// Returns the effective value of a variable: the narrowest enabled definition's value, or
    /// none when that definition needs a value (a cleared secret) or no scope defines the key.
    #[must_use]
    pub fn resolve_plain(&self, key: &str) -> Option<String> {
        self.resolve_plain_str(key).map(str::to_owned)
    }

    /// Resolves `key` the way [`resolve_template`] does, reporting which scope answered and
    /// whether the value is secret. A definition that needs a value reports its scope with no
    /// value, so a send that needs it fails as unresolved.
    #[must_use]
    pub fn resolve_trace(&self, key: &str) -> (Option<String>, VariableResolutionSource, bool) {
        let key = key.trim();
        if let Some(value) = dynamic_variable(key) {
            return (Some(value), VariableResolutionSource::BuiltIn, false);
        }
        match self.binding(key) {
            Some((variable, source)) => (
                variable
                    .effective_value()
                    .filter(|_| !variable.needs_value())
                    .map(str::to_owned),
                source,
                variable.is_secret,
            ),
            None => (None, VariableResolutionSource::Unresolved, false),
        }
    }

    /// Merged view of all scopes, narrowest definition winning; a key whose narrowest
    /// definition needs a value is left out (it does not resolve).
    #[must_use]
    pub fn merged_plain_variables(&self) -> BTreeMap<String, String> {
        let mut decided: BTreeMap<&str, Option<&str>> = BTreeMap::new();
        for (variables, _) in self.layers() {
            for variable in variables.iter().filter(|variable| variable.enabled) {
                decided.entry(variable.key.as_str()).or_insert_with(|| {
                    variable
                        .effective_value()
                        .filter(|_| !variable.needs_value())
                });
            }
        }
        decided
            .into_iter()
            .filter_map(|(key, value)| value.map(|value| (key.to_owned(), value.to_owned())))
            .collect()
    }

    /// Plaintext values of enabled secret variables, at least 4 bytes long, so
    /// callers can mask them wherever they would otherwise leave the app.
    #[must_use]
    pub fn secret_values(&self) -> Vec<String> {
        let mut values: Vec<String> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for variable in self
            .app_globals
            .iter()
            .chain(self.global_profile.iter())
            .chain(self.globals.iter())
            .chain(self.collection.iter())
            .chain(self.environment.iter())
            .chain(self.data.iter())
            .chain(self.local.iter())
        {
            let Some(value) = variable.effective_value() else {
                continue;
            };
            if variable.enabled && variable.is_secret && value.len() >= 4 && seen.insert(value) {
                values.push(value.to_owned());
            }
        }
        values
    }
}

/// Builds a [`VariableScopes`] carrying only the app-global layers (active profile overriding
/// global vault), used by AI providers and MCP servers.
#[must_use]
pub fn global_scopes(
    profile_vars: Vec<EnvironmentVariable>,
    app_globals: Vec<EnvironmentVariable>,
) -> VariableScopes {
    VariableScopes::new()
        .with_app_globals(app_globals)
        .with_global_profile_vars(profile_vars)
}

/// Extracts every distinct `KEY` referenced as `{{global.KEY}}` inside `input`, in first-seen
/// order. Bare `{{KEY}}` and `{{secret:...}}` tokens are ignored.
#[must_use]
pub fn extract_global_refs(input: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut cursor = 0;
    while let Some(start_offset) = input[cursor..].find("{{") {
        let start = cursor + start_offset;
        let token_start = start + 2;
        let Some(end_offset) = input[token_start..].find("}}") else {
            break;
        };
        let end = token_start + end_offset;
        let token = input[token_start..end].trim();
        if let Some(key) = token.strip_prefix(GLOBAL_NAMESPACE_PREFIX) {
            let key = key.trim();
            if !key.is_empty() && crate::validation::validate_variable_key(key).is_ok() {
                push_unique(&mut keys, key.to_owned());
            }
        }
        cursor = end + 2;
    }
    keys
}

/// Whether `input` contains at least one valid `{{global.KEY}}` reference.
#[must_use]
pub fn contains_global_ref(input: &str) -> bool {
    !extract_global_refs(input).is_empty()
}

/// If `input` (trimmed) is a single exact `{{global.KEY}}` token, returns `Some("KEY")`.
#[must_use]
pub fn is_single_global_ref(input: &str) -> Option<&str> {
    let trimmed = input.trim();
    let inner = trimmed.strip_prefix("{{")?.strip_suffix("}}")?.trim();
    if inner.contains("{{") || inner.contains("}}") {
        return None;
    }
    let key = inner.strip_prefix(GLOBAL_NAMESPACE_PREFIX)?.trim();
    if key.is_empty() || crate::validation::validate_variable_key(key).is_err() {
        return None;
    }
    Some(key)
}

/// Interpolates ONLY explicit `{{global.KEY}}` tokens against the app-global layers
/// (`global_profile` -> `app_globals`), leaving bare `{{KEY}}`, `{{secret:...}}`, and `{{$...}}`
/// untouched. Single-pass: substituted text is never re-scanned.
pub fn resolve_global_template(
    input: &str,
    scopes: &VariableScopes,
) -> Result<String, VariableResolutionError> {
    resolve_global_template_inner(input, scopes, true)
}

/// Lenient variant of [`resolve_global_template`] that leaves unresolved `{{global.KEY}}` tokens
/// untouched (used for previews and non-failing host probes).
#[must_use]
pub fn resolve_global_template_lenient(input: &str, scopes: &VariableScopes) -> String {
    resolve_global_template_inner(input, scopes, false).unwrap_or_else(|_| input.to_owned())
}

fn resolve_global_template_inner(
    input: &str,
    scopes: &VariableScopes,
    strict: bool,
) -> Result<String, VariableResolutionError> {
    if !input.contains("{{") {
        return Ok(input.to_owned());
    }
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0;
    let mut unresolved_keys = Vec::new();

    while let Some(start_offset) = input[cursor..].find("{{") {
        let start = cursor + start_offset;
        output.push_str(&input[cursor..start]);

        let token_start = start + 2;
        let Some(end_offset) = input[token_start..].find("}}") else {
            output.push_str(&input[start..]);
            cursor = input.len();
            break;
        };
        let end = token_start + end_offset;
        let token = input[token_start..end].trim();

        if let Some(key) = token.strip_prefix(GLOBAL_NAMESPACE_PREFIX) {
            let key = key.trim();
            if !key.is_empty() && crate::validation::validate_variable_key(key).is_ok() {
                if let Some(value) = scopes
                    .global_binding(key)
                    .filter(|(variable, _)| !variable.needs_value())
                    .and_then(|(variable, _)| variable.effective_value())
                {
                    output.push_str(value);
                } else if strict {
                    push_unique(
                        &mut unresolved_keys,
                        format!("{GLOBAL_NAMESPACE_PREFIX}{key}"),
                    );
                } else {
                    output.push_str(&input[start..end + 2]);
                }
            } else {
                output.push_str(&input[start..end + 2]);
            }
        } else {
            // Preserve all non-`global.` tokens verbatim.
            output.push_str(&input[start..end + 2]);
        }
        cursor = end + 2;
    }

    output.push_str(&input[cursor..]);
    if unresolved_keys.is_empty() {
        Ok(output)
    } else {
        Err(VariableResolutionError::UnresolvedVariables {
            keys: unresolved_keys,
        })
    }
}

/// Interpolates `{{key}}` tokens, failing on unresolved keys or secret values.
pub fn resolve_template(
    input: &str,
    scopes: &VariableScopes,
) -> Result<String, VariableResolutionError> {
    resolve_template_inner(input, scopes, true)
}

/// Resolves known variables and leaves unknown `{{tokens}}` untouched. Used by
/// `pm.variables.replaceIn`, which must never throw for a missing key.
#[must_use]
pub fn resolve_template_lenient(input: &str, scopes: &VariableScopes) -> String {
    resolve_template_inner(input, scopes, false).unwrap_or_else(|_| input.to_owned())
}

fn resolve_template_inner(
    input: &str,
    scopes: &VariableScopes,
    strict: bool,
) -> Result<String, VariableResolutionError> {
    if !input.contains("{{") {
        return Ok(input.to_owned());
    }
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0;
    let mut unresolved_keys = Vec::new();

    while let Some(start_offset) = input[cursor..].find("{{") {
        let start = cursor + start_offset;
        output.push_str(&input[cursor..start]);

        let token_start = start + 2;
        let Some(end_offset) = input[token_start..].find("}}") else {
            output.push_str(&input[start..]);
            cursor = input.len();
            break;
        };

        let end = token_start + end_offset;
        let key = input[token_start..end].trim();

        if let Some(value) = dynamic_variable(key) {
            output.push_str(&value);
        } else if let Some(value) = scopes.resolve_plain_str(key) {
            output.push_str(value);
        } else if strict {
            push_unique(&mut unresolved_keys, key.to_owned());
        } else {
            // Verbatim, spacing included, like the `global.` resolver.
            output.push_str(&input[start..end + 2]);
        }

        cursor = end + 2;
    }

    output.push_str(&input[cursor..]);

    if unresolved_keys.is_empty() {
        Ok(output)
    } else {
        Err(VariableResolutionError::UnresolvedVariables {
            keys: unresolved_keys,
        })
    }
}

fn push_unique(values: &mut Vec<String>, value: String) {
    if !values.iter().any(|existing| existing == &value) {
        values.push(value);
    }
}

// ---------------------------------------------------------------------------
// Dynamic variables (Postman `{{$name}}`)
// ---------------------------------------------------------------------------

static RANDOM_STATE: AtomicU64 = AtomicU64::new(0);

pub fn next_random() -> u64 {
    let initial_seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15)
        .max(1);
    let step = |seed: u64| {
        let mut next = if seed == 0 { initial_seed } else { seed };
        next ^= next << 13;
        next ^= next >> 7;
        next ^= next << 17;
        next
    };
    // One atomic step per call: concurrent callers never observe the same state, so ids built
    // from this generator cannot repeat across threads.
    let previous = RANDOM_STATE
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |seed| {
            Some(step(seed))
        })
        .unwrap_or_else(|seed| seed);
    step(previous)
}

fn random_index(len: usize) -> usize {
    if len == 0 {
        0
    } else {
        (next_random() % len as u64) as usize
    }
}

fn pick(values: &[&str]) -> String {
    values[random_index(values.len())].to_owned()
}

fn digits(count: usize) -> String {
    (0..count)
        .map(|_| char::from(b'0' + (next_random() % 10) as u8))
        .collect()
}

/// Every name [`dynamic_variable`] resolves, for the editor's `{{$` completion. The
/// `dynamic_names_match_the_resolver` test scans the resolver's own arms, so the two cannot drift.
const DYNAMIC_VARIABLE_NAMES: &[&str] = &[
    "$lcurly",
    "$guid",
    "$randomUUID",
    "$timestamp",
    "$isoTimestamp",
    "$randomInt",
    "$randomBoolean",
    "$randomAlphaNumeric",
    "$randomHexColor",
    "$randomColor",
    "$randomFirstName",
    "$randomLastName",
    "$randomFullName",
    "$randomEmail",
    "$randomUserName",
    "$randomPassword",
    "$randomPhoneNumber",
    "$randomCity",
    "$randomStreetName",
    "$randomStreetAddress",
    "$randomCountry",
    "$randomCountryCode",
    "$randomZipCode",
    "$randomUrl",
    "$randomDomainName",
    "$randomIP",
    "$randomMACAddress",
    "$randomSemver",
    "$randomPrice",
    "$randomCompanyName",
    "$randomJobTitle",
    "$randomWeekday",
    "$randomMonth",
    "$randomWords",
];

/// The `{{$name}}` variables the resolver generates.
#[must_use]
pub fn dynamic_variable_names() -> &'static [&'static str] {
    DYNAMIC_VARIABLE_NAMES
}

/// Built-in `{{$name}}` variables. `$lcurly` is the escape for a literal `{`: the resolver emits
/// its value without re-scanning it, so untrusted text (tool arguments) can be inserted into a
/// template with every `{` written as `{{$lcurly}}` and can then never open a token.
fn dynamic_variable(key: &str) -> Option<String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let value = match key {
        "$lcurly" => "{".to_owned(),
        "$guid" | "$randomUUID" => uuid_v4(),
        "$timestamp" => now.as_secs().to_string(),
        "$isoTimestamp" => iso_timestamp(now.as_millis() as u64),
        "$randomInt" => (next_random() % 1001).to_string(),
        "$randomBoolean" => next_random().is_multiple_of(2).to_string(),
        "$randomAlphaNumeric" => {
            const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
            char::from(CHARS[(next_random() % CHARS.len() as u64) as usize]).to_string()
        }
        "$randomHexColor" => format!("#{:06x}", next_random() & 0x00ff_ffff),
        "$randomColor" => pick(&[
            "red", "green", "blue", "yellow", "purple", "orange", "pink", "cyan", "black", "white",
            "gray",
        ]),
        "$randomFirstName" => pick(&[
            "Avery", "Jordan", "Riley", "Morgan", "Casey", "Quinn", "Taylor", "Jamie", "Alex",
            "Robin",
        ]),
        "$randomLastName" => pick(&[
            "Chen", "Patel", "Garcia", "Kim", "Nguyen", "Smith", "Brown", "Wilson", "Lee", "Martin",
        ]),
        "$randomFullName" => format!(
            "{} {}",
            pick(&[
                "Avery", "Jordan", "Riley", "Morgan", "Casey", "Quinn", "Taylor", "Jamie", "Alex",
                "Robin"
            ]),
            pick(&[
                "Chen", "Patel", "Garcia", "Kim", "Nguyen", "Smith", "Brown", "Wilson", "Lee",
                "Martin"
            ])
        ),
        "$randomEmail" => format!(
            "{}.{}@{}",
            pick(&["avery", "jordan", "riley", "morgan", "casey", "quinn"]),
            pick(&["chen", "patel", "garcia", "kim", "nguyen", "smith"]),
            pick(&["example.com", "example.net", "mail.test"])
        ),
        "$randomUserName" => format!(
            "{}{}",
            pick(&["avery", "jordan", "riley", "morgan", "casey", "quinn"]),
            digits(3)
        ),
        "$randomPassword" => format!(
            "{}{}{}",
            pick(&["aB", "xQ", "mZ", "kL"]),
            digits(6),
            pick(&["vR", "nY", "pT"])
        ),
        "$randomPhoneNumber" => format!("{}-{}-{}", digits(3), digits(3), digits(4)),
        "$randomCity" => pick(&[
            "Springfield",
            "Riverton",
            "Lakeview",
            "Fair Oaks",
            "Brookhaven",
            "Cedar Falls",
        ]),
        "$randomStreetName" => pick(&["Maple", "Oak", "Cedar", "Sunset", "Park", "Willow"]),
        "$randomStreetAddress" => {
            format!("{} {} Street", digits(3), pick(&["Maple", "Oak", "Cedar"]))
        }
        "$randomCountry" => pick(&[
            "United States",
            "Canada",
            "Germany",
            "Japan",
            "Australia",
            "Brazil",
            "India",
        ]),
        "$randomCountryCode" => pick(&["US", "CA", "DE", "JP", "AU", "BR", "IN"]),
        "$randomZipCode" => digits(5),
        "$randomUrl" => format!(
            "https://{}.example.com",
            pick(&["api", "app", "shop", "docs", "staging"])
        ),
        "$randomDomainName" => format!(
            "{}.{}",
            pick(&["alpha", "beta", "gamma", "delta"]),
            pick(&["com", "net", "org", "io"])
        ),
        "$randomIP" => format!(
            "{}.{}.{}.{}",
            next_random() % 256,
            next_random() % 256,
            next_random() % 256,
            next_random() % 256
        ),
        "$randomMACAddress" => (0..6)
            .map(|_| format!("{:02x}", next_random() % 256))
            .collect::<Vec<_>>()
            .join(":"),
        "$randomSemver" => format!(
            "{}.{}.{}",
            next_random() % 10,
            next_random() % 20,
            next_random() % 30
        ),
        "$randomPrice" => format!("{}.{}", next_random() % 1000, digits(2)),
        "$randomCompanyName" => format!(
            "{} {}",
            pick(&["Acme", "Globex", "Initech", "Umbrella", "Hooli", "Stark"]),
            pick(&["Labs", "Systems", "Group", "Works", "Industries"])
        ),
        "$randomJobTitle" => pick(&[
            "Software Engineer",
            "Product Manager",
            "Data Analyst",
            "QA Engineer",
            "Designer",
            "DevOps Engineer",
        ]),
        "$randomWeekday" => pick(&[
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
            "Sunday",
        ]),
        "$randomMonth" => pick(&[
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ]),
        "$randomWords" => format!(
            "{} {} {}",
            pick(&["alpha", "bravo", "charlie", "delta"]),
            pick(&["red", "green", "blue", "silver"]),
            pick(&["river", "stone", "field", "cloud"])
        ),
        _ => return None,
    };

    Some(value)
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ`, always 24 characters for years 0000-9999.
fn iso_timestamp(millis: u64) -> String {
    chrono::DateTime::from_timestamp_millis(i64::try_from(millis).unwrap_or(i64::MAX))
        .unwrap_or_default()
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_narrowest_scope_first() {
        let scopes = VariableScopes::new()
            .with_globals(vec![
                EnvironmentVariable::plain("baseUrl", "https://global").unwrap(),
            ])
            .with_collection_vars(vec![
                EnvironmentVariable::plain("baseUrl", "https://collection").unwrap(),
            ])
            .with_environment_vars(vec![
                EnvironmentVariable::plain("baseUrl", "https://environment").unwrap(),
            ])
            .with_data_vars(vec![
                EnvironmentVariable::plain("baseUrl", "https://data").unwrap(),
            ])
            .with_local_vars(vec![
                EnvironmentVariable::plain("baseUrl", "https://local").unwrap(),
            ]);

        assert_eq!(
            scopes.resolve_variable("baseUrl").unwrap(),
            "https://local".to_owned()
        );
    }

    #[test]
    fn indexed_scopes_preserve_shadowing_and_invalidate_after_changes() {
        let globals = (0..40)
            .map(|i| EnvironmentVariable::plain(format!("key{i}"), format!("v{i}")).unwrap())
            .chain([EnvironmentVariable::plain("token", "global").unwrap()])
            .collect();
        let cleared = EnvironmentVariable::masked("token", "").unwrap();
        let mut disabled = EnvironmentVariable::plain("key1", "disabled").unwrap();
        disabled.enabled = false;
        let scopes = VariableScopes::new()
            .with_globals(globals)
            .with_environment_vars(vec![cleared, disabled])
            .with_app_globals(vec![EnvironmentVariable::plain("key1", "app").unwrap()]);

        assert_eq!(scopes.resolve_plain("key1").as_deref(), Some("v1"));
        assert_eq!(scopes.resolve_plain("key2").as_deref(), Some("v2"));
        assert_eq!(scopes.resolve_plain("global.key1").as_deref(), Some("app"));
        assert_eq!(scopes.resolve_plain("token"), None);
        assert_eq!(scopes, scopes.clone());

        let scopes =
            scopes.with_environment_vars(vec![EnvironmentVariable::plain("key1", "new").unwrap()]);
        assert_eq!(scopes.resolve_plain("key1").as_deref(), Some("new"));
        assert_eq!(scopes.resolve_plain("token").as_deref(), Some("global"));
        assert_eq!(scopes.resolve_plain("global.key1").as_deref(), Some("app"));
    }

    #[test]
    fn resolves_plain_and_masked_environment_variables() {
        let scopes = VariableScopes::new().with_environment_vars(vec![
            EnvironmentVariable::plain("baseUrl", "https://api.example.com").unwrap(),
            EnvironmentVariable::plain("customerId", "cus_7781").unwrap(),
            EnvironmentVariable::masked("token", "local-secret").unwrap(),
        ]);

        let resolved =
            resolve_template("{{baseUrl}}/customers/{{customerId}}?t={{token}}", &scopes).unwrap();
        assert_eq!(
            resolved,
            "https://api.example.com/customers/cus_7781?t=local-secret"
        );
    }

    #[test]
    fn resolve_template_reports_all_unresolved_variables() {
        let scopes = VariableScopes::new();
        let error = resolve_template("{{baseUrl}}/{{missing}}", &scopes).unwrap_err();
        assert_eq!(
            error,
            VariableResolutionError::UnresolvedVariables {
                keys: vec!["baseUrl".to_owned(), "missing".to_owned()]
            }
        );
    }

    #[test]
    fn lenient_resolution_leaves_unknown_tokens() {
        let scopes = VariableScopes::new()
            .with_environment_vars(vec![EnvironmentVariable::plain("known", "yes").unwrap()]);
        assert_eq!(
            resolve_template_lenient("{{known}}/{{missing}}", &scopes),
            "yes/{{missing}}"
        );
    }

    #[test]
    fn resolution_is_single_pass_and_lcurly_escapes_a_brace() {
        let scopes = VariableScopes::new().with_environment_vars(vec![
            EnvironmentVariable::plain("outer", "{{inner}}").unwrap(),
            EnvironmentVariable::plain("inner", "SECRET").unwrap(),
        ]);

        // A substituted value is never scanned again for tokens.
        assert_eq!(resolve_template("{{outer}}", &scopes).unwrap(), "{{inner}}");
        // `{{$lcurly}}` emits one literal `{`, so escaped text cannot open a token.
        assert_eq!(
            resolve_template("{{$lcurly}}{{$lcurly}}inner}} {{inner}}", &scopes).unwrap(),
            "{{inner}} SECRET"
        );
    }

    #[test]
    fn dynamic_names_match_the_resolver() {
        let source = include_str!("variables.rs");
        let body = source
            .split("fn dynamic_variable(key: &str)")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .unwrap();
        let mut arms: Vec<&str> = body
            .match_indices("\"$")
            .filter_map(|(at, _)| {
                let rest = &body[at + 1..];
                let end = rest.find('"')?;
                let after = rest[end + 1..].trim_start();
                (after.starts_with("=>") || after.starts_with('|')).then_some(&rest[..end])
            })
            .collect();
        let mut listed = dynamic_variable_names().to_vec();
        arms.sort_unstable();
        listed.sort_unstable();
        assert_eq!(arms, listed);
    }

    #[test]
    fn iso_timestamp_is_fixed_width_utc_with_milliseconds() {
        for (millis, expected) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (5, "1970-01-01T00:00:00.005Z"),
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (1_709_251_199_999, "2024-02-29T23:59:59.999Z"),
            (4_102_444_800_000, "2100-01-01T00:00:00.000Z"),
        ] {
            assert_eq!(iso_timestamp(millis), expected);
        }
        let live = resolve_template("{{$isoTimestamp}}", &VariableScopes::new()).unwrap();
        let shape: String = live
            .chars()
            .map(|c| if c.is_ascii_digit() { 'd' } else { c })
            .collect();
        assert_eq!(shape, "dddd-dd-ddTdd:dd:dd.dddZ");
    }

    #[test]
    fn dynamic_variables_are_generated() {
        let scopes = VariableScopes::new();
        let guid = resolve_template("{{$guid}}", &scopes).unwrap();
        assert_eq!(guid.len(), 36);
        assert_eq!(
            guid.chars().filter(|character| *character == '-').count(),
            4
        );

        let timestamp: u64 = resolve_template("{{$timestamp}}", &scopes)
            .unwrap()
            .parse()
            .unwrap();
        assert!(timestamp > 1_600_000_000);
        assert!(
            resolve_template("{{$randomInt}}", &scopes)
                .unwrap()
                .parse::<u16>()
                .is_ok()
        );
    }

    #[test]
    fn a_secret_without_a_value_shadows_broader_scopes_and_does_not_resolve() {
        let mut cleared = EnvironmentVariable::masked("token", "").unwrap();
        let scopes = VariableScopes::new()
            .with_globals(vec![
                EnvironmentVariable::plain("token", "dev-token").unwrap(),
            ])
            .with_environment_vars(vec![cleared.clone()]);
        assert_eq!(scopes.resolve_plain("token"), None);
        assert_eq!(
            resolve_template("Bearer {{token}}", &scopes).unwrap_err(),
            VariableResolutionError::UnresolvedVariables {
                keys: vec!["token".to_owned()]
            }
        );
        assert_eq!(
            scopes.resolve_trace("token"),
            (None, VariableResolutionSource::Environment, true)
        );
        assert!(!scopes.merged_plain_variables().contains_key("token"));

        // A disabled cleared secret is not a definition: the broader value resolves.
        cleared.enabled = false;
        let scopes = scopes.with_environment_vars(vec![cleared]);
        assert_eq!(scopes.resolve_plain("token").as_deref(), Some("dev-token"));
    }

    #[test]
    fn merges_plain_variables_across_scopes() {
        let scopes = VariableScopes::new()
            .with_globals(vec![EnvironmentVariable::plain("a", "1").unwrap()])
            .with_environment_vars(vec![EnvironmentVariable::plain("b", "2").unwrap()]);
        let merged = scopes.merged_plain_variables();
        assert_eq!(merged.get("a").map(String::as_str), Some("1"));
        assert_eq!(merged.get("b").map(String::as_str), Some("2"));
    }

    #[test]
    fn resolves_seven_layers_explicit_global_namespace_and_local_override() {
        let mut local_overridden = EnvironmentVariable::plain("host", "shared.example").unwrap();
        local_overridden.local_value = Some("localhost:9000".to_owned());

        let scopes = VariableScopes::new()
            .with_app_globals(vec![
                EnvironmentVariable::plain("corp", "vault-corp").unwrap(),
                EnvironmentVariable::plain("shared", "from-vault").unwrap(),
                EnvironmentVariable::masked("secret_key", "vault-secret-1234").unwrap(),
            ])
            .with_global_profile_vars(vec![
                EnvironmentVariable::plain("corp", "office-corp").unwrap(),
            ])
            .with_globals(vec![EnvironmentVariable::plain("corp", "ws-corp").unwrap()])
            .with_environment_vars(vec![local_overridden]);

        // Bare lookup follows 7-layer priority: workspace global beats profile & vault.
        assert_eq!(scopes.resolve_plain("corp").as_deref(), Some("ws-corp"));
        assert_eq!(
            scopes.resolve_plain("shared").as_deref(),
            Some("from-vault")
        );
        assert_eq!(
            scopes.resolve_plain("host").as_deref(),
            Some("localhost:9000")
        );

        // Explicit `global.` skips workspace/env and reads Active Global Profile -> Global Vault.
        assert_eq!(
            scopes.resolve_trace("global.corp"),
            (
                Some("office-corp".to_owned()),
                VariableResolutionSource::GlobalProfile,
                false
            )
        );
        assert_eq!(
            scopes.resolve_trace("global.shared"),
            (
                Some("from-vault".to_owned()),
                VariableResolutionSource::AppGlobal,
                false
            )
        );
        assert_eq!(
            resolve_template("{{corp}} / {{global.corp}} / {{host}}", &scopes).unwrap(),
            "ws-corp / office-corp / localhost:9000"
        );

        // `resolve_global_template` ONLY touches `{{global.KEY}}` and leaves bare/secret tokens intact.
        assert_eq!(
            resolve_global_template(
                "Bearer {{global.secret_key}} {{corp}} {{secret:mcp.s.k}}",
                &scopes
            )
            .unwrap(),
            "Bearer vault-secret-1234 {{corp}} {{secret:mcp.s.k}}"
        );
        assert_eq!(
            extract_global_refs(
                "a={{global.corp}} b={{global.secret_key}} c={{bare}} d={{global.corp}}"
            ),
            vec!["corp".to_owned(), "secret_key".to_owned()]
        );
        assert_eq!(
            is_single_global_ref("  {{global.secret_key}} "),
            Some("secret_key")
        );
        assert_eq!(is_single_global_ref("Bearer {{global.secret_key}}"), None);

        // Empty secret in global profile shadows global vault (never falls through).
        let shadowed = scopes
            .with_global_profile_vars(vec![EnvironmentVariable::masked("secret_key", "").unwrap()]);
        assert!(resolve_global_template("{{global.secret_key}}", &shadowed).is_err());
    }
}
