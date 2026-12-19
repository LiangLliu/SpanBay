//! Re-importing a collection into the one it came from without changing ids.
//!
//! Pair the imported tree with the stored collection of the same name
//! and compute what to save, so flow steps, history rows and open tabs that name a request keep
//! working. Folders pair by their path of names; requests by method and URL path (in the same
//! folder first, then anywhere), and failing that by name in the same folder. Nothing here
//! touches the store.
//!
//! [`MergeMode::Update`] lets the file own only what a re-import should refresh: names, method,
//! URL, body, description, placement; parameters and headers by key (a blank value in the file
//! keeps the stored value, rows the file lacks are kept). What the user added stays: assertions,
//! scripts, network options and saved examples unless the file carries its own, auth unless the
//! file names a different kind, AI mode, and every stored item the file no longer has.
//! [`MergeMode::Replace`] makes the file the whole truth, but paired items keep their ids and
//! stored items the file lacks are removed; a secret variable the file leaves blank keeps its
//! stored value.

use std::collections::{HashMap, HashSet, VecDeque};
use std::mem::discriminant;

use spanbay_base::id::prefixed_uuid;
use spanbay_model::models::{AuthConfig, HttpMethod, KeyValue, NetworkOptions};
use spanbay_model::{Collection, EnvironmentVariable, Folder, FolderId, Request, RequestId};

/// How a re-import treats the stored collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeMode {
    Update,
    Replace,
}

/// What to write for a re-import into an existing collection.
#[derive(Debug)]
pub struct MergePlan {
    /// The stored collection's id with the merged fields.
    pub collection: Collection,
    /// Every folder to save: paired, new and (update) kept ones.
    pub folders: Vec<Folder>,
    /// The requests to save: paired and new ones.
    pub requests: Vec<Request>,
    /// Folders and requests the import created (an undo deletes them).
    pub added_folders: Vec<FolderId>,
    pub added_requests: Vec<RequestId>,
    /// Stored folders and requests the file no longer has (replace only; deleted after the save).
    pub removed_folders: Vec<FolderId>,
    pub removed_requests: Vec<RequestId>,
    /// Requests of the file paired with a stored request (their ids were kept).
    pub matched: usize,
    /// Stored requests the file lacks that an update leaves as they are.
    pub kept_requests: usize,
}

/// Each folder's path of lower-cased, trimmed names from the collection root.
fn folder_paths(folders: &[Folder]) -> HashMap<FolderId, Vec<String>> {
    let by_id: HashMap<&FolderId, &Folder> = folders.iter().map(|f| (&f.id, f)).collect();
    let mut paths = HashMap::new();
    for folder in folders {
        let mut path = Vec::new();
        let mut seen = HashSet::new();
        let mut current = Some(folder);
        while let Some(node) = current {
            if !seen.insert(&node.id) {
                break;
            }
            path.push(node.name.trim().to_lowercase());
            current = node
                .parent_folder_id
                .as_ref()
                .and_then(|parent| by_id.get(parent).copied());
        }
        path.reverse();
        paths.insert(folder.id.clone(), path);
    }
    paths
}

/// What a request is paired by.
struct RequestKey {
    method: HttpMethod,
    url: String,
    folder: Vec<String>,
    name: String,
}

/// The URL a request is paired by: no query, no fragment, no trailing slash.
fn url_key(url: &str) -> String {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    url[..end].trim().trim_end_matches('/').to_owned()
}

/// Imported rows with stored values filled in where the file leaves them blank, then the stored
/// rows whose key the file lacks. Header keys compare case-insensitively.
fn merge_rows(
    imported: Vec<KeyValue>,
    stored: &[KeyValue],
    case_insensitive: bool,
) -> Vec<KeyValue> {
    let same = |left: &str, right: &str| {
        if case_insensitive {
            left.trim().eq_ignore_ascii_case(right.trim())
        } else {
            left.trim() == right.trim()
        }
    };
    let mut merged: Vec<KeyValue> = imported
        .into_iter()
        .map(|mut row| {
            if row.value.is_empty()
                && let Some(old) = stored.iter().find(|old| same(&old.key, &row.key))
            {
                row.value.clone_from(&old.value);
                row.enabled = old.enabled;
            }
            row
        })
        .collect();
    for old in stored {
        if !merged.iter().any(|row| same(&row.key, &old.key)) {
            merged.push(old.clone());
        }
    }
    merged
}

/// The file's auth unless it inherits or names the same kind as the stored one, whose secrets
/// the user may have filled in.
fn merge_auth(imported: AuthConfig, stored: &AuthConfig) -> AuthConfig {
    if matches!(imported, AuthConfig::Inherit) || discriminant(&imported) == discriminant(stored) {
        stored.clone()
    } else {
        imported
    }
}

fn keep_if_blank(imported: String, stored: &str) -> String {
    if imported.trim().is_empty() {
        stored.to_owned()
    } else {
        imported
    }
}

/// Variables of a re-imported collection or environment: update keeps stored values the file
/// leaves blank and stored rows it lacks; replace takes the file's rows, keeping only a blank
/// secret's stored value. Both preserve `local_value` and a stored note when the file's is blank.
#[must_use]
pub fn merge_variables(
    imported: Vec<EnvironmentVariable>,
    stored: &[EnvironmentVariable],
    mode: MergeMode,
) -> Vec<EnvironmentVariable> {
    let mut merged: Vec<EnvironmentVariable> = imported
        .into_iter()
        .map(|mut variable| {
            if let Some(old) = stored.iter().find(|old| old.key == variable.key) {
                variable.id.clone_from(&old.id);
                if !variable.is_secret {
                    variable.local_value.clone_from(&old.local_value);
                }
                if variable.note.trim().is_empty() {
                    variable.note.clone_from(&old.note);
                }
                let blank = variable.value.as_deref().is_none_or(str::is_empty);
                if blank && (mode == MergeMode::Update || (variable.is_secret && old.is_secret)) {
                    variable.value.clone_from(&old.value);
                    variable.is_secret = old.is_secret;
                }
            }
            variable
        })
        .collect();
    if mode == MergeMode::Update {
        for old in stored {
            if !merged.iter().any(|variable| variable.key == old.key) {
                merged.push(old.clone());
            }
        }
    }
    merged
}

/// Pairs `imported` with the stored collection (`stored`, its folders and requests) and computes
/// the save. `imported` folders and requests may carry any ids; the plan's are stored or fresh.
pub fn plan_merge(
    stored: (&Collection, &[Folder], &[Request]),
    imported: (Collection, Vec<Folder>, Vec<Request>),
    mode: MergeMode,
) -> MergePlan {
    let (stored_collection, stored_folders, stored_requests) = stored;
    let (mut collection, imported_folders, imported_requests) = imported;
    let collection_id = stored_collection.id.clone();

    // Folders by path.
    let stored_paths = folder_paths(stored_folders);
    let imported_paths = folder_paths(&imported_folders);
    let mut stored_by_path: HashMap<&Vec<String>, VecDeque<&Folder>> = HashMap::new();
    for folder in stored_folders {
        if let Some(path) = stored_paths.get(&folder.id) {
            stored_by_path.entry(path).or_default().push_back(folder);
        }
    }
    let stored_folder_by_id: HashMap<&FolderId, &Folder> =
        stored_folders.iter().map(|f| (&f.id, f)).collect();
    let mut folder_map: HashMap<FolderId, FolderId> = HashMap::new();
    let mut paired_folders: HashSet<FolderId> = HashSet::new();
    let mut added_folders = Vec::new();
    for folder in &imported_folders {
        let stored = imported_paths
            .get(&folder.id)
            .and_then(|path| stored_by_path.get_mut(path))
            .and_then(VecDeque::pop_front);
        let id = match stored {
            Some(stored) => {
                paired_folders.insert(stored.id.clone());
                stored.id.clone()
            }
            None => {
                let fresh =
                    FolderId::new(prefixed_uuid("fold")).unwrap_or_else(|_| folder.id.clone());
                added_folders.push(fresh.clone());
                fresh
            }
        };
        folder_map.insert(folder.id.clone(), id);
    }
    let mut folders = Vec::new();
    for mut folder in imported_folders {
        let Some(id) = folder_map.get(&folder.id).cloned() else {
            continue;
        };
        folder.parent_folder_id = folder
            .parent_folder_id
            .as_ref()
            .and_then(|parent| folder_map.get(parent).cloned());
        folder.collection_id = collection_id.clone();
        if mode == MergeMode::Update
            && let Some(&old) = stored_folder_by_id.get(&id)
        {
            folder.description = keep_if_blank(folder.description, &old.description);
            folder.auth = merge_auth(folder.auth, &old.auth);
            folder.pre_request_script =
                keep_if_blank(folder.pre_request_script, &old.pre_request_script);
            folder.test_script = keep_if_blank(folder.test_script, &old.test_script);
        }
        folder.id = id;
        folders.push(folder);
    }
    let mut removed_folders = Vec::new();
    for old in stored_folders
        .iter()
        .filter(|old| !paired_folders.contains(&old.id))
    {
        match mode {
            MergeMode::Update => folders.push(old.clone()),
            MergeMode::Replace => removed_folders.push(old.id.clone()),
        }
    }

    // Requests: method + URL in the same folder, method + URL anywhere, then name in the folder.
    let key = |request: &Request, paths: &HashMap<FolderId, Vec<String>>| RequestKey {
        method: request.method,
        url: url_key(&request.url),
        folder: request
            .folder_id
            .as_ref()
            .and_then(|id| paths.get(id))
            .cloned()
            .unwrap_or_default(),
        name: request.name.trim().to_lowercase(),
    };
    let new_keys: Vec<RequestKey> = imported_requests
        .iter()
        .map(|request| key(request, &imported_paths))
        .collect();
    let old_keys: Vec<RequestKey> = stored_requests
        .iter()
        .map(|request| key(request, &stored_paths))
        .collect();
    let mut paired_requests = vec![false; stored_requests.len()];
    let mut pairs: Vec<Option<usize>> = vec![None; imported_requests.len()];

    // Pass 1: exact (method, url, folder)
    {
        let mut index_map: HashMap<(&str, &str, &[String]), VecDeque<usize>> =
            HashMap::with_capacity(old_keys.len());
        for (idx, old) in old_keys.iter().enumerate() {
            index_map
                .entry((old.method.as_str(), old.url.as_str(), old.folder.as_slice()))
                .or_default()
                .push_back(idx);
        }
        for (index, new) in new_keys.iter().enumerate() {
            if let Some(queue) =
                index_map.get_mut(&(new.method.as_str(), new.url.as_str(), new.folder.as_slice()))
                && let Some(found) = queue.pop_front()
            {
                paired_requests[found] = true;
                pairs[index] = Some(found);
            }
        }
    }

    // Pass 2: (method, url) anywhere
    {
        let mut index_map: HashMap<(&str, &str), VecDeque<usize>> =
            HashMap::with_capacity(old_keys.len());
        for (idx, old) in old_keys.iter().enumerate() {
            if !paired_requests[idx] {
                index_map
                    .entry((old.method.as_str(), old.url.as_str()))
                    .or_default()
                    .push_back(idx);
            }
        }
        for (index, new) in new_keys.iter().enumerate() {
            if pairs[index].is_some() {
                continue;
            }
            if let Some(queue) = index_map.get_mut(&(new.method.as_str(), new.url.as_str()))
                && let Some(found) = queue.pop_front()
            {
                paired_requests[found] = true;
                pairs[index] = Some(found);
            }
        }
    }

    // Pass 3: (name, folder)
    {
        let mut index_map: HashMap<(&str, &[String]), VecDeque<usize>> =
            HashMap::with_capacity(old_keys.len());
        for (idx, old) in old_keys.iter().enumerate() {
            if !paired_requests[idx] {
                index_map
                    .entry((old.name.as_str(), old.folder.as_slice()))
                    .or_default()
                    .push_back(idx);
            }
        }
        for (index, new) in new_keys.iter().enumerate() {
            if pairs[index].is_some() {
                continue;
            }
            if let Some(queue) = index_map.get_mut(&(new.name.as_str(), new.folder.as_slice()))
                && let Some(found) = queue.pop_front()
            {
                paired_requests[found] = true;
                pairs[index] = Some(found);
            }
        }
    }

    let mut requests = Vec::new();
    let mut added_requests = Vec::new();
    let mut matched = 0;
    for (mut request, old) in imported_requests.into_iter().zip(
        pairs
            .into_iter()
            .map(|found| found.map(|at| &stored_requests[at])),
    ) {
        request.folder_id = request
            .folder_id
            .as_ref()
            .and_then(|folder| folder_map.get(folder).cloned());
        request.collection_id = Some(collection_id.clone());
        match old {
            Some(old) => {
                matched += 1;
                request.id = old.id.clone();
                request.workspace_id = old.workspace_id.clone();
                if mode == MergeMode::Update {
                    request.query_params =
                        merge_rows(request.query_params, &old.query_params, false);
                    request.headers = merge_rows(request.headers, &old.headers, true);
                    request.path_variables =
                        merge_rows(request.path_variables, &old.path_variables, false);
                    request.auth = merge_auth(request.auth, &old.auth);
                    if request.assertions.is_empty() {
                        request.assertions.clone_from(&old.assertions);
                    }
                    request.pre_request_script =
                        keep_if_blank(request.pre_request_script, &old.pre_request_script);
                    request.test_script = keep_if_blank(request.test_script, &old.test_script);
                    if request.network_options == NetworkOptions::default() {
                        request.network_options = old.network_options.clone();
                    }
                    if request.examples.is_empty() {
                        request.examples.clone_from(&old.examples);
                    }
                    request.mode = old.mode;
                    request.ai.clone_from(&old.ai);
                }
            }
            None => {
                if let Ok(fresh) = RequestId::new(prefixed_uuid("req")) {
                    request.id = fresh;
                }
                added_requests.push(request.id.clone());
            }
        }
        requests.push(request);
    }
    let unpaired = paired_requests.iter().filter(|paired| !**paired).count();
    let kept_requests = if mode == MergeMode::Update {
        unpaired
    } else {
        0
    };
    let removed_requests = match mode {
        MergeMode::Update => Vec::new(),
        MergeMode::Replace => stored_requests
            .iter()
            .zip(&paired_requests)
            .filter(|(_, paired)| !**paired)
            .map(|(old, _)| old.id.clone())
            .collect(),
    };

    // The collection keeps its id and stored name (the names match, ignoring case).
    collection.id = collection_id;
    collection.workspace_id = stored_collection.workspace_id.clone();
    collection.name.clone_from(&stored_collection.name);
    collection.position = stored_collection.position;
    collection.variables = merge_variables(
        std::mem::take(&mut collection.variables),
        &stored_collection.variables,
        mode,
    );
    if mode == MergeMode::Update {
        collection.description =
            keep_if_blank(collection.description, &stored_collection.description);
        collection.auth = merge_auth(collection.auth, &stored_collection.auth);
        collection.pre_request_script = keep_if_blank(
            collection.pre_request_script,
            &stored_collection.pre_request_script,
        );
        collection.test_script =
            keep_if_blank(collection.test_script, &stored_collection.test_script);
    }

    MergePlan {
        collection,
        folders,
        requests,
        added_folders,
        added_requests,
        removed_folders,
        removed_requests,
        matched,
        kept_requests,
    }
}

/// How many requests of `imported` would pair with a stored one (the preview's count).
pub fn count_matches(
    stored: (&Collection, &[Folder], &[Request]),
    imported: (Collection, Vec<Folder>, Vec<Request>),
) -> (usize, Vec<RequestId>) {
    let plan = plan_merge(stored, imported, MergeMode::Replace);
    (plan.matched, plan.removed_requests)
}

#[cfg(test)]
mod tests {
    use super::*;
    use spanbay_model::{CollectionId, HttpMethod};

    fn mk_req(
        id: &str,
        col: &CollectionId,
        folder: Option<&FolderId>,
        name: &str,
        method: HttpMethod,
        url: &str,
    ) -> Request {
        let mut r = Request::new(id, "ws_m", name, url).unwrap();
        r.collection_id = Some(col.clone());
        r.folder_id = folder.cloned();
        r.method = method;
        r
    }

    #[test]
    fn three_pass_request_pairing_preserves_fifo_duplicates_and_fallbacks() {
        let col_old = Collection::new("col_old", "ws_m", "API").unwrap();
        let col_new = Collection::new("col_new", "ws_m", "API").unwrap();
        let fld_a_old = Folder::new("fld_a_old", col_old.id.as_str(), "Users").unwrap();
        let fld_b_old = Folder::new("fld_b_old", col_old.id.as_str(), "Admin").unwrap();
        let fld_a_new = Folder::new("fld_a_new", col_new.id.as_str(), "Users").unwrap();
        let fld_b_new = Folder::new("fld_b_new", col_new.id.as_str(), "Admin").unwrap();

        let stored_reqs = vec![
            // Two duplicate (GET, /users) in Users folder -> FIFO order must hold.
            mk_req(
                "r_dup_1",
                &col_old.id,
                Some(&fld_a_old.id),
                "List A",
                HttpMethod::Get,
                "https://x.test/users",
            ),
            mk_req(
                "r_dup_2",
                &col_old.id,
                Some(&fld_a_old.id),
                "List B",
                HttpMethod::Get,
                "https://x.test/users",
            ),
            // Pass 2 candidate: same (POST, /login) moved from Users -> Admin.
            mk_req(
                "r_moved",
                &col_old.id,
                Some(&fld_a_old.id),
                "Old Login",
                HttpMethod::Post,
                "https://x.test/login",
            ),
            // Pass 3 candidate: same (name, folder) with changed URL and method.
            mk_req(
                "r_url_changed",
                &col_old.id,
                Some(&fld_b_old.id),
                "Audit",
                HttpMethod::Get,
                "https://x.test/v1/audit",
            ),
            // Unpaired old request.
            mk_req(
                "r_legacy",
                &col_old.id,
                None,
                "Legacy",
                HttpMethod::Delete,
                "https://x.test/legacy",
            ),
        ];
        let imported_reqs = vec![
            mk_req(
                "n1",
                &col_new.id,
                Some(&fld_a_new.id),
                "List 1",
                HttpMethod::Get,
                "https://x.test/users",
            ),
            mk_req(
                "n2",
                &col_new.id,
                Some(&fld_a_new.id),
                "List 2",
                HttpMethod::Get,
                "https://x.test/users",
            ),
            mk_req(
                "n3",
                &col_new.id,
                Some(&fld_b_new.id),
                "Login",
                HttpMethod::Post,
                "https://x.test/login",
            ),
            mk_req(
                "n4",
                &col_new.id,
                Some(&fld_b_new.id),
                "Audit",
                HttpMethod::Post,
                "https://x.test/v2/audit",
            ),
            mk_req(
                "n5",
                &col_new.id,
                None,
                "Brand New",
                HttpMethod::Get,
                "https://x.test/new",
            ),
        ];

        let plan = plan_merge(
            (
                &col_old,
                &[fld_a_old.clone(), fld_b_old.clone()],
                &stored_reqs,
            ),
            (
                col_new.clone(),
                vec![fld_a_new.clone(), fld_b_new.clone()],
                imported_reqs.clone(),
            ),
            MergeMode::Update,
        );
        assert_eq!(plan.matched, 4);
        assert_eq!(plan.kept_requests, 1);
        assert_eq!(plan.added_requests.len(), 1);
        assert_eq!(plan.requests[0].id.as_str(), "r_dup_1");
        assert_eq!(plan.requests[1].id.as_str(), "r_dup_2");
        assert_eq!(plan.requests[2].id.as_str(), "r_moved");
        assert_eq!(plan.requests[3].id.as_str(), "r_url_changed");
        assert_ne!(plan.requests[4].id.as_str(), "r_legacy");

        let replace_plan = plan_merge(
            (&col_old, &[fld_a_old, fld_b_old], &stored_reqs),
            (col_new, vec![fld_a_new, fld_b_new], imported_reqs),
            MergeMode::Replace,
        );
        assert_eq!(replace_plan.matched, 4);
        assert_eq!(replace_plan.kept_requests, 0);
        assert_eq!(
            replace_plan
                .removed_requests
                .iter()
                .map(|id| id.as_str())
                .collect::<Vec<_>>(),
            vec!["r_legacy"]
        );
    }
}
