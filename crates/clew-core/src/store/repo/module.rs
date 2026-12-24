
use rusqlite::{Connection, params};

use crate::scan::bindings::Binding;
use crate::scan::graph_build::ModuleMeta;

pub fn insert_module(
    conn: &Connection,
    project_id: i64,
    m: &ModuleMeta,
) -> rusqlite::Result<()> {
    let mut insert = conn.prepare_cached(
        "INSERT INTO module (project_id, module, path, src_hash, is_third_party,
                             has_main_guard, has_body, bindings_ready)
         VALUES (?1,?2,?3,?4,?5,?6,?7,1)
         ON CONFLICT(project_id, module) DO UPDATE SET
             path           = excluded.path,
             src_hash       = excluded.src_hash,
             is_third_party = excluded.is_third_party,
             has_main_guard = excluded.has_main_guard,
             has_body       = excluded.has_body,
             bindings_ready = 1
         RETURNING id",
    )?;
    let id = insert.query_row(
        params![
            project_id,
            m.module,
            m.path.to_string_lossy(),
            m.src_hash,
            m.is_third_party as i64,
            m.has_main_guard as i64,
            m.has_body,
        ],
        |row| row.get(0),
    )?;
    replace_bindings(conn, id, &m.bindings)
}

/// 调用方负责事务，模块行与它的赋值位置必须来自同一份源码。
pub(crate) fn replace_bindings(
    conn: &Connection,
    module_id: i64,
    bindings: &[Binding],
) -> rusqlite::Result<()> {
    conn.prepare_cached("DELETE FROM global_binding WHERE module_id = ?1")?
        .execute([module_id])?;
    if bindings.is_empty() {
        return Ok(());
    }
    let mut insert = conn.prepare_cached(
        "INSERT INTO global_binding (module_id, name, def_line, def_col, start_byte, end_byte)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    for b in bindings {
        insert.execute(params![
            module_id,
            b.name,
            b.def_line as i64,
            b.def_col as i64,
            b.start_byte as i64,
            b.end_byte as i64,
        ])?;
    }
    Ok(())
}
