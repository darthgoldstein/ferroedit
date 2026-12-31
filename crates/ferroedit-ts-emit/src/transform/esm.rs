//! `transformECMAScriptModule`

use ferroedit_ts_syntax::ast::{bits, flags, NodeId, Tree, FORCED_MODULE};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::Options;
use crate::factory::Factory;
use crate::node::Substitutions;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// `isExternalModuleIndicator` for a statement.
fn indicates_module(f: &Factory, n: u32) -> bool {
    matches!(f.tree.kind(n), k::IMPORT_DECLARATION | k::EXPORT_ASSIGNMENT | k::EXPORT_DECLARATION)
        || f.tree.elements(n, F::Modifiers).iter().any(|&m| f.tree.kind(m) == k::EXPORT_KEYWORD)
        || f.tree.kind(n) == k::IMPORT_EQUALS_DECLARATION && f.tree.kind(f.tree.child(n, F::ModuleReference)) == k::EXTERNAL_MODULE_REFERENCE
}

fn namespace_export(f: &mut Factory, n: u32) -> Vec<u32> {
    if f.tree.kind(n) != k::EXPORT_DECLARATION {
        return vec![n];
    }
    let (clause, module) = (f.tree.child(n, F::ExportClause), f.tree.child(n, F::ModuleSpecifier));
    if clause == 0 || module == 0 || f.tree.kind(clause) != k::NAMESPACE_EXPORT {
        return vec![n];
    }
    let name = f.tree.child(clause, F::Name);
    let text = f.tree.text(name).to_vec();
    let mut generated = Vec::new();
    for i in 1.. {
        generated = [text.clone(), format!("_{i}").encode_utf16().collect()].concat();
        if f.tree.atoms.find(&generated).is_none() {
            break;
        }
    }
    let local = f.identifier(&generated);
    let bindings = f.make(k::NAMESPACE_IMPORT, &[(F::Name, local)]);
    let import_clause = f.make(k::IMPORT_CLAUSE, &[(F::NamedBindings, bindings)]);
    let attributes = f.tree.child(n, F::Attributes);
    let import = f.make(k::IMPORT_DECLARATION, &[(F::ImportClause, import_clause), (F::ModuleSpecifier, module), (F::Attributes, attributes)]);
    f.set_original(import, clause);
    let value = f.identifier(&generated);
    let export = if text == "default".encode_utf16().collect::<Vec<u16>>() {
        f.make(k::EXPORT_ASSIGNMENT, &[(F::Expression, value)])
    } else {
        let specifier = f.make(k::EXPORT_SPECIFIER, &[(F::PropertyName, value), (F::Name, name)]);
        let elements = f.list(vec![specifier]);
        let exports = f.make(k::NAMED_EXPORTS, &[(F::Elements, elements)]);
        f.make(k::EXPORT_DECLARATION, &[(F::ExportClause, exports)])
    };
    f.set_original(export, n);
    vec![import, export]
}

/// `_createRequire`, or `_createRequire_1` where the file has that name (`Optimistic`).
fn optimistic_identifier(f: &mut Factory, base: &str) -> u32 {
    let mut name: Vec<u16> = base.encode_utf16().collect();
    for i in 1.. {
        // The source's names that start with two underscores are kept with one more.
        let escaped: Vec<u16> = wide("_").into_iter().chain(name.iter().copied()).collect();
        if f.tree.atoms.find(&name).is_none() && !(name.starts_with(&wide("__")) && f.tree.atoms.find(&escaped).is_some()) {
            break;
        }
        name = format!("{base}_{i}").encode_utf16().collect();
    }
    f.identifier(&name)
}

fn constant(f: &mut Factory, name: u32, value: u32, target: u32) -> u32 {
    let declaration = f.make(k::VARIABLE_DECLARATION, &[(F::Name, name), (F::Initializer, value)]);
    let declarations = f.list(vec![declaration]);
    let list = f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
    if target >= 2 {
        f.tree.node_mut(list).flags |= flags::CONST;
    }
    f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)])
}

/// `export =` and `import =` of a module mean nothing to ECMAScript modules, but for the Node
/// formats, where `import =` calls a `require` of its own, and `preserve`, which keeps both as
/// CommonJS writes them.
fn require_statements(f: &mut Factory, statements: Vec<u32>, options: &Options) -> Vec<u32> {
    let mut result = Vec::new();
    // The names `createRequire` is imported as and its result is kept as.
    let mut helper: Option<(Vec<u16>, Vec<u32>)> = None;
    for s in statements {
        let kind = f.tree.kind(s);
        if kind == k::EXPORT_ASSIGNMENT && f.tree.node(s).bits & bits::EXPORT_EQUALS != 0 {
            if options.module_option == 200 {
                let module = f.identifier(&wide("module"));
                let exports = f.identifier(&wide("exports"));
                let target = f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, module), (F::Name, exports)]);
                let operator = f.token(k::EQUALS_TOKEN);
                let value = f.tree.child(s, F::Expression);
                let assignment = f.make(k::BINARY_EXPRESSION, &[(F::Left, target), (F::OperatorToken, operator), (F::Right, value)]);
                result.push(f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, assignment)]));
            }
            continue;
        }
        let external = kind == k::IMPORT_EQUALS_DECLARATION && f.tree.kind(f.tree.child(s, F::ModuleReference)) == k::EXTERNAL_MODULE_REFERENCE;
        if !external {
            result.push(s);
            continue;
        }
        if options.module_option < 100 {
            continue;
        }
        let reference = f.tree.child(s, F::ModuleReference);
        let specifier = f.tree.child(reference, F::Expression);
        let require = if options.module_option == 200 {
            f.identifier(&wide("require"))
        } else {
            if helper.is_none() {
                let create = optimistic_identifier(f, "_createRequire");
                let create_name = f.tree.text(create).to_vec();
                let imported = f.identifier(&wide("createRequire"));
                let binding = f.make(k::IMPORT_SPECIFIER, &[(F::PropertyName, imported), (F::Name, create)]);
                let elements = f.list(vec![binding]);
                let named = f.make(k::NAMED_IMPORTS, &[(F::Elements, elements)]);
                let clause = f.make(k::IMPORT_CLAUSE, &[(F::NamedBindings, named)]);
                let module = f.string(&wide("module"));
                let import = f.make(k::IMPORT_DECLARATION, &[(F::ImportClause, clause), (F::ModuleSpecifier, module)]);
                let name = optimistic_identifier(f, "__require");
                let require_name = f.tree.text(name).to_vec();
                let meta_name = f.identifier(&wide("meta"));
                let meta = f.make(k::META_PROPERTY, &[(F::Name, meta_name)]);
                f.tree.node_mut(meta).aux = u32::from(k::IMPORT_KEYWORD);
                let url = f.identifier(&wide("url"));
                let url = f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, meta), (F::Name, url)]);
                let callee = f.identifier(&create_name);
                let arguments = f.list(vec![url]);
                let call = f.make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)]);
                let statement = constant(f, name, call, options.target);
                helper = Some((require_name, vec![import, statement]));
            }
            let name = helper.as_ref().map(|(name, _)| name.clone()).unwrap_or_default();
            f.identifier(&name)
        };
        // The name and the specifier are copies, which the source map leaves out.
        let specifier = f.clone_node(specifier);
        let arguments = f.list(vec![specifier]);
        let call = f.make(k::CALL_EXPRESSION, &[(F::Expression, require), (F::Arguments, arguments)]);
        let name = f.tree.child(s, F::Name);
        let text = f.tree.text(name).to_vec();
        let local = f.identifier(&text);
        let statement = constant(f, local, call, options.target);
        f.range_of(statement, s);
        f.set_original(statement, s);
        result.push(statement);
        if f.tree.elements(s, F::Modifiers).iter().any(|&m| f.tree.kind(m) == k::EXPORT_KEYWORD) {
            let exported = f.identifier(&text);
            let specifier = f.make(k::EXPORT_SPECIFIER, &[(F::Name, exported)]);
            let elements = f.list(vec![specifier]);
            let named = f.make(k::NAMED_EXPORTS, &[(F::Elements, elements)]);
            result.push(f.make(k::EXPORT_DECLARATION, &[(F::ExportClause, named)]));
        }
    }
    if let Some((_, helpers)) = helper {
        let prologue = result
            .iter()
            .take_while(|&&s| {
                f.custom_prologue.contains(&s) || f.tree.kind(s) == k::EXPRESSION_STATEMENT && f.tree.kind(f.tree.child(s, F::Expression)) == k::STRING_LITERAL
            })
            .count();
        result.splice(prologue..prologue, helpers);
    }
    result
}

/// Whether no name in the file is `name` (`isFileLevelUniqueName`).
fn unused(parsed: &Tree, name: &str) -> bool {
    let name = wide(name);
    let escaped: Vec<u16> = wide("_").into_iter().chain(name.iter().copied()).collect();
    parsed.atoms.find(&name).is_none() && !(name.starts_with(&wide("__")) && parsed.atoms.find(&escaped).is_some())
}

/// The name a helper is reached by: its own, or `__name_1` where the file has that.
fn helper_local(parsed: &Tree, name: &str) -> String {
    if unused(parsed, name) {
        return name.to_string();
    }
    (1..).map(|i| format!("{name}_{i}")).find(|n| unused(parsed, n)).unwrap_or_default()
}

/// `importHelpers`: the calls read the names `import { __a } from "tslib"` binds, which is
/// returned where the file is a module that calls any.
fn import_helpers(f: &mut Factory, substitutions: &mut Substitutions, parsed: &Tree, external: bool) -> Option<NodeId> {
    for reference in std::mem::take(&mut f.helper_references) {
        let name = String::from_utf16_lossy(f.tree.text(reference));
        let local = helper_local(parsed, &name);
        if local != name {
            let local = f.identifier(&wide(&local));
            substitutions.insert(reference, local);
        }
    }
    let names = f.helper_import_names();
    if !external || names.is_empty() {
        return None;
    }
    let specifiers = names
        .into_iter()
        .map(|name| {
            let local = helper_local(parsed, name);
            let local_name = f.identifier(&wide(&local));
            if local == name {
                f.make(k::IMPORT_SPECIFIER, &[(F::Name, local_name)])
            } else {
                let imported = f.identifier(&wide(name));
                f.make(k::IMPORT_SPECIFIER, &[(F::PropertyName, imported), (F::Name, local_name)])
            }
        })
        .collect();
    let elements = f.list(specifiers);
    let named = f.make(k::NAMED_IMPORTS, &[(F::Elements, elements)]);
    let clause = f.make(k::IMPORT_CLAUSE, &[(F::NamedBindings, named)]);
    let module = f.string(&wide("tslib"));
    f.external_helpers = true;
    Some(f.make(k::IMPORT_DECLARATION, &[(F::ImportClause, clause), (F::ModuleSpecifier, module)]))
}

pub fn transform(f: &mut Factory, substitutions: &mut Substitutions, parsed: &Tree, options: &Options) {
    let indicator = parsed.external_module_indicator;
    let external = indicator != 0 || indicator == FORCED_MODULE;
    if !external && !options.isolated_modules || options.module < 5 {
        return;
    }
    let root = f.tree.root;
    let mut statements = f.tree.elements(root, F::Statements).to_vec();
    let before = statements.clone();
    // `export * as ns from "m"` is written as an import and an export before ES2020.
    if !options.module_set || options.module_option <= 5 {
        statements = statements.into_iter().flat_map(|s| namespace_export(f, s)).collect();
    }
    if options.import_helpers {
        if let Some(import) = import_helpers(f, substitutions, parsed, external) {
            let prologue = statements
                .iter()
                .take_while(|&&s| {
                    f.custom_prologue.contains(&s) || f.tree.kind(s) == k::EXPRESSION_STATEMENT && f.tree.kind(f.tree.child(s, F::Expression)) == k::STRING_LITERAL
                })
                .count();
            statements.insert(prologue, import);
        }
    }
    statements = require_statements(f, statements, options);
    if external && !statements.iter().any(|&s| indicates_module(f, s)) && options.module != 200 {
        // `export {};`
        let elements = f.list(Vec::new());
        let exports = f.make(k::NAMED_EXPORTS, &[(F::Elements, elements)]);
        statements.push(f.make(k::EXPORT_DECLARATION, &[(F::ExportClause, exports)]));
    }
    if statements != before {
        let list = f.tree.list(root, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = f.list_at(statements, list.0, list.1);
        f.tree.root = f.update(root, &[(F::Statements, slot)]);
    }
}
