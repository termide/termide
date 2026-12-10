//! Generates the `Translation` trait's declarations and their
//! `RuntimeTranslation` bodies from `i18n/en.toml`, so a new UI string needs
//! only dictionary entries.
//!
//! - A `[strings]` key `k` becomes `fn k(&self) -> &str`.
//! - A `[formats]` key `k` becomes `fn k(&self, ...) -> String`, taking one
//!   `&str` argument per `{placeholder}` of the English template, in the order
//!   they first appear, named after them.
//! - `[signatures]` overrides that: `k = "count: usize, files: &str"` lists
//!   the arguments in order; `name: Type as placeholder` fills a placeholder
//!   whose name cannot be the argument's (`type`). Non-`&str` arguments are
//!   rendered with `to_string()`. `k = "manual"` generates nothing: the
//!   method is written by hand in `lib.rs` and `runtime.rs` (it pluralizes,
//!   or returns an owned string).
//! - `##` comment lines directly above a key become the method's doc comment.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

const DICTIONARY: &str = "i18n/en.toml";

struct Method {
    key: String,
    docs: Vec<String>,
    /// `None` for a `[strings]` key.
    params: Option<Vec<Param>>,
}

struct Param {
    name: String,
    ty: String,
    placeholder: String,
}

fn main() {
    println!("cargo:rerun-if-changed={DICTIONARY}");
    println!("cargo:rerun-if-changed=build.rs");
    let source = std::fs::read_to_string(DICTIONARY).expect("read en.toml");
    let methods = methods(&source);

    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    write(
        &Path::new(&out).join("translation_trait.rs"),
        &trait_macro(&methods),
    );
    write(
        &Path::new(&out).join("translation_runtime.rs"),
        &impl_macro(&methods),
    );
}

fn write(path: &Path, content: &str) {
    if std::fs::read_to_string(path).ok().as_deref() != Some(content) {
        std::fs::write(path, content).expect("write generated translation code");
    }
}

fn methods(source: &str) -> Vec<Method> {
    let table: toml::Table = source.parse().expect("en.toml is valid TOML");
    let section = |name: &str| -> toml::Table {
        table
            .get(name)
            .and_then(|v| v.as_table())
            .cloned()
            .unwrap_or_default()
    };
    let (strings, formats, signatures) = (
        section("strings"),
        section("formats"),
        section("signatures"),
    );
    let mut docs = doc_comments(source);

    for key in signatures.keys() {
        assert!(
            strings.contains_key(key) || formats.contains_key(key),
            "[signatures] {key} is neither in [strings] nor in [formats]"
        );
    }
    let signature = |key: &str| signatures.get(key).map(|v| v.as_str().expect("string"));

    let mut methods = Vec::new();
    for (key, value) in &strings {
        let doc = docs.remove(key).unwrap_or_default();
        match signature(key) {
            Some("manual") => assert!(doc.is_empty(), "{key} is manual: document it in lib.rs"),
            Some(other) => panic!("[signatures] {key} = {other:?}: a [strings] key takes none"),
            None => {
                value.as_str().expect("[strings] values are strings");
                methods.push(Method {
                    key: key.clone(),
                    docs: doc,
                    params: None,
                });
            }
        }
    }
    for (key, value) in &formats {
        let doc = docs.remove(key).unwrap_or_default();
        let template = value.as_str().expect("[formats] values are strings");
        let placeholders = placeholders(template);
        let params = match signature(key) {
            Some("manual") => {
                assert!(doc.is_empty(), "{key} is manual: document it in lib.rs");
                continue;
            }
            Some(signature) => parse_signature(key, signature),
            None => placeholders
                .iter()
                .map(|p| Param {
                    name: p.clone(),
                    ty: "&str".into(),
                    placeholder: p.clone(),
                })
                .collect(),
        };
        let filled: BTreeSet<_> = params.iter().map(|p| p.placeholder.clone()).collect();
        let used: BTreeSet<_> = placeholders.into_iter().collect();
        assert_eq!(
            filled, used,
            "{key}: the signature fills {filled:?}, the English template has {used:?}"
        );
        methods.push(Method {
            key: key.clone(),
            docs: doc,
            params: Some(params),
        });
    }
    if let Some(key) = docs.keys().next() {
        panic!("## doc comment above {key}, which is not in [strings] or [formats]");
    }
    methods
}

/// `##` lines directly above a `key = ...` line, by key.
fn doc_comments(source: &str) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut docs = std::collections::BTreeMap::new();
    let mut pending: Vec<String> = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim_start();
        if let Some(doc) = trimmed.strip_prefix("##") {
            pending.push(doc.to_string());
            continue;
        }
        if !pending.is_empty() {
            let key = trimmed.split('=').next().unwrap_or_default().trim();
            assert!(
                !key.is_empty() && trimmed.contains('=') && !trimmed.starts_with('#'),
                "## doc comment not directly above a key: {line:?}"
            );
            docs.insert(key.to_string(), std::mem::take(&mut pending));
        }
    }
    docs
}

/// The `{name}`s of a template, in the order they first appear.
fn placeholders(template: &str) -> Vec<String> {
    let mut found = Vec::new();
    for part in template.split('{').skip(1) {
        if let Some((name, _)) = part.split_once('}') {
            if !found.iter().any(|f| f == name) {
                found.push(name.to_string());
            }
        }
    }
    found
}

fn parse_signature(key: &str, signature: &str) -> Vec<Param> {
    signature
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (name, rest) = part
                .split_once(':')
                .unwrap_or_else(|| panic!("[signatures] {key}: {part:?} is not `name: Type`"));
            let (ty, placeholder) = match rest.split_once(" as ") {
                Some((ty, placeholder)) => (ty.trim(), placeholder.trim()),
                None => (rest.trim(), name.trim()),
            };
            Param {
                name: name.trim().to_string(),
                ty: ty.to_string(),
                placeholder: placeholder.to_string(),
            }
        })
        .collect()
}

fn doc_attrs(out: &mut String, docs: &[String]) {
    for line in docs {
        writeln!(out, "        #[doc = {line:?}]").expect("writing to a String cannot fail");
    }
}

fn arguments(params: &[Param]) -> String {
    params
        .iter()
        .map(|p| format!(", {}: {}", p.name, p.ty))
        .collect()
}

fn trait_macro(methods: &[Method]) -> String {
    let mut out = String::from(
        "// Generated by build.rs from i18n/en.toml; do not edit.\n\
         macro_rules! generated_translation_methods {\n    () => {\n",
    );
    for m in methods {
        doc_attrs(&mut out, &m.docs);
        match &m.params {
            None => writeln!(out, "        fn {}(&self) -> &str;", m.key),
            Some(params) => writeln!(
                out,
                "        fn {}(&self{}) -> String;",
                m.key,
                arguments(params)
            ),
        }
        .expect("writing to a String cannot fail");
    }
    out.push_str("    };\n}\n");
    out
}

fn impl_macro(methods: &[Method]) -> String {
    let mut out = String::from(
        "// Generated by build.rs from i18n/en.toml; do not edit.\n\
         macro_rules! generated_runtime_methods {\n    () => {\n",
    );
    for m in methods {
        match &m.params {
            None => writeln!(
                out,
                "        fn {0}(&self) -> &str {{\n            self.get_string(\"{0}\")\n        }}",
                m.key
            ),
            Some(params) => {
                let pairs: Vec<String> = params
                    .iter()
                    .map(|p| {
                        if p.ty == "&str" {
                            format!("(\"{}\", {})", p.placeholder, p.name)
                        } else {
                            format!("(\"{}\", &{}.to_string())", p.placeholder, p.name)
                        }
                    })
                    .collect();
                writeln!(
                    out,
                    "        fn {0}(&self{1}) -> String {{\n            self.format(\"{0}\", &[{2}])\n        }}",
                    m.key,
                    arguments(params),
                    pairs.join(", ")
                )
            }
        }
        .expect("writing to a String cannot fail");
    }
    out.push_str("    };\n}\n");
    out
}
