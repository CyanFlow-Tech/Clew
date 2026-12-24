//! 文件树的正文标记和正文卡片共用同一套语句筛选规则。
use tree_sitter::Node;

use crate::utils::syntax::{is_clause, is_compound, is_main_guard};

pub(crate) fn has_body(src: &[u8], root: Node) -> bool {
    walk(src, root, 0, None)
}

pub(super) struct Statement<'a> {
    pub node: Node<'a>,
    pub indent: usize,
    pub end: usize,
    pub notes: Vec<Node<'a>>,
}

pub(super) fn statements<'a>(src: &[u8], root: Node<'a>) -> Vec<Statement<'a>> {
    let mut body = Body::default();
    walk(src, root, 0, Some(&mut body));
    body.flush_tail();
    body.rows
}

#[derive(Default)]
struct Body<'a> {
    rows: Vec<Statement<'a>>,
    pending: Vec<Node<'a>>,
    last_line: Option<usize>,
}

impl<'a> Body<'a> {
    fn comment(&mut self, src: &[u8], note: Node<'a>) {
        if self.last_line == Some(note.start_position().row) {
            if let Some(row) = self.rows.last_mut() {
                row.notes.push(note);
            }
        } else if standalone(src, note) {
            self.pending.push(note);
        }
    }

    fn push(&mut self, node: Node<'a>, indent: usize) {
        // 复合语句只取冒号之前的头部，单行 if 的子句也会单独生成一行。
        let mut cursor = node.walk();
        let header = if is_compound(node.kind()) {
            node.children(&mut cursor).find(|n| n.kind() == ":")
        } else {
            None
        };
        let end = header.unwrap_or(node);
        self.last_line = Some(end.end_position().row);
        self.rows.push(Statement {
            node,
            indent,
            end: end.end_byte(),
            notes: std::mem::take(&mut self.pending),
        });
    }

    fn flush_tail(&mut self) {
        if let Some(row) = self.rows.last_mut() {
            row.notes.append(&mut self.pending);
        }
    }

    fn boundary(&mut self) {
        self.pending.clear();
        self.last_line = None;
    }
}

pub(super) fn standalone(src: &[u8], note: Node) -> bool {
    let start = note.start_byte();
    src[start - note.start_position().column..start].iter().all(u8::is_ascii_whitespace)
}

fn hidden(node: Node) -> bool {
    match node.kind() {
        "import_statement" | "import_from_statement" | "future_import_statement"
        | "function_definition" | "class_definition" | "decorated_definition"
        | "pass_statement" => true,
        "expression_statement" => node.named_child(0).is_some_and(|expr| {
            matches!(expr.kind(), "string" | "concatenated_string")
                && !contains_interpolation(expr)
        }),
        _ => false,
    }
}

fn contains_interpolation(node: Node) -> bool {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).any(|child| {
        child.kind() == "interpolation"
            || (child.kind() == "string" && contains_interpolation(child))
    })
}

/// 未传入正文时，找到第一条可见语句即可结束扫描。
fn walk<'a>(src: &[u8], node: Node<'a>, indent: usize, mut body: Option<&mut Body<'a>>) -> bool {
    let compound = is_compound(node.kind());
    let guard = indent == 0 && is_main_guard(src, node);
    let mut found = false;
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        let kind = child.kind();
        if kind == "comment" {
            if let Some(out) = body.as_deref_mut() {
                if !compound || out.rows.last().is_none_or(|row| row.end <= child.start_byte()) {
                    out.comment(src, child);
                }
            }
            continue;
        }
        if compound && kind != "block" && !is_clause(kind) {
            continue;
        }
        if hidden(child) || (guard && kind == "block") {
            if let Some(out) = body.as_deref_mut() {
                out.boundary();
            }
            continue;
        }
        let visible = if kind == "block" {
            walk(src, child, indent + 1, body.as_deref_mut())
        } else if is_compound(kind) {
            // 空分支不留孤立的语句头。入口的 else 分支仍在模块作用域中。
            let start = body.as_ref().map_or(0, |out| out.rows.len());
            if let Some(out) = body.as_deref_mut() {
                out.push(child, indent);
            }
            let populated = walk(src, child, indent, body.as_deref_mut());
            if !populated {
                if let Some(out) = body.as_deref_mut() {
                    out.rows.truncate(start);
                    out.boundary();
                }
            }
            populated
        } else {
            if let Some(out) = body.as_deref_mut() {
                out.push(child, indent);
            }
            true
        };
        if visible && body.is_none() {
            return true;
        }
        found |= visible;
    }
    found
}
