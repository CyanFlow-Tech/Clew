//! 模块正文按语句预览，多行表达式按需展开。
use rusqlite::{Connection, OptionalExtension, params};
use tree_sitter::Node;

use super::layout::{Statement, standalone};
use super::{Note, PAGE_SIZE, Page, Row, prefix};
use crate::card::CardId;
use crate::scan::{bindings, graph_build::comments::comments_in};
use crate::utils::syntax::is_compound;

pub(super) fn rows(
    conn: &Connection,
    project: i64,
    module: &str,
    src: &str,
    statements: &[Statement],
    offset: usize,
) -> rusqlite::Result<Vec<Row>> {
    let mut rows = Vec::new();
    let mut names = Vec::new();
    for stmt in statements.iter().skip(offset).take(PAGE_SIZE + 1) {
        let node = stmt.node;
        let mut row = outline_row(src, stmt);
        row.indent = stmt.indent;
        if node.kind() == "expression_statement" {
            names.clear();
            bindings::collect_statement(src.as_bytes(), node, &mut names);
            row.assignment = !names.is_empty();
            row.target = direct_call(conn, project, module, src, node)?;
        }
        if !stmt.notes.is_empty() {
            let mut notes = Vec::new();
            for &note in &stmt.notes {
                attach(&mut notes, src, note);
            }
            notes.append(&mut row.notes);
            row.notes = notes;
        }
        rows.push(row);
    }
    Ok(rows)
}

// 只折叠表达式本身或赋值右侧的容器，调用参数中的括号不参与判断。
fn fold_container(mut node: Node) -> bool {
    if node.kind() != "expression_statement" {
        return false;
    }
    loop {
        let child = match node.kind() {
            "expression_statement" | "parenthesized_expression" => {
                let mut cursor = node.walk();
                node.named_children(&mut cursor).find(|n| n.kind() != "comment")
            }
            "assignment" | "augmented_assignment" => node.child_by_field_name("right"),
            "list" | "dictionary" => return node.end_position().row >= node.start_position().row + 2,
            _ => return false,
        };
        let Some(next) = child else { return false };
        node = next;
    }
}

fn folded(raw: &str, node: Node) -> bool {
    raw.len() > 16 * 1024 || raw.lines().nth(PAGE_SIZE).is_some() || fold_container(node)
}

/// 未加载的页只数行，不构建卡片或查询调用目标。
pub(super) fn line_count(src: &str, statements: &[Statement]) -> usize {
    statements.iter().map(|stmt| {
        let raw = &src[stmt.node.start_byte()..stmt.end];
        if !raw.contains('\n') || folded(raw, stmt.node) {
            return 1;
        }
        let lines = raw.lines().count();
        if !raw.contains('#') {
            return lines;
        }
        let comments = inner_comments(stmt).into_iter()
            .filter(|&note| standalone(src.as_bytes(), note))
            .count();
        lines.saturating_sub(comments).max(1)
    }).sum()
}

fn outline_row(src: &str, stmt: &Statement) -> Row {
    let node = stmt.node;
    let raw = &src[node.start_byte()..stmt.end];
    // 巨型生成代码仍按页读取，普通多行语句保留原行号和注释。
    if !folded(raw, node) {
        if raw.contains('\n') {
            let mut lines = statement_lines(src, stmt, 0, false).rows.into_iter();
            if let Some(mut first) = lines.next() {
                first.continuation = lines.collect();
                return first;
            }
        }
        return Row::new(node.start_position().row + 1, raw);
    }

    let mut first = raw.lines().next().unwrap_or_default();
    if first.contains('#') {
        if let Some(note) = inner_comments(stmt).first() {
            let start = note.start_byte() - node.start_byte();
            if start < first.len() {
                first = first[..start].trim_end();
            }
        }
    }
    let mut row = Row::new(node.start_position().row + 1, prefix(first));
    row.expandable = true;
    row.text.push('…');
    row
}

// 复合语句只读取头部，分支内部的注释随各自的语句显示。
fn inner_comments<'a>(stmt: &Statement<'a>) -> Vec<Node<'a>> {
    if !is_compound(stmt.node.kind()) {
        return comments_in(stmt.node, false);
    }
    let mut cursor = stmt.node.walk();
    stmt.node.named_children(&mut cursor)
        .take_while(|n| n.end_byte() <= stmt.end)
        .flat_map(|n| comments_in(n, false))
        .collect()
}

fn attach(notes: &mut Vec<Note>, src: &str, node: Node) {
    let text = src[node.byte_range()].trim_end_matches('\r');
    let ln = node.start_position().row + 1;
    let line = standalone(src.as_bytes(), node).then_some(ln);
    if line.is_some() {
        if let Some(prev) = notes.last_mut().filter(|n| n.end_line == Some(ln - 1)) {
            prev.text.push('\n');
            prev.text.push_str(text);
            prev.end_line = line;
            return;
        }
    }
    notes.push(Note { text: text.to_owned(), start_line: line, end_line: line });
}

pub(super) fn detail(src: &str, stmt: &Statement, offset: usize) -> Page {
    statement_lines(src, stmt, offset, true)
}

fn statement_lines(src: &str, stmt: &Statement, offset: usize, chunk: bool) -> Page {
    let raw = &src[stmt.node.start_byte()..stmt.end];
    let comments = if raw.contains('#') { inner_comments(stmt) } else { Vec::new() };
    let mut comments = comments.into_iter().peekable();
    let mut pending = Vec::new();
    let mut rows = Vec::new();
    let mut skip = offset;
    let first = stmt.node.start_position();
    for (i, line) in raw.lines().enumerate() {
        let note = comments.next_if(|n| n.start_position().row == first.row + i);
        let mut code = line;
        if let Some(n) = note {
            let col = n.start_position().column - if i == 0 { first.column } else { 0 };
            code = line[..col].trim_end();
            if code.is_empty() {
                attach(&mut pending, src, n);
                continue;
            }
        }
        loop {
            let part = if chunk { prefix(code) } else { code };
            code = &code[part.len()..];
            if skip > 0 {
                skip -= 1;
                pending.clear();
            } else {
                let mut row = Row::new(first.row + i + 1, part);
                row.indent = if i == 0 { stmt.indent } else { 0 };
                row.notes = std::mem::take(&mut pending);
                if let Some(n) = note.filter(|_| code.is_empty()) {
                    attach(&mut row.notes, src, n);
                }
                rows.push(row);
                if rows.len() > PAGE_SIZE {
                    return Page::from_rows(rows);
                }
            }
            if code.is_empty() {
                break;
            }
        }
    }
    Page::from_rows(rows)
}

/// 只给直接调用和赋值右侧的调用提供跳转。不执行 Python，也不按同名方法猜测。
fn direct_call(
    conn: &Connection,
    project: i64,
    module: &str,
    src: &str,
    stmt: Node,
) -> rusqlite::Result<Option<String>> {
    let mut expr = stmt.named_child(0);
    while let Some(node) = expr {
        expr = match node.kind() {
            "assignment" | "augmented_assignment" => node.child_by_field_name("right"),
            "await" | "parenthesized_expression" => node.named_child(0),
            "call" => {
                let Some(callee) = node.child_by_field_name("function") else {
                    break;
                };
                let text = &src[callee.byte_range()];
                let (receiver, name) = match callee.kind() {
                    "identifier" => (None, text),
                    "attribute" => match text.split_once('.') {
                        Some((base, attr)) if !attr.contains('.') => (Some(base), attr),
                        _ => break,
                    },
                    _ => break,
                };
                return lookup(conn, project, module, receiver, name, stmt.start_byte());
            }
            _ => break,
        }
    }
    Ok(None)
}

fn lookup(
    conn: &Connection,
    project: i64,
    module: &str,
    receiver: Option<&str>,
    name: &str,
    before: usize,
) -> rusqlite::Result<Option<String>> {
    let local = receiver.unwrap_or(name);
    // 顶层语句立即执行，后面的定义不能作为前面调用的目标。遇到重绑定就放弃推断。
    let mut rebound = conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM global_binding b JOIN module m ON b.module_id=m.id
         WHERE m.project_id=?1 AND m.module=?2 AND b.name=?3 AND b.start_byte < ?4)",
    )?;
    let args = params![project, module, local, before as i64];
    if rebound.query_row(args, |r| r.get::<_, bool>(0))? {
        return Ok(None);
    }

    let mut import = conn.prepare_cached(
        "SELECT source_module, orig, is_module_import FROM import
         WHERE project_id=?1 AND module=?2 AND local=?3",
    )?;
    let imported: Option<(String, String, bool)> = import
        .query_row(params![project, module, local], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let (owner, target) = match (receiver, imported) {
        (None, None) => (module.to_string(), name.to_string()),
        (None, Some((from, orig, false))) => (from, orig),
        (Some(_), Some((from, _, true))) => (from, name.to_string()),
        _ => return Ok(None),
    };
    let mut symbol = conn.prepare_cached(
        "SELECT 1 FROM symbol WHERE project_id=?1 AND module=?2 AND qualname=?3
         AND kind IN ('function','class') AND (module<>?4 OR body_start<?5)",
    )?;
    let args = params![project, owner, target, module, before as i64];
    symbol
        .query_row(args, |_| Ok(CardId::new(&owner, &target).into_string()))
        .optional()
}
