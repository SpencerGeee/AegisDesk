//! AST-aware chunking (FR-A2): tree-sitter for TS/TSX, JS, Python, Rust; 120-line windows (20 overlap) otherwise.
use crate::db::project_repo::NewChunk;
use sha2::{Digest, Sha256};
use tree_sitter::{Language, Node, Parser};

pub const WINDOW: usize = 120;
pub const OVERLAP: usize = 20;
const MAX_SYMBOL_LINES: usize = 150;

pub fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn language_for(path: &str) -> Option<(&'static str, Language)> {
    let ext = path.rsplit('.').next()?.to_lowercase();
    Some(match ext.as_str() {
        "ts" | "mts" | "cts" => ("typescript", tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
        "tsx" => ("typescript", tree_sitter_typescript::LANGUAGE_TSX.into()),
        "js" | "jsx" | "mjs" | "cjs" => ("javascript", tree_sitter_javascript::LANGUAGE.into()),
        "py" => ("python", tree_sitter_python::LANGUAGE.into()),
        "rs" => ("rust", tree_sitter_rust::LANGUAGE.into()),
        _ => return None,
    })
}

/// Files that are pure noise for retrieval.
pub fn skip_file(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_lowercase();
    matches!(name.as_str(), "pnpm-lock.yaml" | "package-lock.json" | "yarn.lock" | "cargo.lock" | "poetry.lock" | "uv.lock")
        || name.ends_with(".min.js")
        || name.ends_with(".map")
        || name.ends_with(".svg")
}

fn symbol_kind(kind: &str, lang: &str) -> Option<&'static str> {
    Some(match (lang, kind) {
        (_, "function_item" | "function_declaration" | "function_definition" | "generator_function_declaration") => "function",
        (_, "method_definition") => "method",
        (_, "class_declaration" | "abstract_class_declaration" | "class_definition") => "class",
        ("rust", "struct_item") => "struct",
        ("rust", "enum_item") | (_, "enum_declaration") => "enum",
        ("rust", "trait_item") => "trait",
        ("rust", "impl_item") => "impl",
        ("rust", "mod_item") => "module",
        ("rust", "macro_definition") => "macro",
        ("rust", "const_item" | "static_item" | "type_item") => "const",
        (_, "interface_declaration") => "interface",
        (_, "type_alias_declaration") => "type",
        (_, "lexical_declaration") => "const",
        _ => return None,
    })
}

fn text<'a>(n: Node, src: &'a str) -> &'a str {
    src.get(n.byte_range()).unwrap_or_default()
}

fn symbol_name(n: Node, src: &str) -> Option<String> {
    if let Some(name) = n.child_by_field_name("name") {
        return Some(text(name, src).to_string());
    }
    match n.kind() {
        "impl_item" => {
            let ty = text(n.child_by_field_name("type")?, src);
            Some(match n.child_by_field_name("trait") {
                Some(t) => format!("impl {} for {ty}", text(t, src)),
                None => ty.to_string(),
            })
        }
        "lexical_declaration" => {
            let mut c = n.walk();
            let decl = n.named_children(&mut c).find(|c| c.kind() == "variable_declarator")?;
            Some(text(decl.child_by_field_name("name")?, src).to_string())
        }
        _ => None,
    }
}

struct Ctx<'a> {
    src: &'a str,
    lang: &'static str,
    path: &'a str,
    out: Vec<NewChunk>,
}

impl Ctx<'_> {
    fn visit(&mut self, n: Node, parent: Option<&str>) {
        // unwrap wrappers: export_statement / decorated_definition
        if matches!(n.kind(), "export_statement" | "decorated_definition") {
            let inner = n.child_by_field_name("declaration").or_else(|| n.child_by_field_name("definition"));
            if let Some(inner) = inner {
                if symbol_kind(inner.kind(), self.lang).is_some() {
                    return self.emit(n, inner, parent);
                }
            }
            return;
        }
        if symbol_kind(n.kind(), self.lang).is_some() {
            self.emit(n, n, parent);
        }
    }

    /// `span` is the node whose text we store (incl. export/decorators), `decl` the declaration itself.
    fn emit(&mut self, span: Node, decl: Node, parent: Option<&str>) {
        let lines = span.end_position().row - span.start_position().row + 1;
        let name = symbol_name(decl, self.src);
        let mut kind = symbol_kind(decl.kind(), self.lang).unwrap_or("symbol");
        if kind == "const" && self.lang != "rust" {
            let body = text(decl, self.src);
            if name.as_deref().is_some_and(|n| n.starts_with(char::is_uppercase)) && (body.contains("=>") || body.contains("function")) {
                kind = "component";
            }
        }
        let full = match (parent, &name) {
            (Some(p), Some(n)) => Some(format!("{p}::{n}")),
            (_, n) => n.clone(),
        };
        // Oversized containers: descend into their body members instead of one giant chunk.
        if lines > MAX_SYMBOL_LINES && matches!(kind, "class" | "impl" | "trait" | "module") {
            if let Some(body) = decl.child_by_field_name("body") {
                let before = self.out.len();
                let mut c = body.walk();
                for child in body.named_children(&mut c) {
                    self.visit(child, full.as_deref());
                }
                if self.out.len() > before {
                    return;
                }
            }
        }
        let content = text(span, self.src).to_string();
        self.out.push(NewChunk {
            source_type: "code",
            file_path: self.path.to_string(),
            language: Some(self.lang.to_string()),
            symbol_name: full,
            symbol_kind: Some(kind.to_string()),
            start_line: span.start_position().row as i64 + 1,
            end_line: span.end_position().row as i64 + 1,
            content_hash: sha256_hex(&content),
            content,
        });
    }
}

pub fn window_chunks(path: &str, src: &str, source_type: &'static str) -> Vec<NewChunk> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = vec![];
    let mut start = 0;
    while start < lines.len() {
        let end = (start + WINDOW).min(lines.len());
        let content = lines[start..end].join("\n");
        if !content.trim().is_empty() {
            out.push(NewChunk {
                source_type,
                file_path: path.to_string(),
                language: Some("text".into()),
                symbol_name: Some(path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()),
                symbol_kind: Some("window".into()),
                start_line: start as i64 + 1,
                end_line: end as i64,
                content_hash: sha256_hex(&content),
                content,
            });
        }
        if end == lines.len() {
            break;
        }
        start = end - OVERLAP;
    }
    out
}

pub fn chunk_file(path: &str, src: &str) -> Vec<NewChunk> {
    let Some((lang, language)) = language_for(path) else {
        return window_chunks(path, src, if path.ends_with(".md") { "doc" } else { "code" });
    };
    let mut parser = Parser::new();
    if parser.set_language(&language).is_err() {
        return window_chunks(path, src, "code");
    }
    let Some(tree) = parser.parse(src, None) else {
        return window_chunks(path, src, "code");
    };
    let mut ctx = Ctx { src, lang, path, out: vec![] };
    let root = tree.root_node();
    let mut c = root.walk();
    for child in root.named_children(&mut c) {
        ctx.visit(child, None);
    }
    if ctx.out.is_empty() {
        let mut w = window_chunks(path, src, "code");
        w.iter_mut().for_each(|c| c.language = Some(lang.into()));
        return w;
    }
    ctx.out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_symbols() {
        let src = "struct A { x: i32 }\nimpl A {\n    fn go(&self) {}\n}\nfn main() {}\n";
        let c = chunk_file("a.rs", src);
        let names: Vec<_> = c.iter().map(|c| (c.symbol_name.clone().unwrap(), c.symbol_kind.clone().unwrap())).collect();
        assert!(names.contains(&("A".into(), "struct".into())));
        assert!(names.contains(&("A".into(), "impl".into())));
        assert!(names.contains(&("main".into(), "function".into())));
        assert_eq!(c[2].start_line, 5);
    }

    #[test]
    fn tsx_component_and_python() {
        let ts = "import x from 'y';\nexport const Button = () => <b/>;\nexport function helper(a: number) { return a; }\nclass K { m() {} }\n";
        let c = chunk_file("a.tsx", ts);
        assert!(c.iter().any(|c| c.symbol_name.as_deref() == Some("Button") && c.symbol_kind.as_deref() == Some("component")));
        assert!(c.iter().any(|c| c.symbol_name.as_deref() == Some("helper")));
        let py = "@dec\ndef f(x):\n    return x\n\nclass C:\n    def m(self): pass\n";
        let p = chunk_file("a.py", py);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].start_line, 1);
    }

    #[test]
    fn windows_overlap() {
        let src: String = (0..250).map(|i| format!("line {i}\n")).collect();
        let w = window_chunks("a.yaml", &src, "code");
        assert_eq!(w.len(), 3);
        assert_eq!(w[1].start_line, 101);
    }
}
