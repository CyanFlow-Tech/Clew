//! 模块正文单独读取。翻页不物化函数、依赖文件或调用图，也不占用函数卡片缓存。
mod layout;
mod links;
mod outline;

pub(crate) use layout::has_body;

use anyhow::{Context, ensure};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use super::{bindings, walker};
use crate::scan::walker::Language;
use crate::store::repo;

const PAGE_SIZE: usize = 80;
const LINE_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum View {
    Outline,
    Statement,
    Bindings,
    Source,
}

#[derive(Debug, Serialize)]
pub struct Page {
    pub rows: Vec<Row>,
    pub size: usize,
    pub more: bool,
    /// 正文首页携带折叠容器和注释后的代码行数。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_lines: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct Row {
    pub ln: usize,
    pub text: String,
    pub indent: usize,
    pub target: Option<String>,
    pub assignment: bool,
    pub expandable: bool,
    pub notes: Vec<Note>,
    // 续行属于同一条语句，不占用下一条语句的分页序号。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub continuation: Vec<Row>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line: Option<usize>,
}

impl Row {
    fn new(ln: usize, text: &str) -> Self {
        Self {
            ln,
            text: text.to_owned(),
            indent: 0,
            target: None,
            assignment: false,
            expandable: false,
            notes: Vec::new(),
            continuation: Vec::new(),
        }
    }
}

/// 工作区可能保留了上一次扫描时的正文标签。只检查这些模块，旧索引按需补齐。
pub fn available(conn: &Connection, project: i64, modules: Vec<String>) -> anyhow::Result<Vec<String>> {
    use rusqlite::OptionalExtension;
    let mut query = conn.prepare("SELECT has_body FROM module WHERE project_id=?1 AND module=?2")?;
    let mut found = Vec::new();
    for module in modules {
        let flag = query.query_row(params![project, module], |r| r.get::<_, Option<bool>>(0)).optional()?;
        let visible = match flag {
            Some(Some(value)) => value,
            Some(None) => page(conn, project, &module, View::Outline, 0, 1)
                .is_ok_and(|p| !p.rows.is_empty()),
            None => false,
        };
        if visible {
            found.push(module);
        }
    }
    Ok(found)
}

/// line 在源码视图中是物理行号，展开语句时是正文序号（同一行可有多条语句）。
pub fn page(
    conn: &Connection,
    project: i64,
    module: &str,
    view: View,
    offset: usize,
    line: usize,
) -> anyhow::Result<Page> {
    let (id, path, hash, ready, visible): (i64, String, String, bool, Option<bool>) = conn.query_row(
        "SELECT id, path, src_hash, bindings_ready, has_body FROM module
         WHERE project_id=?1 AND module=?2",
        params![project, module],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    ).context("索引中找不到该模块")?;
    let src = std::fs::read_to_string(&path).with_context(|| format!("无法读取 {path}"))?;
    ensure!(
        blake3::hash(src.as_bytes()).to_hex().as_str() == hash,
        "文件已变更，请重新扫描项目后再读取模块正文"
    );
    if view == View::Source {
        return Ok(source_page(&src, offset, line));
    }
    if view == View::Bindings && ready {
        return binding_page(conn, id, offset);
    }

    let tree = walker::python()
        .new_parser()
        .parse(&src, None)
        .context("无法解析模块")?;
    let root = tree.root_node();
    if !ready || visible.is_none() {
        // 旧索引只补当前文件。先在事务里认领，避免两个并发请求重复写入。
        let visible = has_body(src.as_bytes(), root);
        let values = (!ready).then(|| bindings::collect(src.as_bytes(), root));
        let tx = conn.unchecked_transaction()?;
        let changed = tx.execute(
            "UPDATE module SET bindings_ready=1, has_body=?3
             WHERE id=?1 AND src_hash=?2 AND (bindings_ready=0 OR has_body IS NULL)",
            params![id, hash, visible],
        )?;
        if let (1, Some(values)) = (changed, values) {
            repo::replace_bindings(&tx, id, &values)?;
        }
        tx.commit()?;
    }

    if view == View::Bindings {
        return binding_page(conn, id, offset);
    }
    let statements = layout::statements(src.as_bytes(), root);
    if view == View::Statement {
        let stmt = line.checked_sub(1).and_then(|i| statements.get(i)).context("语句不存在")?;
        return Ok(outline::detail(&src, stmt, offset));
    }
    let reader = super::graph_build::ImportReader {
        src: src.as_bytes(),
        module,
        is_package: std::path::Path::new(&path).ends_with("__init__.py"),
    };
    let mut links = links::Links::new(conn, project, reader, root);
    let rows = outline::rows(&mut links, &src, &statements, offset)?;
    let mut page = Page::from_rows(rows);
    if offset == 0 {
        let shown: usize = page.rows.iter().map(|row| 1 + row.continuation.len()).sum();
        let tail = &statements[page.rows.len()..];
        page.total_lines = Some(shown + outline::line_count(&src, tail));
    }
    Ok(page)
}

impl Page {
    /// 多读一行判断还有没有下一页。
    fn from_rows(mut rows: Vec<Row>) -> Self {
        let more = rows.len() > PAGE_SIZE;
        rows.truncate(PAGE_SIZE);
        Self { rows, size: PAGE_SIZE, more, total_lines: None }
    }
}

fn binding_page(conn: &Connection, id: i64, offset: usize) -> anyhow::Result<Page> {
    let mut query = conn.prepare(
        "SELECT name, def_line FROM global_binding WHERE module_id=?1
         ORDER BY def_line, def_col LIMIT ?2 OFFSET ?3",
    )?;
    let args = params![id, (PAGE_SIZE + 1) as i64, i64::try_from(offset)?];
    let rows = query.query_map(args, |r| {
        let name: String = r.get(0)?;
        let line: i64 = r.get(1)?;
        Ok(Row::new(line as usize, prefix(&name)))
    })?;
    Ok(Page::from_rows(rows.collect::<Result<_, _>>()?))
}

fn prefix(text: &str) -> &str {
    &text[..text.floor_char_boundary(LINE_BYTES)]
}

fn source_page(src: &str, offset: usize, line: usize) -> Page {
    let mut rows = Vec::new();
    let mut skip = offset;
    for (i, mut rest) in src.lines().enumerate().skip(line.saturating_sub(1)) {
        loop {
            let part = prefix(rest);
            if skip > 0 {
                skip -= 1;
            } else if rows.len() == PAGE_SIZE {
                return Page { rows, size: PAGE_SIZE, more: true, total_lines: None };
            } else {
                rows.push(Row::new(i + 1, part));
            }
            rest = &rest[part.len()..];
            if rest.is_empty() {
                break;
            }
        }
    }
    Page { rows, size: PAGE_SIZE, more: false, total_lines: None }
}
