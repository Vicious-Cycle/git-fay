use std::collections::{HashMap, HashSet};
use std::path::Path;
use tree_sitter::{Language, Node, Parser, Tree};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportedLang {
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    Rust,
    Go,
    Json,
}

impl SupportedLang {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "ts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            "js" | "jsx" | "mjs" | "cjs" => Some(Self::JavaScript),
            "py" => Some(Self::Python),
            "rs" => Some(Self::Rust),
            "go" => Some(Self::Go),
            "json" => Some(Self::Json),
            _ => None,
        }
    }

    fn ts_language(self) -> Language {
        match self {
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::Go => tree_sitter_go::LANGUAGE.into(),
            Self::Json => tree_sitter_json::LANGUAGE.into(),
        }
    }
}

/// Records why `fay` fell back to a normal conflict.
/// Set `FAY_DEBUG=1` to print to stderr, or `FAY_DEBUG=/path/to/file` to append to a file.
pub fn debug_log(msg: &str) {
    use std::io::Write;
    let Some(target) = std::env::var_os("FAY_DEBUG") else {
        return;
    };
    let line = format!("fay: {msg}\n");
    if target == "1" {
        eprint!("{line}");
    } else if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&target)
    {
        let _ = f.write_all(line.as_bytes());
    }
}

fn bail<T>(reason: &str) -> Option<T> {
    debug_log(&format!("reason: {reason}"));
    None
}

fn parse_source(source: &str, lang: SupportedLang) -> Option<Tree> {
    let mut parser = Parser::new();
    parser.set_language(&lang.ts_language()).ok()?;
    let tree = parser.parse(source, None)?;
    if tree.root_node().has_error() {
        return None;
    }
    Some(tree)
}

/// Attempts an AST-aware 3-way merge for a supported file.
/// Returns `Some(merged)` only when the merge is 100% deterministic and conflict-free.
/// Returns `None` on any ambiguity or syntax error so the caller safely falls back.
pub fn try_ast_merge(
    base: &str,
    ours: &str,
    theirs: &str,
    file_path: Option<&Path>,
) -> Option<String> {
    let Some(path) = file_path else {
        return bail("no file path");
    };
    let Some(lang) = SupportedLang::from_path(path) else {
        return bail("unsupported file type");
    };

    let Some(base_tree) = parse_source(base, lang) else {
        return bail("base version does not parse");
    };
    let Some(ours_tree) = parse_source(ours, lang) else {
        return bail("ours version does not parse");
    };
    let Some(theirs_tree) = parse_source(theirs, lang) else {
        return bail("theirs version does not parse");
    };

    if lang == SupportedLang::Json {
        // The JSON merger re-renders the file with 2-space indentation and cannot
        // represent comments, so bail out whenever that would change the user's file.
        if ![base, ours, theirs]
            .iter()
            .all(|s| uses_two_space_indent(s))
        {
            return bail("json: not indented with exactly two spaces");
        }
        if [&base_tree, &ours_tree, &theirs_tree]
            .iter()
            .any(|t| contains_kind(t.root_node(), "comment"))
        {
            return bail("json: contains comments");
        }
        return merge_json_trees(base, &base_tree, ours, &ours_tree, theirs, &theirs_tree)
            .or_else(|| bail("json: same key changed differently, or unsupported shape"));
    }

    merge_code_trees(
        lang,
        base,
        &base_tree,
        ours,
        &ours_tree,
        theirs,
        &theirs_tree,
    )
}

fn contains_kind(node: Node<'_>, kind: &str) -> bool {
    if node.kind() == kind {
        return true;
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if contains_kind(child, kind) {
            return true;
        }
    }
    false
}

/// True when the first indented line uses exactly two spaces (the style the JSON
/// renderer produces). Tabs, 4-space indentation and minified JSON return false.
fn uses_two_space_indent(src: &str) -> bool {
    src.lines()
        .find(|l| l.starts_with(' ') || l.starts_with('\t'))
        .is_some_and(|l| l.starts_with("  ") && !l.starts_with("   "))
}

// ============================================================================
// JSON Structural 3-Way Merge (Key-level recursive merge)
// ============================================================================

#[derive(Clone)]
struct JsonPair<'a> {
    key_raw: &'a str,
    key_name: String,
    value_node: Node<'a>,
    value_raw: &'a str,
}

#[allow(clippy::manual_find)]
fn first_object_node(tree: &Tree) -> Option<Node<'_>> {
    let root = tree.root_node();
    let mut cursor = root.walk();
    for child in root.named_children(&mut cursor) {
        if child.kind() == "object" {
            return Some(child);
        }
    }
    None
}

fn extract_json_pairs<'a>(source: &'a str, obj: Node<'a>) -> Option<Vec<JsonPair<'a>>> {
    let mut pairs = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = obj.walk();

    for child in obj.named_children(&mut cursor) {
        if child.kind() != "pair" {
            continue;
        }
        let key_node = child.child_by_field_name("key")?;
        let val_node = child.child_by_field_name("value")?;
        let key_raw = key_node.utf8_text(source.as_bytes()).ok()?.trim();
        let key_name = key_raw.trim_matches('"').to_string();
        if !seen.insert(key_name.clone()) {
            return None;
        }
        let value_raw = val_node.utf8_text(source.as_bytes()).ok()?;
        pairs.push(JsonPair {
            key_raw,
            key_name,
            value_node: val_node,
            value_raw,
        });
    }

    Some(pairs)
}

fn merge_json_trees(
    base: &str,
    base_tree: &Tree,
    ours: &str,
    ours_tree: &Tree,
    theirs: &str,
    theirs_tree: &Tree,
) -> Option<String> {
    let base_obj = first_object_node(base_tree)?;
    let ours_obj = first_object_node(ours_tree)?;
    let theirs_obj = first_object_node(theirs_tree)?;

    let merged_body = merge_json_objects(base, base_obj, ours, ours_obj, theirs, theirs_obj, 1)?;
    Some(format!("{merged_body}\n"))
}

fn merge_json_objects(
    base_src: &str,
    base_obj: Node<'_>,
    ours_src: &str,
    ours_obj: Node<'_>,
    theirs_src: &str,
    theirs_obj: Node<'_>,
    depth: usize,
) -> Option<String> {
    let base_pairs = extract_json_pairs(base_src, base_obj)?;
    let ours_pairs = extract_json_pairs(ours_src, ours_obj)?;
    let theirs_pairs = extract_json_pairs(theirs_src, theirs_obj)?;

    let base_map: HashMap<String, JsonPair<'_>> = base_pairs
        .iter()
        .cloned()
        .map(|p| (p.key_name.clone(), p))
        .collect();
    let ours_map: HashMap<String, JsonPair<'_>> = ours_pairs
        .iter()
        .cloned()
        .map(|p| (p.key_name.clone(), p))
        .collect();
    let theirs_map: HashMap<String, JsonPair<'_>> = theirs_pairs
        .iter()
        .cloned()
        .map(|p| (p.key_name.clone(), p))
        .collect();

    let mut ordered_keys: Vec<String> = ours_pairs.iter().map(|p| p.key_name.clone()).collect();
    let ours_key_set: HashSet<String> = ordered_keys.iter().cloned().collect();
    for p in &theirs_pairs {
        if !ours_key_set.contains(&p.key_name) {
            ordered_keys.push(p.key_name.clone());
        }
    }

    let indent = "  ".repeat(depth);
    let closing_indent = "  ".repeat(depth.saturating_sub(1));
    let mut rendered_entries: Vec<String> = Vec::new();

    for key in ordered_keys {
        let b = base_map.get(&key);
        let o = ours_map.get(&key);
        let t = theirs_map.get(&key);

        match (b, o, t) {
            (_, Some(ov), Some(tv)) if ov.value_raw == tv.value_raw => {
                rendered_entries.push(format!("{indent}{}: {}", ov.key_raw, ov.value_raw));
            }
            (Some(bv), Some(ov), None) if bv.value_raw == ov.value_raw => {}
            (Some(_), Some(_), None) => return None,
            (Some(bv), None, Some(tv)) if bv.value_raw == tv.value_raw => {}
            (Some(_), None, Some(_)) => return None,
            (None, Some(ov), None) => {
                rendered_entries.push(format!("{indent}{}: {}", ov.key_raw, ov.value_raw));
            }
            (None, None, Some(tv)) => {
                rendered_entries.push(format!("{indent}{}: {}", tv.key_raw, tv.value_raw));
            }
            (Some(bv), Some(ov), Some(tv)) if bv.value_raw == ov.value_raw => {
                rendered_entries.push(format!("{indent}{}: {}", tv.key_raw, tv.value_raw));
            }
            (Some(bv), Some(ov), Some(tv)) if bv.value_raw == tv.value_raw => {
                rendered_entries.push(format!("{indent}{}: {}", ov.key_raw, ov.value_raw));
            }
            (b_opt, Some(ov), Some(tv))
                if ov.value_node.kind() == "object" && tv.value_node.kind() == "object" =>
            {
                let empty_base_tree;
                let base_child_obj = if let Some(bv) = b_opt {
                    if bv.value_node.kind() == "object" {
                        bv.value_node
                    } else {
                        return None;
                    }
                } else {
                    empty_base_tree = parse_source("{}", SupportedLang::Json)?;
                    first_object_node(&empty_base_tree)?
                };
                let b_src_for_child = if b_opt.is_some() { base_src } else { "{}" };
                let merged_sub = merge_json_objects(
                    b_src_for_child,
                    base_child_obj,
                    ours_src,
                    ov.value_node,
                    theirs_src,
                    tv.value_node,
                    depth + 1,
                )?;
                rendered_entries.push(format!("{indent}{}: {merged_sub}", ov.key_raw));
            }
            _ => return None,
        }
    }

    if rendered_entries.is_empty() {
        Some("{}".to_string())
    } else {
        Some(format!(
            "{{\n{}\n{closing_indent}}}",
            rendered_entries.join(",\n")
        ))
    }
}

// ============================================================================
// Code Top-Level AST Merge (Imports + Named Declarations)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ItemKey {
    Import(String),
    Decl(String, String),
    Other(String),
}

#[derive(Debug, Clone)]
struct TopLevelItem {
    key: ItemKey,
    text: String,
    is_import: bool,
}

fn is_comment_node(kind: &str) -> bool {
    matches!(kind, "comment" | "line_comment" | "block_comment")
}

fn is_import_node(lang: SupportedLang, kind: &str) -> bool {
    match lang {
        SupportedLang::TypeScript | SupportedLang::Tsx | SupportedLang::JavaScript => {
            matches!(kind, "import_statement")
        }
        SupportedLang::Python => {
            matches!(kind, "import_statement" | "import_from_statement")
        }
        SupportedLang::Rust => matches!(kind, "use_declaration" | "extern_crate_declaration"),
        SupportedLang::Go => matches!(kind, "import_declaration"),
        SupportedLang::Json => false,
    }
}

fn extract_decl_name<'a>(source: &'a str, node: Node<'a>) -> Option<String> {
    if let Some(name_node) = node.child_by_field_name("name") {
        let name = name_node.utf8_text(source.as_bytes()).ok()?.trim();
        if !name.is_empty() {
            return Some(name.to_string());
        }
    }

    if node.kind() == "export_statement" {
        if let Some(decl) = node.child_by_field_name("declaration") {
            return extract_decl_name(source, decl);
        }
    }

    if matches!(node.kind(), "lexical_declaration" | "variable_declaration") {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if child.kind() == "variable_declarator" {
                if let Some(n) = child.child_by_field_name("name") {
                    let name = n.utf8_text(source.as_bytes()).ok()?.trim();
                    if !name.is_empty() {
                        return Some(name.to_string());
                    }
                }
            }
        }
    }

    None
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_top_level_items(
    source: &str,
    tree: &Tree,
    lang: SupportedLang,
) -> Option<Vec<TopLevelItem>> {
    let root = tree.root_node();
    let mut cursor = root.walk();
    let children: Vec<Node<'_>> = root.named_children(&mut cursor).collect();

    let mut items = Vec::new();
    let mut seen_decls: HashSet<ItemKey> = HashSet::new();
    let mut pending_comment_start: Option<usize> = None;

    for node in children {
        let kind = node.kind();
        if is_comment_node(kind) {
            if pending_comment_start.is_none() {
                pending_comment_start = Some(node.start_byte());
            }
            continue;
        }

        let start = pending_comment_start
            .take()
            .unwrap_or_else(|| node.start_byte());
        let end = node.end_byte();
        let text = source.get(start..end)?.trim_end().to_string();

        if is_import_node(lang, kind) {
            let norm = normalize_ws(node.utf8_text(source.as_bytes()).ok()?);
            let key = ItemKey::Import(norm);
            items.push(TopLevelItem {
                key,
                text,
                is_import: true,
            });
            continue;
        }

        let key = if let Some(name) = extract_decl_name(source, node) {
            let k = ItemKey::Decl(kind.to_string(), name);
            if !seen_decls.insert(k.clone()) {
                return None;
            }
            k
        } else {
            let k = ItemKey::Other(normalize_ws(&text));
            if !seen_decls.insert(k.clone()) {
                return None;
            }
            k
        };

        items.push(TopLevelItem {
            key,
            text,
            is_import: false,
        });
    }

    if pending_comment_start.is_some() {
        return None;
    }

    Some(items)
}

struct SplitItems {
    has_imports: bool,
    /// Items before the first import (`package`, `'use client'`, docstring, `#![..]`).
    prefix: Vec<TopLevelItem>,
    imports: Vec<TopLevelItem>,
    body: Vec<TopLevelItem>,
}

/// Splits top-level items into `prefix | imports | body`.
/// Returns `None` if an import appears after code, because hoisting it would
/// change the file's meaning.
fn split_items(items: Vec<TopLevelItem>) -> Option<SplitItems> {
    let Some(first_import) = items.iter().position(|i| i.is_import) else {
        return Some(SplitItems {
            has_imports: false,
            prefix: Vec::new(),
            imports: Vec::new(),
            body: items,
        });
    };

    let mut prefix = Vec::new();
    let mut imports = Vec::new();
    let mut body = Vec::new();
    for (idx, item) in items.into_iter().enumerate() {
        if idx < first_import {
            prefix.push(item);
        } else if item.is_import {
            if !body.is_empty() {
                return None;
            }
            imports.push(item);
        } else {
            body.push(item);
        }
    }

    Some(SplitItems {
        has_imports: true,
        prefix,
        imports,
        body,
    })
}

fn items_for(source: &str, tree: &Tree, lang: SupportedLang, which: &str) -> Option<SplitItems> {
    let Some(items) = extract_top_level_items(source, tree, lang) else {
        return bail(&format!(
            "{which}: duplicate top-level name or dangling comment"
        ));
    };
    let Some(split) = split_items(items) else {
        return bail(&format!("{which}: import appears after code"));
    };
    Some(split)
}

fn prefix_texts(split: &SplitItems) -> Vec<&str> {
    split.prefix.iter().map(|i| i.text.as_str()).collect()
}

fn merge_code_trees(
    lang: SupportedLang,
    base: &str,
    base_tree: &Tree,
    ours: &str,
    ours_tree: &Tree,
    theirs: &str,
    theirs_tree: &Tree,
) -> Option<String> {
    let b = items_for(base, base_tree, lang, "base")?;
    let o = items_for(ours, ours_tree, lang, "ours")?;
    let t = items_for(theirs, theirs_tree, lang, "theirs")?;

    // If only some versions have imports we cannot tell where they belong.
    if b.has_imports != o.has_imports || b.has_imports != t.has_imports {
        return bail("imports exist in only some of the three versions");
    }
    // Whatever precedes the imports must be untouched on both sides.
    if prefix_texts(&b) != prefix_texts(&o) || prefix_texts(&b) != prefix_texts(&t) {
        return bail("header before the imports changed (package / directive / docstring)");
    }

    let merged_imports = merge_import_lists(&b.imports, &o.imports, &t.imports)?;
    let merged_body = merge_body_items(&b.body, &o.body, &t.body)?;

    let mut sections: Vec<String> = Vec::new();
    if !o.prefix.is_empty() {
        let texts: Vec<&str> = o.prefix.iter().map(|i| i.text.as_str()).collect();
        sections.push(texts.join("\n\n"));
    }
    if !merged_imports.is_empty() {
        sections.push(merged_imports.join("\n"));
    }
    if !merged_body.is_empty() {
        sections.push(merged_body.join("\n\n"));
    }

    if sections.is_empty() {
        Some(String::new())
    } else {
        Some(format!("{}\n", sections.join("\n\n")))
    }
}

/// A side that both removed and added keys may have *modified* an item in place
/// (e.g. `import { a }` -> `import { a, b }`). If the other side also changed
/// anything, combining the two would duplicate the item, so we refuse.
fn is_ambiguous_edit(
    base: &HashSet<&ItemKey>,
    ours: &HashSet<&ItemKey>,
    theirs: &HashSet<&ItemKey>,
) -> bool {
    let o_added = ours.difference(base).count();
    let o_removed = base.difference(ours).count();
    let t_added = theirs.difference(base).count();
    let t_removed = base.difference(theirs).count();
    let o_changed = o_added + o_removed > 0;
    let t_changed = t_added + t_removed > 0;
    (o_added > 0 && o_removed > 0 && t_changed) || (t_added > 0 && t_removed > 0 && o_changed)
}

fn other_keys(items: &[TopLevelItem]) -> HashSet<&ItemKey> {
    items
        .iter()
        .filter(|i| matches!(i.key, ItemKey::Other(_)))
        .map(|i| &i.key)
        .collect()
}

fn merge_import_lists(
    base: &[TopLevelItem],
    ours: &[TopLevelItem],
    theirs: &[TopLevelItem],
) -> Option<Vec<String>> {
    let base_set: HashSet<&ItemKey> = base.iter().map(|i| &i.key).collect();
    let ours_set: HashSet<&ItemKey> = ours.iter().map(|i| &i.key).collect();
    let theirs_set: HashSet<&ItemKey> = theirs.iter().map(|i| &i.key).collect();

    if is_ambiguous_edit(&base_set, &ours_set, &theirs_set) {
        return bail("an import was edited on one side while the other side also changed imports");
    }

    let mut out = Vec::new();
    let mut emitted: HashSet<&ItemKey> = HashSet::new();

    for item in ours {
        let deleted_in_theirs = base_set.contains(&item.key) && !theirs_set.contains(&item.key);
        if !deleted_in_theirs && emitted.insert(&item.key) {
            out.push(item.text.clone());
        }
    }

    for item in theirs {
        let is_new = !ours_set.contains(&item.key) && !base_set.contains(&item.key);
        if is_new && emitted.insert(&item.key) {
            out.push(item.text.clone());
        }
    }

    Some(out)
}

fn merge_body_items(
    base: &[TopLevelItem],
    ours: &[TopLevelItem],
    theirs: &[TopLevelItem],
) -> Option<Vec<String>> {
    // Unnamed statements (e.g. `app.listen(3000)`) are keyed by their text, so an
    // edit looks like remove+add. Refuse when both sides may have edited them.
    if is_ambiguous_edit(&other_keys(base), &other_keys(ours), &other_keys(theirs)) {
        return bail("an unnamed top-level statement was edited on one side while the other side also changed statements");
    }

    let base_map: HashMap<&ItemKey, &TopLevelItem> = base.iter().map(|i| (&i.key, i)).collect();
    let ours_map: HashMap<&ItemKey, &TopLevelItem> = ours.iter().map(|i| (&i.key, i)).collect();
    let theirs_map: HashMap<&ItemKey, &TopLevelItem> = theirs.iter().map(|i| (&i.key, i)).collect();

    let mut ordered_keys: Vec<&ItemKey> = ours.iter().map(|i| &i.key).collect();
    let ours_keys: HashSet<&ItemKey> = ordered_keys.iter().copied().collect();
    for item in theirs {
        if !ours_keys.contains(&item.key) {
            ordered_keys.push(&item.key);
        }
    }

    let mut out = Vec::new();

    for key in ordered_keys {
        let b = base_map.get(key).copied();
        let o = ours_map.get(key).copied();
        let t = theirs_map.get(key).copied();

        match (b, o, t) {
            (_, Some(ov), Some(tv)) if ov.text == tv.text => {
                out.push(ov.text.clone());
            }
            (Some(bv), Some(ov), None) if bv.text == ov.text => {}
            (Some(_), Some(_), None) => {
                return bail("a declaration was modified on one side and deleted on the other")
            }
            (Some(bv), None, Some(tv)) if bv.text == tv.text => {}
            (Some(_), None, Some(_)) => {
                return bail("a declaration was deleted on one side and modified on the other")
            }
            (None, Some(ov), None) => {
                out.push(ov.text.clone());
            }
            (None, None, Some(tv)) => {
                out.push(tv.text.clone());
            }
            (Some(bv), Some(ov), Some(tv)) if bv.text == ov.text => {
                out.push(tv.text.clone());
            }
            (Some(bv), Some(ov), Some(tv)) if bv.text == tv.text => {
                out.push(ov.text.clone());
            }
            (Some(bv), Some(ov), Some(tv)) => {
                let Ok(merged_decl) = diffy::merge(&bv.text, &ov.text, &tv.text) else {
                    return bail("the same declaration was edited in overlapping lines");
                };
                out.push(merged_decl);
            }
            _ => return bail("unexpected top-level shape"),
        }
    }

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ts_adjacent_imports_and_functions_merge_cleanly() {
        let base = "import { a } from './a';\n\nexport function baseFn() {\n  return 1;\n}\n";
        let ours = concat!(
            "import { a } from './a';\n",
            "import { b } from './b';\n\n",
            "export function baseFn() {\n  return 1;\n}\n\n",
            "export function fromOurs() {\n  return 2;\n}\n",
        );
        let theirs = concat!(
            "import { a } from './a';\n",
            "import { c } from './c';\n\n",
            "export function baseFn() {\n  return 1;\n}\n\n",
            "export function fromTheirs() {\n  return 3;\n}\n",
        );

        let merged = try_ast_merge(base, ours, theirs, Some(Path::new("app.ts")))
            .expect("AST merge should resolve adjacent imports and functions");

        assert!(merged.contains("import { b } from './b';"));
        assert!(merged.contains("import { c } from './c';"));
        assert!(merged.contains("export function fromOurs()"));
        assert!(merged.contains("export function fromTheirs()"));
    }

    #[test]
    fn test_python_imports_and_functions_merge_cleanly() {
        let base = "import os\n\ndef hello():\n    return 'hi'\n";
        let ours = concat!(
            "import os\nimport sys\n\n",
            "def hello():\n    return 'hi'\n\n",
            "def foo():\n    return 1\n",
        );
        let theirs = concat!(
            "import os\nimport json\n\n",
            "def hello():\n    return 'hi'\n\n",
            "def bar():\n    return 2\n",
        );

        let merged = try_ast_merge(base, ours, theirs, Some(Path::new("main.py")))
            .expect("Python AST merge should succeed");

        assert!(merged.contains("import sys"));
        assert!(merged.contains("import json"));
        assert!(merged.contains("def foo():"));
        assert!(merged.contains("def bar():"));
    }

    #[test]
    fn test_json_package_dependencies_merge_cleanly() {
        let base =
            "{\n  \"name\": \"demo\",\n  \"dependencies\": {\n    \"react\": \"^18.0.0\"\n  }\n}\n";
        let ours = "{\n  \"name\": \"demo\",\n  \"dependencies\": {\n    \"react\": \"^18.0.0\",\n    \"axios\": \"^1.7.0\"\n  }\n}\n";
        let theirs = "{\n  \"name\": \"demo\",\n  \"dependencies\": {\n    \"react\": \"^18.0.0\",\n    \"zod\": \"^3.23.0\"\n  }\n}\n";

        let merged = try_ast_merge(base, ours, theirs, Some(Path::new("package.json")))
            .expect("JSON AST merge should resolve concurrent dependency additions");

        assert!(merged.contains("\"axios\": \"^1.7.0\""));
        assert!(merged.contains("\"zod\": \"^3.23.0\""));
        assert!(merged.contains("\"react\": \"^18.0.0\""));
    }

    #[test]
    fn test_json_same_key_conflict_falls_back() {
        let base = "{\n  \"version\": \"1.0.0\"\n}\n";
        let ours = "{\n  \"version\": \"1.1.0\"\n}\n";
        let theirs = "{\n  \"version\": \"2.0.0\"\n}\n";

        assert!(try_ast_merge(base, ours, theirs, Some(Path::new("package.json"))).is_none());
    }

    #[test]
    fn test_rust_use_and_functions_merge_cleanly() {
        let base = "use std::fs;\n\nfn base() {}\n";
        let ours = "use std::fs;\nuse std::io;\n\nfn base() {}\n\nfn a() {}\n";
        let theirs = "use std::fs;\nuse std::path::Path;\n\nfn base() {}\n\nfn b() {}\n";

        let merged = try_ast_merge(base, ours, theirs, Some(Path::new("lib.rs")))
            .expect("Rust AST merge should succeed");

        assert!(merged.contains("use std::io;"));
        assert!(merged.contains("use std::path::Path;"));
        assert!(merged.contains("fn a() {}"));
        assert!(merged.contains("fn b() {}"));
    }

    #[test]
    fn test_go_package_clause_stays_before_imports() {
        let base = "package main\n\nimport \"fmt\"\n\nfunc main() {}\n";
        let ours =
            "package main\n\nimport \"fmt\"\nimport \"os\"\n\nfunc main() {}\n\nfunc a() {}\n";
        let theirs =
            "package main\n\nimport \"fmt\"\nimport \"io\"\n\nfunc main() {}\n\nfunc b() {}\n";

        let merged = try_ast_merge(base, ours, theirs, Some(Path::new("main.go")))
            .expect("Go merge of separate imports should succeed");

        assert!(merged.starts_with("package main"));
        assert!(merged.contains("import \"os\""));
        assert!(merged.contains("import \"io\""));
        assert!(merged.contains("func a()"));
        assert!(merged.contains("func b()"));
    }

    #[test]
    fn test_go_grouped_import_edited_by_both_falls_back() {
        let base = "package main\n\nimport (\n\t\"fmt\"\n)\n\nfunc main() {}\n";
        let ours = "package main\n\nimport (\n\t\"fmt\"\n\t\"os\"\n)\n\nfunc main() {}\n";
        let theirs = "package main\n\nimport (\n\t\"fmt\"\n\t\"io\"\n)\n\nfunc main() {}\n";

        assert!(try_ast_merge(base, ours, theirs, Some(Path::new("main.go"))).is_none());
    }

    #[test]
    fn test_use_client_directive_stays_first() {
        let base = "'use client';\n\nimport { a } from './a';\n\nexport function f() {}\n";
        let ours = "'use client';\n\nimport { a } from './a';\nimport { b } from './b';\n\nexport function f() {}\n\nexport function g() {}\n";
        let theirs = "'use client';\n\nimport { a } from './a';\nimport { c } from './c';\n\nexport function f() {}\n\nexport function h() {}\n";

        let merged = try_ast_merge(base, ours, theirs, Some(Path::new("page.tsx")))
            .expect("directive prefix should be preserved");

        assert!(merged.starts_with("'use client';"));
        assert!(merged.contains("import { b }"));
        assert!(merged.contains("import { c }"));
    }

    #[test]
    fn test_python_docstring_stays_first() {
        let base = "\"\"\"doc\"\"\"\n\nimport os\n\ndef hello():\n    return 1\n";
        let ours = "\"\"\"doc\"\"\"\n\nimport os\nimport sys\n\ndef hello():\n    return 1\n\ndef foo():\n    return 2\n";
        let theirs = "\"\"\"doc\"\"\"\n\nimport os\nimport json\n\ndef hello():\n    return 1\n\ndef bar():\n    return 3\n";

        let merged = try_ast_merge(base, ours, theirs, Some(Path::new("m.py")))
            .expect("docstring prefix should be preserved");

        assert!(merged.starts_with("\"\"\"doc\"\"\""));
        assert!(merged.contains("import sys"));
        assert!(merged.contains("import json"));
    }

    #[test]
    fn test_import_after_code_falls_back() {
        let base = "import { a } from './a';\n\nconst x = 1;\n";
        let ours = "import { a } from './a';\n\nconst x = 1;\nimport { b } from './b';\n";
        let theirs = "import { a } from './a';\nimport { c } from './c';\n\nconst x = 1;\n";

        assert!(try_ast_merge(base, ours, theirs, Some(Path::new("a.ts"))).is_none());
    }

    #[test]
    fn test_import_modified_by_both_sides_falls_back() {
        let base = "import { a } from 'x';\n";
        let ours = "import { a, b } from 'x';\n";
        let theirs = "import { a, c } from 'x';\n";

        assert!(try_ast_merge(base, ours, theirs, Some(Path::new("a.ts"))).is_none());
    }

    #[test]
    fn test_unnamed_statement_edited_by_both_sides_falls_back() {
        let base = "import { a } from './a';\n\napp.listen(3000);\n";
        let ours = "import { a } from './a';\n\napp.listen(4000);\n";
        let theirs = "import { a } from './a';\n\napp.listen(5000);\n";

        assert!(try_ast_merge(base, ours, theirs, Some(Path::new("server.ts"))).is_none());
    }

    #[test]
    fn test_json_with_comments_falls_back() {
        let base = "{\n  // keep me\n  \"a\": 1\n}\n";
        let ours = "{\n  // keep me\n  \"a\": 1,\n  \"b\": 2\n}\n";
        let theirs = "{\n  // keep me\n  \"a\": 1,\n  \"c\": 3\n}\n";

        assert!(try_ast_merge(base, ours, theirs, Some(Path::new("tsconfig.json"))).is_none());
    }

    #[test]
    fn test_json_non_two_space_indent_falls_back() {
        let base = "{\n\t\"a\": 1\n}\n";
        let ours = "{\n\t\"a\": 1,\n\t\"b\": 2\n}\n";
        let theirs = "{\n\t\"a\": 1,\n\t\"c\": 3\n}\n";
        assert!(try_ast_merge(base, ours, theirs, Some(Path::new("a.json"))).is_none());

        let base4 = "{\n    \"a\": 1\n}\n";
        let ours4 = "{\n    \"a\": 1,\n    \"b\": 2\n}\n";
        let theirs4 = "{\n    \"a\": 1,\n    \"c\": 3\n}\n";
        assert!(try_ast_merge(base4, ours4, theirs4, Some(Path::new("a.json"))).is_none());
    }
}
