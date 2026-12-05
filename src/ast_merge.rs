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
    let path = file_path?;
    let lang = SupportedLang::from_path(path)?;

    let base_tree = parse_source(base, lang)?;
    let ours_tree = parse_source(ours, lang)?;
    let theirs_tree = parse_source(theirs, lang)?;

    if lang == SupportedLang::Json {
        return merge_json_trees(base, &base_tree, ours, &ours_tree, theirs, &theirs_tree);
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

fn merge_code_trees(
    lang: SupportedLang,
    base: &str,
    base_tree: &Tree,
    ours: &str,
    ours_tree: &Tree,
    theirs: &str,
    theirs_tree: &Tree,
) -> Option<String> {
    let base_items = extract_top_level_items(base, base_tree, lang)?;
    let ours_items = extract_top_level_items(ours, ours_tree, lang)?;
    let theirs_items = extract_top_level_items(theirs, theirs_tree, lang)?;

    let (base_imports, base_body): (Vec<_>, Vec<_>) =
        base_items.into_iter().partition(|i| i.is_import);
    let (ours_imports, ours_body): (Vec<_>, Vec<_>) =
        ours_items.into_iter().partition(|i| i.is_import);
    let (theirs_imports, theirs_body): (Vec<_>, Vec<_>) =
        theirs_items.into_iter().partition(|i| i.is_import);

    let merged_imports = merge_import_lists(&base_imports, &ours_imports, &theirs_imports);
    let merged_body = merge_body_items(&base_body, &ours_body, &theirs_body)?;

    let mut sections: Vec<String> = Vec::new();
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

fn merge_import_lists(
    base: &[TopLevelItem],
    ours: &[TopLevelItem],
    theirs: &[TopLevelItem],
) -> Vec<String> {
    let base_set: HashSet<&ItemKey> = base.iter().map(|i| &i.key).collect();
    let ours_set: HashSet<&ItemKey> = ours.iter().map(|i| &i.key).collect();
    let theirs_set: HashSet<&ItemKey> = theirs.iter().map(|i| &i.key).collect();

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

    out
}

fn merge_body_items(
    base: &[TopLevelItem],
    ours: &[TopLevelItem],
    theirs: &[TopLevelItem],
) -> Option<Vec<String>> {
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
            (Some(_), Some(_), None) => return None,
            (Some(bv), None, Some(tv)) if bv.text == tv.text => {}
            (Some(_), None, Some(_)) => return None,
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
                let merged_decl = diffy::merge(&bv.text, &ov.text, &tv.text).ok()?;
                out.push(merged_decl);
            }
            _ => return None,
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
}
