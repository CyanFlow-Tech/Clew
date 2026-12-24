//! 只记录模块作用域内的显式赋值。一个名字可以出现在多个分支，位置不能互相覆盖。
use tree_sitter::Node;

use crate::utils::syntax::scope_items;

#[derive(Debug, Clone)]
pub struct Binding {
    pub name: String,
    pub def_line: usize,
    pub def_col: usize,
    // 整条赋值的字节区间，解包和链式赋值的多个名字共享同一段源码。
    pub start_byte: usize,
    pub end_byte: usize,
}

pub(crate) fn collect(src: &[u8], root: Node) -> Vec<Binding> {
    let mut out = Vec::new();
    // scope_items 会经过 if、try、循环等代码块，在函数和类的边界停下。
    for stmt in scope_items(root, &["expression_statement"]) {
        collect_statement(src, stmt, &mut out);
    }
    out
}

pub(super) fn collect_statement(src: &[u8], stmt: Node, out: &mut Vec<Binding>) {
    let mut expr = stmt.named_child(0);
    while let Some(node) = expr {
        if !matches!(node.kind(), "assignment" | "augmented_assignment") {
            break;
        }
        // 只有类型注解的 x: int 没有绑定值。
        let Some(right) = node.child_by_field_name("right") else {
            break;
        };
        if let Some(left) = node.child_by_field_name("left") {
            targets(src, stmt, left, out);
        }
        expr = Some(right); // a = b = value
    }
}

fn targets(src: &[u8], stmt: Node, target: Node, out: &mut Vec<Binding>) {
    match target.kind() {
        "identifier" => {
            let pos = target.start_position();
            if let Ok(name) = target.utf8_text(src) {
                out.push(Binding {
                    name: name.to_owned(),
                    def_line: pos.row + 1,
                    def_col: pos.column,
                    start_byte: stmt.start_byte(),
                    end_byte: stmt.end_byte(),
                });
            }
        }
        "pattern_list" | "tuple_pattern" | "list_pattern" | "list_splat_pattern" => {
            let mut cursor = target.walk();
            for child in target.named_children(&mut cursor) {
                targets(src, stmt, child, out);
            }
        }
        // obj.x 和 items[i] 改的是对象，不给 obj、items 或 i 引入新绑定。
        _ => {}
    }
}
