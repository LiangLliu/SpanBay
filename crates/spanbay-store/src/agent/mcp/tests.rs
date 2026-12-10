//! MCP servers, tool pins, review baselines, and skill switches.

use std::collections::{BTreeMap, HashMap};

use crate::agent::MCP_REVIEW_PENDING;
use crate::agent::test_support::*;
use crate::{agent, write};
use spanbay_model::agent::mcp::McpTransportConfig;
use spanbay_model::agent::{AgentMcpServer, AgentToolPolicy};

#[test]
fn mcp_servers_list_by_name_and_skill_switches_round_trip() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();

    let mcp = AgentMcpServer {
        id: "1".to_owned(),
        name: "alpha".to_owned(),
        transport: McpTransportConfig::Http {
            url: "https://example.com/mcp".to_owned(),
            headers: BTreeMap::new(),
        },
        enabled: true,
        trusted: false,
        updated_at_ms: 2,
    };
    write(&store, |tx| agent::save_agent_mcp_server(tx, &mcp)).unwrap();
    assert_eq!(agent::list_agent_mcp_servers(&store).unwrap(), vec![mcp]);
    let stdio = AgentMcpServer {
        id: "2".to_owned(),
        name: "zeta".to_owned(),
        transport: McpTransportConfig::Stdio {
            command: "cmd".to_owned(),
            args: vec!["a".to_owned()],
            env: BTreeMap::from([("K".to_owned(), "V".to_owned())]),
            env_allow: Vec::new(),
            cwd: None,
        },
        enabled: true,
        trusted: true,
        updated_at_ms: 1,
    };
    write(&store, |tx| agent::save_agent_mcp_server(tx, &stdio)).unwrap();
    assert_eq!(agent::list_agent_mcp_servers(&store).unwrap()[1], stdio);
    assert!(write(&store, |tx| agent::delete_agent_mcp_server(tx, "1")).unwrap());

    write(&store, |tx| agent::set_agent_skill_enabled(tx, "a", true)).unwrap();
    assert!(agent::list_agent_skill_flags(&store).unwrap()["a"]);
}

/// An enabled HTTP server `id` named `name`.
fn server(id: &str, name: &str) -> AgentMcpServer {
    AgentMcpServer {
        id: id.to_owned(),
        name: name.to_owned(),
        transport: McpTransportConfig::Http {
            url: "https://example.com/mcp".to_owned(),
            headers: BTreeMap::new(),
        },
        enabled: true,
        trusted: true,
        updated_at_ms: 1,
    }
}

fn pins(entries: &[(&str, &str)]) -> Vec<(String, String)> {
    entries
        .iter()
        .map(|(tool, sha)| ((*tool).to_owned(), (*sha).to_owned()))
        .collect()
}

#[test]
fn tool_pins_re_pin_in_place_and_go_with_their_server() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    write(&store, |tx| {
        agent::save_agent_mcp_server(tx, &server("srv", "alpha"))
    })
    .unwrap();

    write(&store, |tx| {
        agent::pin_mcp_tools(tx, "srv", &pins(&[("read", "h1"), ("write", "h2")]))
    })
    .unwrap();
    write(&store, |tx| {
        agent::pin_mcp_tools(tx, "srv", &pins(&[("read", "h3")]))
    })
    .unwrap();
    assert_eq!(
        agent::mcp_tool_pins(&store, "srv").unwrap(),
        HashMap::from([
            ("read".to_owned(), "h3".to_owned()),
            ("write".to_owned(), "h2".to_owned())
        ])
    );
    assert_eq!(
        write(&store, |tx| agent::clear_mcp_tool_pins(tx, "srv")).unwrap(),
        2
    );
    assert!(agent::mcp_tool_pins(&store, "srv").unwrap().is_empty());

    write(&store, |tx| {
        agent::pin_mcp_tools(tx, "srv", &pins(&[("read", "h1")]))
    })
    .unwrap();
    assert!(write(&store, |tx| agent::delete_agent_mcp_server(tx, "srv")).unwrap());
    assert!(agent::mcp_tool_pins(&store, "srv").unwrap().is_empty());
}

#[test]
fn a_failed_pin_batch_leaves_no_pin() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    write(&store, |tx| {
        agent::save_agent_mcp_server(tx, &server("srv", "alpha"))
    })
    .unwrap();
    store
        .execute_batch(
            "CREATE TRIGGER fail_pin BEFORE INSERT ON agent_mcp_tool_pins
             WHEN NEW.tool_name = 'bad'
             BEGIN SELECT RAISE(ABORT, 'boom'); END;",
        )
        .unwrap();

    assert!(
        write(&store, |tx| agent::pin_mcp_tools(
            tx,
            "srv",
            &pins(&[("ok", "h1"), ("bad", "h2")])
        ))
        .is_err()
    );
    assert!(agent::mcp_tool_pins(&store, "srv").unwrap().is_empty());
}

#[test]
fn the_review_baseline_is_absent_pending_or_a_fingerprint() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    write(&store, |tx| {
        agent::save_agent_mcp_server(tx, &server("srv", "alpha"))
    })
    .unwrap();

    assert_eq!(agent::mcp_review_baseline(&store, "srv").unwrap(), None);
    assert!(
        write(&store, |tx| agent::set_mcp_review_baseline(
            tx,
            "srv",
            MCP_REVIEW_PENDING
        ))
        .unwrap()
    );
    assert_eq!(
        agent::mcp_review_baseline(&store, "srv")
            .unwrap()
            .as_deref(),
        Some(MCP_REVIEW_PENDING)
    );
    assert!(write(&store, |tx| agent::set_mcp_review_baseline(tx, "srv", "fp")).unwrap());
    assert_eq!(
        agent::mcp_review_baseline(&store, "srv")
            .unwrap()
            .as_deref(),
        Some("fp")
    );
    assert!(
        !write(&store, |tx| agent::set_mcp_review_baseline(
            tx, "ghost", "fp"
        ))
        .unwrap()
    );
    assert_eq!(agent::mcp_review_baseline(&store, "ghost").unwrap(), None);
}

#[test]
fn deleting_a_servers_tool_policies_matches_its_prefix_literally() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    for key in ["mcp:a_b:t", "mcp:axb:t", "shell"] {
        write(&store, |tx| {
            agent::set_tool_policy(
                tx,
                &AgentToolPolicy {
                    tool_key: key.to_owned(),
                    policy: PermissionAction::Ask,
                },
            )
        })
        .unwrap();
    }

    // `%` and `_` are not wildcards: nothing but the server's own prefix matches.
    assert_eq!(
        write(&store, |tx| agent::delete_mcp_tool_policies(tx, "%")).unwrap(),
        0
    );
    assert_eq!(
        write(&store, |tx| agent::delete_mcp_tool_policies(tx, "a_b")).unwrap(),
        1
    );
    let left: Vec<String> = agent::list_tool_policy(&store)
        .unwrap()
        .into_iter()
        .map(|policy| policy.tool_key)
        .collect();
    assert_eq!(left, ["mcp:axb:t", "shell"]);
}
