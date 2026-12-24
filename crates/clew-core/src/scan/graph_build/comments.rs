use tree_sitter::Node;

use super::super::model::{Line, LineKind};
use super::builder::Builder;
use crate::utils::syntax::definition_of;
use crate::utils::text;

pub(crate) fn comments_in(root: Node<'_>, skip_nested: bool) -> Vec<Node<'_>> {
    let mut pending = vec![root];
    let mut comments = Vec::new();
    while let Some(node) = pending.pop() {
        if node.kind() == "comment" {
            comments.push(node);
        } else if node == root || !skip_nested || definition_of(node).is_none() {
            let mut cursor = node.walk();
            pending.extend(node.named_children(&mut cursor));
        }
    }
    comments.sort_unstable_by_key(Node::start_byte);
    comments
}

pub(super) fn code_without_comments(src: &[u8], root: Node) -> Vec<u8> {
    let mut code = src.to_vec();
    // Keep the original byte offsets for tree-sitter nodes and call substitutions.
    for comment in comments_in(root, false) {
        code[comment.byte_range()].fill(b' ');
    }
    code
}

impl Builder {
    pub(super) fn attach_comments(&self, def: Node, body: Node, lines: &mut Vec<Line>) {
        let mut cursor = def.walk();
        let start = def
            .children(&mut cursor)
            .find(|node| node.kind() == ":")
            .map_or(body.start_byte(), |colon| colon.end_byte());
        // Comments before the first statement can be siblings of the block.
        let mut comments = comments_in(def, true)
            .into_iter()
            .filter(|node| start <= node.start_byte() && node.end_byte() <= body.end_byte())
            .peekable();
        if comments.peek().is_none() {
            return;
        }

        let mut code = std::mem::take(lines).into_iter().peekable();
        while let Some(comment) = comments.next() {
            let ln = source_line(comment);
            while let Some(line) = code.next_if(|line| line.ln <= ln) {
                lines.push(line);
            }
            let note = self.comment_text(comment);
            if let Some(line) = lines.last_mut().filter(|line| line.ln == ln) {
                line.comment = Some(note);
                continue;
            }

            let mut note = note;
            if self.is_standalone_comment(comment) {
                let mut next_line = ln + 1;
                while let Some(next) = comments.next_if(|node| {
                    source_line(*node) == next_line && self.is_standalone_comment(*node)
                }) {
                    note.push('\n');
                    note.push_str(&self.comment_text(next));
                    next_line += 1;
                }
            }
            lines.push(Line {
                k: LineKind::Comment,
                text: note,
                indent: 0,
                ln,
                cs: None,
                comment: None,
            });
        }
        lines.extend(code);
    }

    fn comment_text(&self, node: Node) -> String {
        text::of(&self.src, node).trim_end_matches('\r').to_owned()
    }

    fn is_standalone_comment(&self, node: Node) -> bool {
        let start = node.start_byte();
        let line_start = start - node.start_position().column;
        self.src[line_start..start]
            .iter()
            .all(u8::is_ascii_whitespace)
    }
}

fn source_line(node: Node) -> u32 {
    node.start_position().row as u32 + 1
}
