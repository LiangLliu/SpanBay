//! Which saved MCP servers a global change leaves running on stale values.
//!
//! Single responsibility: a running server keeps the `{{global.KEY}}` values and the outbound
//! network it was started with, so a change to either must mark it for a restart.

use std::collections::BTreeSet;

use spanbay_agent::agent::mcp::mcp_transport_global_refs;
use spanbay_base::logging::{LogLevel, log_line};
use spanbay_store::{DbConnection, agent};

/// The ids of the saved MCP servers that reference one of `changed_keys`, or of every server
/// when `network_changed`: each transport takes the outbound proxy when it starts (stdio as
/// environment variables, HTTP and SSE in their client).
#[must_use]
pub fn stale_mcp_servers_for_change(
    store: &DbConnection,
    changed_keys: &BTreeSet<String>,
    network_changed: bool,
) -> Vec<String> {
    let servers = match agent::list_agent_mcp_servers(store) {
        Ok(servers) => servers,
        Err(error) => {
            log_line(
                LogLevel::Warn,
                "mcp",
                &format!("could not list MCP servers to mark them for a restart: {error}"),
            );
            return Vec::new();
        }
    };
    servers
        .into_iter()
        .filter(|server| {
            network_changed
                || mcp_transport_global_refs(&server.transport)
                    .iter()
                    .any(|key| changed_keys.contains(key))
        })
        .map(|server| server.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use spanbay_model::agent::AgentMcpServer;
    use spanbay_model::agent::mcp::McpTransportConfig;
    use spanbay_store::{Db, agent, write};

    use super::stale_mcp_servers_for_change;

    fn server(id: &str, transport: McpTransportConfig) -> AgentMcpServer {
        AgentMcpServer {
            id: id.to_owned(),
            name: id.to_owned(),
            transport,
            enabled: true,
            trusted: false,
            updated_at_ms: 1,
        }
    }

    #[test]
    fn a_network_change_marks_stdio_and_http_servers_and_a_key_change_only_their_users() {
        let store = Db::open_in_memory().unwrap().conn().unwrap();
        let stdio = server(
            "stdio",
            McpTransportConfig::Stdio {
                command: "cmd".to_owned(),
                args: Vec::new(),
                env: BTreeMap::from([("TOKEN".to_owned(), "{{global.TOKEN}}".to_owned())]),
                env_allow: Vec::new(),
                cwd: None,
            },
        );
        let http = server(
            "http",
            McpTransportConfig::Http {
                url: "https://example.com/mcp".to_owned(),
                headers: BTreeMap::new(),
            },
        );
        write(&store, |tx| {
            agent::save_agent_mcp_server(tx, &stdio)?;
            agent::save_agent_mcp_server(tx, &http)
        })
        .unwrap();

        let mut on_network = stale_mcp_servers_for_change(&store, &BTreeSet::new(), true);
        on_network.sort();
        assert_eq!(on_network, ["http", "stdio"]);
        assert!(stale_mcp_servers_for_change(&store, &BTreeSet::new(), false).is_empty());
        let token = BTreeSet::from(["TOKEN".to_owned()]);
        assert_eq!(
            stale_mcp_servers_for_change(&store, &token, false),
            ["stdio"]
        );
    }
}
