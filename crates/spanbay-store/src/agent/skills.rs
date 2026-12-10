//! Skill switches: the skills the user turned on or off (skills not listed are enabled).

use std::collections::HashMap;

use rusqlite::{Connection, params};

use crate::{StorageError, Tx};

/// Skill names the user switched on or off (skills not listed are enabled).
pub fn list_agent_skill_flags(
    connection: &Connection,
) -> Result<HashMap<String, bool>, StorageError> {
    let mut statement = connection.prepare_cached("SELECT name, enabled FROM agent_skills")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect::<Result<_, _>>().map_err(Into::into)
}

pub fn set_agent_skill_enabled(tx: &Tx<'_>, name: &str, enabled: bool) -> Result<(), StorageError> {
    tx.execute(
        "INSERT INTO agent_skills (name, enabled) VALUES (?1, ?2)
         ON CONFLICT(name) DO UPDATE SET enabled = excluded.enabled",
        params![name, enabled],
    )?;
    Ok(())
}

/// Deletes the stored enabled/disabled flag for `name`; returns whether a row was removed.
pub fn delete_agent_skill_flag(tx: &Tx<'_>, name: &str) -> Result<bool, StorageError> {
    Ok(tx.execute("DELETE FROM agent_skills WHERE name = ?1", params![name])? > 0)
}
