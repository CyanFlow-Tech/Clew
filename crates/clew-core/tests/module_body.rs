use std::path::PathBuf;

use clew_core::scan::run::scan_with;
use clew_core::scan::body::{available, page, View};
use clew_core::store::{self, Conn};

struct Project {
    root: PathBuf,
    db: Conn,
}

impl Project {
    fn new(name: &str, source: &str) -> Self {
        let root = std::env::temp_dir().join(format!("clew-body-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let db = store::open(std::path::Path::new(":memory:")).unwrap();
        let mut project = Self { root, db };
        project.scan(source);
        project
    }

    fn scan(&mut self, source: &str) {
        std::fs::write(self.root.join("example.py"), source).unwrap();
        scan_with(&mut self.db, &self.root, false, &mut |_, _, _, _| {}).unwrap();
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.root.join("example.py"));
        let _ = std::fs::remove_file(self.root.join("helper.py"));
        let _ = std::fs::remove_dir(&self.root);
    }
}

#[test]
fn module_outline_links_calls_without_repeating_other_cards() {
    let mut project = Project::new("links", "");
    std::fs::write(project.root.join("helper.py"), "def run():\n    pass\n").unwrap();
    project.scan(r#"from helper import run as go
import helper
go()
result = helper.run()
def local():
    hidden = 1
local()
if __name__ == '__main__':
    local()
else:
    x = 2
"#);
    let body = page(&project.db, 1, "example", View::Outline, 0, 1).unwrap();
    let links: Vec<_> = body.rows.iter().filter_map(|row| row.target.as_deref()).collect();
    assert_eq!(links, ["helper:run", "helper:run", "example:local"]);
    assert_eq!(body.rows.len(), 6);
    assert_eq!(body.rows.last().unwrap().text, "x = 2");
    assert!(!body.rows.iter().any(|row| row.text.contains("hidden")));
    let cards: i64 = project.db.query_row("SELECT count(*) FROM card_line", [], |r| r.get(0)).unwrap();
    assert_eq!(cards, 0);
}

#[test]
fn module_calls_respect_definition_order_and_reassignment() {
    let project = Project::new("order", r#"run()
def run():
    pass
run()
run = external
run()
"#);
    let result = page(&project.db, 1, "example", View::Outline, 0, 1).unwrap();
    let calls: Vec<_> = result.rows.iter()
        .filter(|row| row.text == "run()")
        .map(|row| row.target.as_deref())
        .collect();
    assert_eq!(calls, [None, Some("example:run"), None]);
}

#[test]
fn direct_calls_use_the_binding_at_the_call_site() {
    let mut project = Project::new("shadow", "");
    std::fs::write(project.root.join("helper.py"), "def run():\n    pass\n").unwrap();
    project.scan(r#"run()
from helper import run
run()
def run():
    pass
run()
from helper import run
run()
run = run()
run()
from helper import run
run()
if flag:
    run = other
run()
from helper import run
del other
run()
del run
run()
"#);
    let result = page(&project.db, 1, "example", View::Outline, 0, 1).unwrap();
    let targets: Vec<_> = result.rows.iter()
        .filter(|r| r.text.ends_with("run()"))
        .map(|r| r.target.as_deref())
        .collect();
    assert_eq!(targets, [
        None, Some("helper:run"), Some("example:run"), Some("helper:run"),
        Some("helper:run"), None, Some("helper:run"), None,
        Some("helper:run"), None,
    ]);
}

#[test]
fn import_aliases_and_local_definitions_survive_page_boundaries() {
    let mut project = Project::new("aliases", "");
    std::fs::write(project.root.join("helper.py"), "def run():\n    pass\n").unwrap();
    let mut src = String::from("def go():\n    pass\nimport helper as h\n");
    src.push_str(&"print(0)\n".repeat(80));
    src.push_str("go()\nh.run()\nfrom helper import run as go\ngo()\nh = obj\nh.run()\n");
    project.scan(&src);
    let page = page(&project.db, 1, "example", View::Outline, 80, 1).unwrap();
    let targets: Vec<_> = page.rows.iter().map(|r| r.target.as_deref()).collect();
    assert_eq!(targets, [Some("example:go"), Some("helper:run"), Some("helper:run"), None, None]);
}

#[test]
fn imports_are_context_for_visible_branches_only() {
    let project = Project::new("branch-imports", r#"import os
if TYPE_CHECKING:
    import typing
try:
    import optional  # backend
except ImportError:
    optional = None
if flag:
    value = 1
else:
    import fallback
try:
    import ignored
except ImportError:
    pass
"#);
    let body = page(&project.db, 1, "example", View::Outline, 0, 1).unwrap();
    let lines: Vec<_> = body.rows.iter().map(|r| (r.text.as_str(), r.indent)).collect();
    assert_eq!(lines, [
        ("try:", 0), ("import optional", 1), ("except ImportError:", 0), ("optional = None", 1),
        ("if flag:", 0), ("value = 1", 1), ("else:", 0), ("import fallback", 1),
    ]);
    assert_eq!(body.rows[1].notes[0].text, "# backend");
    assert!(body.rows[3].assignment);
}

#[test]
fn header_calls_keep_otherwise_empty_blocks_visible() {
    let mut project = Project::new("header", "if initialize():\n    import plugin\n");
    assert!(project.has_body());
    let body = page(&project.db, 1, "example", View::Outline, 0, 1).unwrap();
    assert_eq!(body.rows[0].text, "if initialize():");
    assert_eq!(body.rows[1].text, "import plugin");
    project.scan("for item in load():\n    pass\nwith lock:\n    import plugin\n");
    let body = page(&project.db, 1, "example", View::Outline, 0, 1).unwrap();
    assert_eq!(body.rows.len(), 4);
    project.scan("if TYPE_CHECKING:\n    import plugin\n");
    assert!(!project.has_body());
}

#[test]
fn pure_script_and_long_unicode_literal_are_paged_without_loss() {
    let literal = format!("text = '{}'", "你好".repeat(42000));
    let source = format!("{}\n{}", literal, "print(text)\n".repeat(85));
    let project = Project::new("pages", &source);
    let first = page(&project.db, 1, "example", View::Outline, 0, 1).unwrap();
    assert!(first.more);
    assert!(first.rows[0].text.ends_with('…'));
    let tail = page(&project.db, 1, "example", View::Outline, first.rows.len(), 1).unwrap();
    assert!(!tail.more);
    assert_eq!(first.rows.len() + tail.rows.len(), 86);
    let mut offset = 0;
    let mut result = String::new();
    loop {
        let chunk = page(&project.db, 1, "example", View::Statement, offset, 1).unwrap();
        offset += chunk.rows.len();
        for row in chunk.rows {
            if row.ln == 1 {
                result.push_str(&row.text);
            }
        }
        if !chunk.more {
            break;
        }
    }
    assert_eq!(result, literal);
}

#[test]
fn legacy_module_is_backfilled_once_and_changed_source_is_rejected() {
    let project = Project::new("legacy", "threshold = 1\n");
    project.db.execute_batch("DELETE FROM global_binding;
        UPDATE module SET bindings_ready=0, has_body=NULL;").unwrap();
    for _ in 0..2 {
        let result = page(&project.db, 1, "example", View::Bindings, 0, 1).unwrap();
        assert_eq!(result.rows.len(), 1);
        assert_eq!(result.rows[0].text, "threshold");
    }
    assert!(project.has_body());
    std::fs::write(project.root.join("example.py"), "different = 2").unwrap();
    assert!(page(&project.db, 1, "example", View::Source, 0, 1).is_err());
}

#[test]
fn assignments_keep_positions_and_stop_at_scope_boundaries() {
    let src = r#"a = b = 0
first, (second, *rest) = data
[x, y] = pair
if ready:
    名称: str = "ok"
else:
    名称 = "?"
a += 1
annotation: int
obj.x = 4
d[i] = 5
class A:
    field = 6
def run():
    hidden = 7
"#;
    let mut project = Project::new("scope", src);
    let mut query = project.db.prepare(
        "SELECT name, start_byte, end_byte FROM global_binding ORDER BY def_line, def_col",
    ).unwrap();
    let rows = query.query_map([], |row| {
        let name: String = row.get(0)?;
        let start: i64 = row.get(1)?;
        let end: i64 = row.get(2)?;
        assert!(src[start as usize..end as usize].contains(&name));
        Ok(name)
    }).unwrap();
    let names: Vec<_> = rows.collect::<Result<_, _>>().unwrap();
    drop(query);
    assert_eq!(names, ["a", "b", "first", "second", "rest", "x", "y", "名称", "名称", "a"]);
    let body = page(&project.db, 1, "example", View::Outline, 0, 1).unwrap();
    let lines: Vec<_> = body.rows.iter().filter(|r| r.assignment).map(|r| r.ln).collect();
    assert_eq!(lines, [1, 2, 3, 5, 7, 8]);

    project.scan("print(1)\n");
    for table in ["global_binding", "symbol", "card_line"] {
        let sql = format!("SELECT count(*) FROM {table}");
        let n: i64 = project.db.query_row(&sql, [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0, "{table}");
    }
}

impl Project {
    fn has_body(&self) -> bool {
        self.db.query_row("SELECT has_body FROM module WHERE module='example'", [], |r| r.get(0)).unwrap()
    }
}

#[test]
fn imports_and_existing_cards_do_not_create_a_body() {
    let definitions = r#""""module docs"""
from __future__ import annotations
import os
try:
    from lib import thing
except ImportError:
    pass
if TYPE_CHECKING:
    import sys
@decorate
class A:
    field = 1
def run():
    print(2)
if __name__ == "__main__":
    run()
"#;
    let mut project = Project::new("empty", definitions);
    assert!(!project.has_body());
    let body = page(&project.db, 1, "example", View::Outline, 0, 1).unwrap();
    assert!(body.rows.is_empty());
    project.scan(&format!("{definitions}run()\n"));
    assert!(project.has_body());
    project.db.execute_batch("UPDATE module SET has_body=NULL").unwrap();
    let tabs = vec!["removed".to_owned(), "example".to_owned()];
    assert_eq!(available(&project.db, 1, tabs.clone()).unwrap(), ["example"]);
    assert!(project.has_body());
    project.scan("from os import path\n# end\n");
    assert!(!project.has_body());
    assert!(available(&project.db, 1, tabs).unwrap().is_empty());
}

#[test]
fn summary_counts_visible_lines_across_pages() {
    let mut src = "print(1)\n".repeat(80);
    src.push_str("run(\n    # note\n    2,  # inline\n)\nitems = [\n    3,\n    4,\n]\n");
    let project = Project::new("summary", &src);
    let first = page(&project.db, 1, "example", View::Outline, 0, 1).unwrap();
    assert_eq!(first.total_lines, Some(84));
    assert!(first.more);
    let next = page(&project.db, 1, "example", View::Outline, first.size, 1).unwrap();
    assert_eq!(next.rows[0].continuation.len(), 2);
    assert!(next.rows[1].expandable);
    assert!(!next.more);
    assert_eq!(next.total_lines, None);
}

#[test]
fn keep_multiline_calls_visible_and_fold_only_long_containers() {
    let project = Project::new("folding", r#"def run(*args):
    pass
run(1,
    2)
value = run(  # begin
    3,  # argument
    [4, 5],
)
pair = [1,
        2]
config: dict = {
    'a': 1,
    'b': 2,
}
items = [
    1,
    2,
]
if (value and
        pair):
    run(6)
"#);
    let rows = page(&project.db, 1, "example", View::Outline, 0, 1).unwrap().rows;
    let folded: Vec<_> = rows.iter().filter(|r| r.expandable).map(|r| r.ln).collect();
    assert_eq!(folded, [11, 15]);
    assert_eq!(rows[0].continuation[0].text, "    2)");
    assert_eq!(rows[0].target.as_deref(), Some("example:run"));
    assert!(rows[1].assignment);
    assert_eq!(rows[1].notes[0].text, "# begin");
    assert_eq!(rows[1].continuation[0].notes[0].text, "# argument");
    assert_eq!(rows[1].continuation[2].ln, 8);
    assert_eq!(rows[5].continuation[0].text.trim(), "pair):");
    let list = page(&project.db, 1, "example", View::Statement, 0, 5).unwrap();
    assert_eq!(list.rows[0].text, "items = [");
}

#[test]
fn comments_fold_on_their_code_and_expansion_stops_at_the_next_statement() {
    let project = Project::new("notes", r##"import os  # ignored
# first
# second
a = b = {  # begin
    # color
    "key": "#fff",  # white
}  # end
if ok: x = 1; y = 2
"##);
    let body = page(&project.db, 1, "example", View::Outline, 0, 1).unwrap();
    let texts: Vec<_> = body.rows.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["a = b = {…", "if ok:", "x = 1", "y = 2"]);
    let first = &body.rows[0];
    assert!(first.assignment && first.expandable);
    assert_eq!(first.notes.len(), 2);
    assert_eq!(first.notes[0].text, "# first\n# second");
    assert_eq!(first.notes[0].start_line, Some(2));
    assert_eq!(first.notes[0].end_line, Some(3));
    assert_eq!(first.notes[1].text, "# end");
    assert_eq!(first.notes[1].start_line, None);
    let detail = page(&project.db, 1, "example", View::Statement, 0, 1).unwrap();
    assert_eq!(detail.rows.len(), 3);
    assert_eq!(detail.rows[0].notes[0].text, "# begin");
    assert_eq!(detail.rows[1].ln, 6);
    assert_eq!(detail.rows[1].text, "    \"key\": \"#fff\",");
    assert_eq!(detail.rows[1].notes[0].text, "# color");
    assert_eq!(detail.rows[1].notes[1].text, "# white");
    assert!(page(&project.db, 1, "example", View::Statement, 0, 0).is_err());
}
