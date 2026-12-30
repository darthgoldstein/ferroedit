//! `transformECMAScriptModule`

use ferroedit_ts_syntax::ast::{Tree, FORCED_MODULE};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::Options;
use crate::factory::Factory;

/// `isExternalModuleIndicator` for a statement.
fn indicates_module(f: &Factory, n: u32) -> bool {
    matches!(f.tree.kind(n), k::IMPORT_DECLARATION | k::EXPORT_ASSIGNMENT | k::EXPORT_DECLARATION)
        || f.tree.elements(n, F::Modifiers).iter().any(|&m| f.tree.kind(m) == k::EXPORT_KEYWORD)
        || f.tree.kind(n) == k::IMPORT_EQUALS_DECLARATION && f.tree.kind(f.tree.child(n, F::ModuleReference)) == k::EXTERNAL_MODULE_REFERENCE
}

pub fn transform(f: &mut Factory, parsed: &Tree, options: &Options) {
    let indicator = parsed.external_module_indicator;
    let external = indicator != 0 || indicator == FORCED_MODULE;
    if !external && !options.isolated_modules || options.module < 5 {
        return;
    }
    let root = f.tree.root;
    let mut statements = f.tree.elements(root, F::Statements).to_vec();
    let before = statements.clone();
    // `export =` and `import =` of a module mean nothing to ECMAScript modules.
    statements.retain(|&s| {
        let export_equals = f.tree.kind(s) == k::EXPORT_ASSIGNMENT && f.tree.node(s).bits & ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS != 0;
        let import_equals = f.tree.kind(s) == k::IMPORT_EQUALS_DECLARATION && options.module < 100;
        !(export_equals || import_equals) || options.module == 200
    });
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
