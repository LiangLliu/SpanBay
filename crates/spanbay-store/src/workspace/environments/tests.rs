//! Storage tests for environments, collection variables, and global variables.

use crate::StorageError;
use rusqlite::Connection;
use spanbay_model::{
    Collection, Environment, EnvironmentId, EnvironmentVariable, Workspace, WorkspaceId,
};

use crate::Db;
use crate::{workspace, write};

fn secret_refs(store: &Connection) -> Vec<String> {
    let mut statement = store
        .prepare("SELECT secret_ref FROM secrets ORDER BY secret_ref")
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn raw_values(store: &Connection, table: &str) -> Vec<String> {
    let mut statement = store
        .prepare(&format!("SELECT value FROM {table} ORDER BY key"))
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn a_secret_variable_cannot_take_the_proxy_password_ref() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let ws = Workspace::new("ws", "W").unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &ws)).unwrap();
    let mut env = environment_with("env_a", &ws, &[("token", "tok-1", true)]);
    env.proxy_url = "http://u:proxy-pass-1@proxy.test:8080".into();
    write(&store, |tx| workspace::save_environment(tx, &env)).unwrap();

    let mut reserved = env.clone();
    reserved.variables[0] = EnvironmentVariable::masked("proxy_password", "tok-1").unwrap();
    assert!(matches!(
        write(&store, |tx| workspace::save_environment(tx, &reserved)),
        Err(StorageError::Validation(_))
    ));

    // A secret variable saved under that name before it was reserved: renaming it must not
    // delete the proxy password written in the same save.
    store
        .execute_batch(
            "UPDATE environment_variables SET key = 'proxy_password' WHERE environment_id = 'env_a';
             UPDATE secrets SET value_text = 'tok-1' WHERE secret_ref = 'env.env_a.proxy_password';",
        )
        .unwrap();
    env.proxy_url = "http://u:proxy-pass-2@proxy.test:8080".into();
    write(&store, |tx| workspace::save_environment(tx, &env)).unwrap();
    let loaded = workspace::get_environment(&store, &ws.id, &env.id)
        .unwrap()
        .unwrap();
    assert_eq!(loaded.proxy_url, "http://u:proxy-pass-2@proxy.test:8080");
    assert_eq!(loaded.variables[0].value.as_deref(), Some("tok-1"));
}

#[test]
fn a_masked_proxy_url_keeps_its_password_past_a_legacy_proxy_password_variable() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let ws = Workspace::new("ws", "W").unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &ws)).unwrap();
    let mut env = environment_with("env_a", &ws, &[("token", "tok-1", true)]);
    env.proxy_url = "http://u:proxy-pass-1@proxy.test:8080".into();
    write(&store, |tx| workspace::save_environment(tx, &env)).unwrap();
    // Old data: the secret variable took the proxy password's name, and so its ref.
    store
        .execute_batch(
            "UPDATE environment_variables SET key = 'proxy_password' WHERE environment_id = 'env_a';",
        )
        .unwrap();

    // The editor saves the URL as it shows it: masked.
    env.proxy_url = format!("http://u:{}@proxy.test:8080", spanbay_base::proxy_url::MASK);
    write(&store, |tx| workspace::save_environment(tx, &env)).unwrap();
    let loaded = workspace::get_environment(&store, &ws.id, &env.id)
        .unwrap()
        .unwrap();
    assert_eq!(loaded.proxy_url, "http://u:proxy-pass-1@proxy.test:8080");
}

fn environment_with(
    id: &str,
    workspace: &Workspace,
    variables: &[(&str, &str, bool)],
) -> Environment {
    let mut environment = Environment::new(id, workspace.id.as_str(), id).unwrap();
    for (key, value, secret) in variables {
        environment.variables.push(if *secret {
            EnvironmentVariable::masked(key, *value).unwrap()
        } else {
            EnvironmentVariable::plain(key, *value).unwrap()
        });
    }
    environment
}

#[test]
fn environments_globals_and_collection_secrets_round_trip_and_clean_up() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let ws = Workspace::new("ws", "W").unwrap();
    let other_ws = Workspace::new("ws_other", "Other").unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &ws)).unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &other_ws)).unwrap();

    let mut env = environment_with(
        "env_a",
        &ws,
        &[
            ("token", "tok-secret-1", true),
            ("host", "h", false),
            ("none", "", true),
        ],
    );
    env.confirm_before_send = true;
    env.confirm_safe_methods = true;
    env.variables[0].note = "Sent as Billing-Version".into();
    write(&store, |tx| workspace::save_environment(tx, &env)).unwrap();

    let mut globals = vec![
        EnvironmentVariable::masked("api", "glob-secret-1").unwrap(),
        EnvironmentVariable::plain("region", "eu").unwrap(),
    ];
    globals[1].note = "every environment".into();
    write(&store, |tx| {
        workspace::save_global_variables(tx, "ws", &globals)
    })
    .unwrap();

    let mut col = Collection::new("col_a", "ws", "Col").unwrap();
    col.variables = vec![
        EnvironmentVariable::masked("col_tok", "col-secret-1").unwrap(),
        EnvironmentVariable::plain("host", "h").unwrap(),
    ];
    write(&store, |tx| workspace::save_collection(tx, &col)).unwrap();

    assert_eq!(
        secret_refs(&store),
        vec![
            "collection.col_a.col_tok",
            "env.env_a.token",
            "global.ws.api"
        ]
    );
    assert_eq!(
        raw_values(&store, "environment_variables"),
        vec!["h", "", ""]
    );
    assert_eq!(raw_values(&store, "global_variables"), vec!["", "eu"]);
    assert_eq!(
        workspace::get_environment(&store, &ws.id, &env.id).unwrap(),
        Some(env.clone())
    );
    assert_eq!(
        workspace::list_global_variables(&store, "ws").unwrap(),
        globals
    );
    assert_eq!(
        workspace::get_collection(&store, &ws.id, &col.id).unwrap(),
        Some(col.clone())
    );
    let stored_collection: String = store
        .query_row(
            "SELECT variables_json FROM collections WHERE id = 'col_a'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!stored_collection.contains("col-secret-1"));
    env.confirm_before_send = false;
    write(&store, |tx| workspace::save_environment(tx, &env)).unwrap();
    let updated = workspace::get_environment(&store, &ws.id, &env.id)
        .unwrap()
        .unwrap();
    assert!(!updated.confirm_before_send && updated.confirm_safe_methods);
    assert_eq!(
        super::stored_environment_variable_value(&store, &ws.id, "env_a", "token")
            .unwrap()
            .as_deref(),
        Some("tok-secret-1")
    );

    // Replacing variables drops removed secrets
    let replaced_env = environment_with("env_a", &ws, &[("token", "tok-secret-2", true)]);
    write(&store, |tx| workspace::save_environment(tx, &replaced_env)).unwrap();
    write(&store, |tx| workspace::save_global_variables(tx, "ws", &[])).unwrap();
    col.variables.clear();
    write(&store, |tx| workspace::save_collection(tx, &col)).unwrap();
    assert_eq!(secret_refs(&store), vec!["env.env_a.token"]);

    // Cross-workspace isolation and uniqueness
    assert!(matches!(
        write(&store, |tx| workspace::save_environment(
            tx,
            &Environment::new("env_a", "ws_other", "Stolen").unwrap()
        )),
        Err(StorageError::ItemWorkspaceMismatch { .. })
    ));
    assert_eq!(
        workspace::get_environment(&store, &other_ws.id, &env.id).unwrap(),
        None
    );
    assert_eq!(
        super::stored_environment_variable_value(&store, &other_ws.id, "env_a", "token").unwrap(),
        None
    );
    assert!(
        !write(&store, |tx| workspace::delete_environment(
            tx,
            &other_ws.id,
            &env.id
        ))
        .unwrap()
    );

    assert!(matches!(
        write(&store, |tx| workspace::save_environment(
            tx,
            &Environment::new("env_dup", "ws", "ENV_A").unwrap()
        )),
        Err(StorageError::Sqlite(_))
    ));
    assert!(!workspace::environment_name_taken(&store, &ws.id, "ENV_A", &env.id).unwrap());
    assert!(
        workspace::environment_name_taken(
            &store,
            &ws.id,
            "ENV_A",
            &EnvironmentId::new("env_x").unwrap()
        )
        .unwrap()
    );

    // Deleting environment or workspace removes secrets
    assert!(
        write(&store, |tx| workspace::delete_environment(
            tx, &ws.id, &env.id
        ))
        .unwrap()
    );
    assert!(secret_refs(&store).is_empty());
    let mut kept = environment_with("env_keep", &other_ws, &[("k", "keep-secret", true)]);
    kept.name = "env_a".to_owned();
    write(&store, |tx| workspace::save_environment(tx, &kept)).unwrap();

    write(&store, |tx| {
        workspace::save_environment(tx, &environment_with("env_b", &ws, &[("k", "sec", true)]))
    })
    .unwrap();
    write(&store, |tx| {
        workspace::save_global_variables(
            tx,
            "ws",
            &[EnvironmentVariable::masked("g", "sec").unwrap()],
        )
    })
    .unwrap();
    assert!(
        write(&store, |tx| workspace::delete_workspace(
            tx,
            &WorkspaceId::new("ws").unwrap()
        ))
        .unwrap()
    );
    assert_eq!(secret_refs(&store), vec!["env.env_keep.k"]);
}

#[test]
fn script_state_rolls_back_all_scopes_when_global_insert_fails() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let workspace = Workspace::new("ws_scripts", "Scripts").unwrap();
    let mut collection =
        Collection::new("col_scripts", workspace.id.as_str(), "Collection").unwrap();
    let mut environment =
        Environment::new("env_scripts", workspace.id.as_str(), "Environment").unwrap();
    let original = vec![EnvironmentVariable::plain("key", "before").unwrap()];
    collection.variables = original.clone();
    environment.variables = original.clone();
    write(&store, |tx| workspace::save_workspace(tx, &workspace)).unwrap();
    write(&store, |tx| workspace::save_collection(tx, &collection)).unwrap();
    write(&store, |tx| workspace::save_environment(tx, &environment)).unwrap();
    write(&store, |tx| {
        workspace::save_global_variables(tx, workspace.id.as_str(), &original)
    })
    .unwrap();
    store
        .execute_batch(
            "CREATE TRIGGER fail_script_global BEFORE INSERT ON global_variables
             WHEN NEW.key = 'fail' BEGIN SELECT RAISE(ABORT, 'script global failure'); END;",
        )
        .unwrap();

    let mut changed_col = collection.clone();
    changed_col.variables = vec![EnvironmentVariable::plain("key", "after").unwrap()];
    let mut changed_env = environment.clone();
    changed_env.variables = vec![EnvironmentVariable::plain("key", "after").unwrap()];
    let changed_globals = vec![EnvironmentVariable::plain("fail", "after").unwrap()];
    assert!(
        write(&store, |tx| workspace::save_script_state(
            tx,
            workspace.id.as_str(),
            Some(&changed_col),
            Some(&changed_env),
            Some(&changed_globals),
        ))
        .is_err()
    );
    assert_eq!(
        workspace::get_collection(&store, &workspace.id, &collection.id).unwrap(),
        Some(collection)
    );
    assert_eq!(
        workspace::get_environment(&store, &workspace.id, &environment.id).unwrap(),
        Some(environment)
    );
    assert_eq!(
        workspace::list_global_variables(&store, workspace.id.as_str()).unwrap(),
        original
    );
}
