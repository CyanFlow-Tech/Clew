//! 顶层调用在执行到该行时查找名字。按源码顺序推进，只使用此前的绑定。
use std::collections::HashMap;
use std::iter::Peekable;
use std::vec::IntoIter;

use rusqlite::{Connection, OptionalExtension, params};
use tree_sitter::Node;

use crate::card::CardId;
use crate::scan::bindings;
use crate::scan::graph_build::{ImportInfo, ImportReader};
use crate::utils::syntax::scope_items;

enum Origin {
    Definition(usize),
    Import(ImportInfo),
}

pub(super) struct Links<'a, 'tree> {
    conn: &'a Connection,
    project: i64,
    reader: ImportReader<'a>,
    pending: Peekable<IntoIter<Node<'tree>>>,
    names: HashMap<String, Origin>,
}

impl<'a, 'tree> Links<'a, 'tree> {
    pub fn new(
        conn: &'a Connection,
        project: i64,
        reader: ImportReader<'a>,
        root: Node<'tree>,
    ) -> Self {
        let pending = scope_items(root, &[
            "import_statement", "import_from_statement", "function_definition",
            "class_definition", "expression_statement", "delete_statement",
        ]);
        Self { conn, project, reader, pending: pending.into_iter().peekable(), names: HashMap::new() }
    }

    fn apply(&mut self, node: Node) {
        // 条件分支不一定执行。遇到可能的覆盖时撤销旧目标，等待下一次确定的绑定。
        let mut parent = node.parent();
        if parent.is_some_and(|n| n.kind() == "decorated_definition") {
            parent = parent.and_then(|n| n.parent());
        }
        let conditional = parent.is_some_and(|n| n.kind() == "block");
        let src = self.reader.src;
        match node.kind() {
            "function_definition" | "class_definition" => {
                let Some(name) = node.child_by_field_name("name") else { return };
                let Ok(name) = name.utf8_text(src) else { return };
                if conditional {
                    self.names.remove(name);
                } else {
                    self.names.insert(name.to_owned(), Origin::Definition(node.start_byte()));
                }
            }
            "import_statement" | "import_from_statement" => {
                let imports = if node.kind() == "import_statement" {
                    self.reader.collect_import(node)
                } else {
                    self.reader.collect_import_from(node)
                };
                // 星号导入可能覆盖任意已有名字。
                if imports.is_empty() {
                    self.names.clear();
                }
                for (name, import) in imports {
                    if conditional {
                        self.names.remove(&name);
                    } else {
                        self.names.insert(name, Origin::Import(import));
                    }
                }
            }
            "expression_statement" => {
                let mut assigned = Vec::new();
                bindings::collect_statement(src, node, &mut assigned);
                for binding in assigned {
                    self.names.remove(&binding.name);
                }
            }
            "delete_statement" => self.remove_deleted(node),
            _ => {}
        }
    }

    fn remove_deleted(&mut self, node: Node) {
        match node.kind() {
            "identifier" => {
                if let Ok(name) = node.utf8_text(self.reader.src) {
                    self.names.remove(name);
                }
            }
            "delete_statement" | "expression_list" | "tuple" | "list" | "parenthesized_expression" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    self.remove_deleted(child);
                }
            }
            _ => {}
        }
    }

    pub fn target(&mut self, stmt: Node) -> rusqlite::Result<Option<String>> {
        let Some((local, attr)) = callee(self.reader.src, stmt) else {
            return Ok(None);
        };
        // 翻页也从模块开头推进。x = x() 的右侧仍使用本次赋值前的 x。
        let pos = stmt.start_byte();
        while let Some(item) = self.pending.next_if(|item| item.end_byte() <= pos) {
            self.apply(item);
        }
        let (owner, name, start) = match (self.names.get(local), attr) {
            (Some(Origin::Definition(start)), None) => (self.reader.module, local, Some(*start as i64)),
            (Some(Origin::Import(imp)), None) if !imp.module_import => {
                (imp.module.as_str(), imp.orig.as_str(), None)
            }
            (Some(Origin::Import(imp)), Some(attr)) if imp.module_import => {
                let owner = if imp.alias { imp.module.as_str() } else { local };
                (owner, attr, None)
            }
            _ => return Ok(None),
        };
        let mut symbol = self.conn.prepare_cached(
            "SELECT 1 FROM symbol WHERE project_id=?1 AND module=?2 AND qualname=?3
             AND kind IN ('function','class') AND (?4 IS NULL OR body_start=?4)
             AND (module<>?5 OR body_start<?6)",
        )?;
        let args = params![self.project, owner, name, start, self.reader.module, pos as i64];
        symbol.query_row(args, |_| Ok(CardId::new(owner, name).into_string())).optional()
    }
}

/// 只处理直接调用和赋值右侧的调用，属性访问限于一层。
fn callee<'a>(src: &'a [u8], stmt: Node) -> Option<(&'a str, Option<&'a str>)> {
    let mut node = stmt.named_child(0)?;
    loop {
        node = match node.kind() {
            "assignment" | "augmented_assignment" => node.child_by_field_name("right")?,
            "await" | "parenthesized_expression" => node.named_child(0)?,
            "call" => {
                let target = node.child_by_field_name("function")?;
                return match target.kind() {
                    "identifier" => Some((target.utf8_text(src).ok()?, None)),
                    "attribute" => {
                        let base = target.child_by_field_name("object")?;
                        let attr = target.child_by_field_name("attribute")?;
                        if base.kind() != "identifier" {
                            return None;
                        }
                        Some((base.utf8_text(src).ok()?, Some(attr.utf8_text(src).ok()?)))
                    }
                    _ => None,
                };
            }
            _ => return None,
        };
    }
}
