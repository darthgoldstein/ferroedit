//! `rewriteRelativeImportExtensions`: a relative specifier that names a TypeScript file names
//! the JavaScript written for it, and what `import()` is given that is not one is rewritten as
//! the program runs.

use ferroedit_ts_syntax::ast::NodeId;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::helpers as h;
use super::Options;
use crate::factory::{visit_each_child, Factory, Visited, Visitor};
use crate::node::SYNTHESIZED;

const JSX_PRESERVE: u32 = 1;
const SYSTEM: u32 = 4;
const ES2015_MODULE: u32 = 5;

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// The extension a file written for `name` has, where `name` is a relative path to a
/// TypeScript file.
fn rewritten(name: &str, jsx: u32) -> Option<String> {
    let relative = name == "." || name == ".." || ["./", "../", ".\\", "..\\"].iter().any(|p| name.starts_with(p));
    if !relative {
        return None;
    }
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let declaration = [".d.ts", ".d.mts", ".d.cts"].iter().any(|e| name.ends_with(e)) || base.ends_with(".ts") && base.contains(".d.");
    if declaration {
        return None;
    }
    let extension = [".ts", ".tsx", ".mts", ".cts"].into_iter().find(|e| name.ends_with(e))?;
    let output = match extension {
        ".tsx" if jsx == JSX_PRESERVE => ".jsx",
        ".mts" => ".mjs",
        ".cts" => ".cjs",
        _ => ".js",
    };
    Some(format!("{}{output}", &name[..name.len() - extension.len()]))
}

/// `rewriteModuleSpecifier`: the specifier to write, which is `specifier` itself where nothing
/// is rewritten.
pub fn specifier(f: &mut Factory, options: &Options, specifier: NodeId) -> NodeId {
    if !options.rewrite_import_extensions || specifier == 0 || f.tree.kind(specifier) != k::STRING_LITERAL {
        return specifier;
    }
    let Some(new) = rewritten(&String::from_utf16_lossy(f.tree.text(specifier)), options.jsx) else {
        return specifier;
    };
    let literal = f.string(&units(&new));
    f.range_of(literal, specifier);
    f.set_original(literal, specifier);
    literal
}

struct Calls<'a> {
    f: &'a mut Factory,
    options: &'a Options,
    /// Whether `require` calls are rewritten too, as in a JavaScript file.
    require: bool,
    /// Whether the visit is inside a made node with no place in the source. The compiler looks
    /// for the calls by their place in the text, and finds none in there.
    hidden: bool,
}

impl Visitor for Calls<'_> {
    fn factory(&mut self) -> &mut Factory {
        self.f
    }

    fn visit(&mut self, n: NodeId) -> Visited {
        let outer = self.hidden;
        self.hidden |= self.f.tree.node(n).pos == SYNTHESIZED;
        let hidden = self.hidden;
        let new = visit_each_child(self, n);
        self.hidden = outer;
        if hidden || self.f.tree.kind(new) != k::CALL_EXPRESSION {
            return Visited::One(new);
        }
        let callee = self.f.tree.child(new, F::Expression);
        let import = self.f.tree.kind(callee) == k::IMPORT_KEYWORD;
        let arguments = self.f.tree.elements(new, F::Arguments).to_vec();
        let require = self.require
            && self.f.tree.kind(callee) == k::IDENTIFIER
            && self.f.tree.text(callee) == units("require")
            && arguments.len() == 1;
        let Some(&first) = arguments.first().filter(|_| import || require) else {
            return Visited::One(new);
        };
        let kind = self.f.tree.kind(first);
        let literal = matches!(kind, k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL);
        if literal && rewritten(&String::from_utf16_lossy(self.f.tree.text(first)), self.options.jsx).is_none() {
            return Visited::One(new);
        }
        // Only a string literal is rewritten here. A template that says the same is left as
        // it is where the call stays a call, and rewritten as the program runs where it is
        // made a `require`.
        let kept = self.options.module >= ES2015_MODULE || matches!(self.options.module_option, 100..=199 | 200);
        let replaced = if kind == k::STRING_LITERAL || literal && kept {
            specifier(self.f, self.options, first)
        } else {
            self.f.helper(u8::MAX, h::REWRITE_RELATIVE_IMPORT_EXTENSION);
            self.f.late_helpers.insert(h::REWRITE_RELATIVE_IMPORT_EXTENSION);
            let name = self.f.helper_name("__rewriteRelativeImportExtension");
            let mut passed = vec![first];
            if self.options.jsx == JSX_PRESERVE {
                passed.push(self.f.token(k::TRUE_KEYWORD));
            }
            let passed = self.f.list(passed);
            self.f.make(k::CALL_EXPRESSION, &[(F::Expression, name), (F::Arguments, passed)])
        };
        if replaced == first {
            return Visited::One(new);
        }
        let mut all = arguments;
        all[0] = replaced;
        let list = self.f.tree.list(new, F::Arguments).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(all, list.0, list.1);
        Visited::One(self.f.update(new, &[(F::Arguments, slot), (F::TypeArguments, 0)]))
    }
}

/// What the module transforms of a file rewrite: its `import()` and `require` calls, and for
/// ECMAScript modules the specifiers of its declarations. `require` of an `import` or
/// re-export is rewritten where it is written.
pub fn transform(f: &mut Factory, options: &Options, external: bool) {
    let esm = options.module >= ES2015_MODULE;
    if !options.rewrite_import_extensions || f.tree.is_declaration_file || options.module == SYSTEM || esm && !external && !options.isolated_modules {
        return;
    }
    let name = String::from_utf16_lossy(&options.file_name).to_ascii_lowercase();
    let require = [".js", ".jsx", ".mjs", ".cjs"].iter().any(|e| name.ends_with(e));
    let mut calls = Calls { f, options, require, hidden: false };
    let root = calls.f.tree.root;
    let new = visit_each_child(&mut calls, root);
    calls.f.tree.root = new;
    if !esm {
        return;
    }
    let statements = f.tree.elements(new, F::Statements).to_vec();
    let mut changed = false;
    let mut out = Vec::with_capacity(statements.len());
    for statement in statements {
        let kind = f.tree.kind(statement);
        let updated = match kind {
            k::IMPORT_DECLARATION | k::EXPORT_DECLARATION => {
                let written = f.tree.child(statement, F::ModuleSpecifier);
                let new = specifier(f, options, written);
                f.update(statement, &[(F::ModuleSpecifier, new)])
            }
            k::IMPORT_EQUALS_DECLARATION => {
                let reference = f.tree.child(statement, F::ModuleReference);
                if f.tree.kind(reference) == k::EXTERNAL_MODULE_REFERENCE {
                    let written = f.tree.child(reference, F::Expression);
                    let new = specifier(f, options, written);
                    let reference = f.update(reference, &[(F::Expression, new)]);
                    f.update(statement, &[(F::ModuleReference, reference)])
                } else {
                    statement
                }
            }
            _ => statement,
        };
        changed |= updated != statement;
        out.push(updated);
    }
    if changed {
        let list = f.tree.list(new, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = f.list_at(out, list.0, list.1);
        f.tree.root = f.update(new, &[(F::Statements, slot)]);
    }
}
