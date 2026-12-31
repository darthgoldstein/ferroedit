//! TypeScript's `import` quick fix (`services/codefixes/importFixes`): a new `import` or
//! `require`, a name added to an existing one, or a use of a namespace import.
//! UMD globals and promoting a type-only import are not ported.

use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::code_fixes::{description, units, CodeFix, Fixes, Token, Tracker};
use super::data::*;
use super::Checker;
use crate::generated::flags::symbol_flags as sf;
use crate::generated::flags::type_flags as tf;

/// A module that exports the wanted name.
#[derive(Clone, Copy)]
struct ExportInfo {
    symbol: SymbolId,
    module: SymbolId,
    /// The file of the module, or none for an ambient module.
    file: Option<usize>,
    /// `ImportKind`: 0 named, 1 default, 2 namespace, 3 CommonJS.
    import_kind: u8,
    flags: u32,
}

/// An import fix, before its changes are written.
#[derive(Clone)]
struct ImportFix {
    /// `ImportFixKind`: 0 uses a namespace import, 1 writes a JSDoc import type, 2 adds to an
    /// import, 3 adds one.
    kind: u8,
    specifier: Vec<u16>,
    /// The namespace to qualify with, or the import clause to add to.
    node: Node,
    prefix: Vec<u16>,
    import_kind: u8,
    /// Whether the new import is written with `require`.
    require: bool,
    type_only: bool,
    /// Whether an `import type` must lose its `type` to take the name.
    promote: bool,
    /// Whether it re-exports and might re-export the importing file.
    reexport_of_importer: bool,
}

/// A declaration an import fix adds, and what it is sorted by.
struct NewImport {
    specifier: Vec<u16>,
    order: u8,
    text: Vec<u16>,
}

/// Where the kind of a new import puts it among those of one module.
fn new_order(fix: &ImportFix) -> u8 {
    if fix.require {
        6
    } else if fix.import_kind == 3 {
        5
    } else if fix.type_only {
        1
    } else {
        match fix.import_kind {
            1 => 3,
            2 => 2,
            _ => 4,
        }
    }
}

type Comparer = fn(&[u16], &[u16]) -> std::cmp::Ordering;

fn case_sensitive(a: &[u16], b: &[u16]) -> std::cmp::Ordering {
    a.cmp(b)
}

fn case_insensitive(a: &[u16], b: &[u16]) -> std::cmp::Ordering {
    let lower = |s: &[u16]| units(&String::from_utf16_lossy(s).to_lowercase());
    lower(a).cmp(&lower(b))
}

/// The comparer that leaves fewer neighbours out of order, and whether none are.
fn detect(lists: &[Vec<(bool, Vec<u16>)>]) -> (Comparer, bool) {
    let mut best: (Comparer, usize) = (case_insensitive, usize::MAX);
    for comparer in [case_insensitive as Comparer, case_sensitive as Comparer] {
        let diff = lists
            .iter()
            .map(|list| list.windows(2).filter(|w| comparer(&w[0].1, &w[1].1) == std::cmp::Ordering::Greater).count())
            .sum();
        if diff < best.1 {
            best = (comparer, diff);
        }
    }
    (best.0, best.1 == 0)
}

/// Where type-only specifiers go among named imports.
#[derive(Clone, Copy, PartialEq)]
enum TypeOrder {
    Last,
    Inline,
    First,
}

fn compare_specifiers(a: &(bool, Vec<u16>), b: &(bool, Vec<u16>), order: TypeOrder, comparer: Comparer) -> std::cmp::Ordering {
    let types = match order {
        TypeOrder::First => b.0.cmp(&a.0),
        TypeOrder::Inline => std::cmp::Ordering::Equal,
        TypeOrder::Last => a.0.cmp(&b.0),
    };
    types.then_with(|| comparer(&a.1, &b.1))
}

/// How a list of named imports is ordered, and whether it is.
fn named_import_order(list: &[(bool, Vec<u16>)]) -> (TypeOrder, Comparer, bool) {
    if !(list.iter().any(|s| s.0) && list.iter().any(|s| !s.0)) {
        let (comparer, sorted) = detect(&[list.to_vec()]);
        return (TypeOrder::Last, comparer, sorted);
    }
    let mut best: [(Comparer, usize); 3] = [(case_insensitive, usize::MAX); 3];
    let orders = [TypeOrder::Last, TypeOrder::Inline, TypeOrder::First];
    for comparer in [case_insensitive as Comparer, case_sensitive as Comparer] {
        for (i, &order) in orders.iter().enumerate() {
            let diff = list.windows(2).filter(|w| compare_specifiers(&w[0], &w[1], order, comparer) == std::cmp::Ordering::Greater).count();
            if diff < best[i].1 {
                best[i] = (comparer, diff);
            }
        }
    }
    let i = (0..3).min_by_key(|&i| best[i].1).unwrap_or(0);
    (orders[i], best[i].0, best[i].1 == 0)
}

fn is_relative(name: &[u16]) -> bool {
    let name = String::from_utf16_lossy(name);
    name == "." || name == ".." || name.starts_with("./") || name.starts_with("../") || name.starts_with('/')
}

fn strip_extension(path: &str) -> &str {
    for extension in [".d.ts", ".d.mts", ".d.cts", ".ts", ".tsx", ".js", ".jsx"] {
        if let Some(stripped) = path.strip_suffix(extension) {
            return stripped;
        }
    }
    path
}

impl<'p> Checker<'p> {
    pub(crate) fn fix_import(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        if code == d::_0_refers_to_a_UMD_global_but_the_current_file_is_a_module_Consider_adding_an_import_instead.code {
            self.fix_import_umd(fixes, token, out);
            return;
        }
        if !token.written || token.kind != k::IDENTIFIER {
            return;
        }
        let node = token.node;
        if code == d::_0_cannot_be_used_as_a_value_because_it_was_imported_using_import_type.code {
            self.fix_promote_to_value_import(fixes, node, out);
            return;
        }
        let file = fixes.file;
        let in_js = self.is_in_js_file(node);
        let require = self.should_use_require(file);
        let semantic = self.meaning_from_location(node);
        let mut meaning = 0;
        if semantic & super::quick_info::meaning::NAMESPACE != 0 {
            meaning |= sf::NAMESPACE;
        }
        if semantic & super::quick_info::meaning::TYPE != 0 {
            meaning |= sf::TYPE;
        }
        if semantic & super::quick_info::meaning::VALUE != 0 {
            meaning |= sf::VALUE;
        }
        let imports = self.existing_imports(file);
        let written = self.text_u16(node).to_vec();
        // Each fix with the name it brings in, a JSX namespace's after the others.
        let mut found: Vec<(bool, Vec<u16>, ImportFix)> = Vec::new();
        for name in self.symbol_names_to_import(node) {
            if name == units("default") {
                continue;
            }
            for group in self.export_infos(file, &name, meaning) {
                let fixes = self.fixes_for_group(file, Some(node), false, group, &imports, require, in_js);
                found.extend(fixes.into_iter().map(|fix| (name != written, name.clone(), fix)));
            }
        }
        self.write_import_fixes(fixes, token.start, &written, found, out);
    }

    /// `getSymbolNamesToImport`: a JSX tag may also lack the namespace that makes elements.
    fn symbol_names_to_import(&mut self, node: Node) -> Vec<Vec<u16>> {
        let name = self.text_u16(node).to_vec();
        let parent = self.parent(node);
        let tag = matches!(self.kind(parent), k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT | k::JSX_CLOSING_ELEMENT)
            && self.child(parent, F::TagName) == node
            && matches!(self.program.options.jsx, Some(2 | 3));
        if !tag {
            return vec![name];
        }
        let namespace = self.jsx_namespace_name(self.source_file_node(node.file));
        let text = String::from_utf16_lossy(&name);
        let intrinsic = text.starts_with(|c: char| c.is_ascii_lowercase()) || text.contains('-');
        if !intrinsic {
            let atom = self.atom(&String::from_utf16_lossy(&namespace));
            if self.resolve_name(node, atom, sf::VALUE, None, false, true) != 0 {
                return vec![name];
            }
            let atom = self.atom(&text);
            if self.resolve_name(node, atom, sf::VALUE, None, false, false) != 0 {
                return vec![namespace];
            }
            return vec![name, namespace];
        }
        vec![namespace]
    }

    /// Runs `write`, adding to `symbols` what the types it writes need imported.
    pub(crate) fn collecting_imports<R>(&mut self, symbols: &mut Vec<SymbolId>, write: impl FnOnce(&mut Self) -> R) -> R {
        let saved = self.auto_imports.replace(Vec::new());
        let result = write(self);
        symbols.extend(std::mem::replace(&mut self.auto_imports, saved).unwrap_or_default());
        result
    }

    /// `createImportAdder`: imports what `symbols` stand for, all at once.
    pub(crate) fn write_imports(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, symbols: &[SymbolId]) {
        let file = fixes.file;
        let in_js = self.is_in_js_file(self.source_file_node(file));
        let require = self.should_use_require(file);
        let imports = self.existing_imports(file);
        // The names to add to each import that is there, and the declarations to add.
        let mut existing: Vec<(Node, Option<ImportFix>, Vec<(ImportFix, Vec<u16>)>, Vec<u16>)> = Vec::new();
        let mut new: Vec<(Vec<u16>, bool, Option<Vec<u16>>, Vec<Vec<u16>>)> = Vec::new();
        let mut others: Vec<(ImportFix, Vec<u16>)> = Vec::new();
        for &symbol in symbols {
            let module = self.symbol(symbol).parent;
            let name = self.exported_name(symbol);
            let resolved = if self.symbol(symbol).flags & sf::ALIAS != 0 { self.resolve_alias(symbol) } else { symbol };
            let resolved = self.get_merged_symbol(resolved);
            let groups = self.export_infos(file, &name, sf::VALUE | sf::TYPE | sf::NAMESPACE);
            let mut group = None;
            for candidate in groups {
                let found = candidate.iter().any(|info| {
                    let target = if self.symbol(info.symbol).flags & sf::ALIAS != 0 { self.resolve_alias(info.symbol) } else { info.symbol };
                    self.get_merged_symbol(target) == resolved && (info.module == module || self.symbol(info.symbol).parent == module)
                });
                if found {
                    group = Some(candidate);
                    break;
                }
            }
            let Some(group) = group else { continue };
            let mut found = self.fixes_for_group(file, None, true, group, &imports, require, in_js);
            found.sort_by(|a, b| {
                let separators = |s: &[u16]| s.iter().filter(|&&c| c == u16::from(b'/')).count();
                a.kind.cmp(&b.kind).then_with(|| a.reexport_of_importer.cmp(&b.reexport_of_importer)).then_with(|| separators(&a.specifier).cmp(&separators(&b.specifier)))
            });
            let Some(fix) = found.into_iter().next() else { continue };
            match fix.kind {
                2 => {
                    let at = match existing.iter().position(|e| e.0 == fix.node) {
                        Some(at) => at,
                        None => {
                            existing.push((fix.node, None, Vec::new(), Vec::new()));
                            existing.len() - 1
                        }
                    };
                    if fix.import_kind == 1 && self.kind(fix.node) != k::OBJECT_BINDING_PATTERN {
                        existing[at].3 = name;
                        existing[at].1 = Some(fix);
                    } else if !existing[at].2.iter().any(|n| n.1 == name) {
                        existing[at].2.push((fix, name));
                    }
                }
                3 if fix.import_kind <= 1 => {
                    let at = match new.iter().position(|e| e.0 == fix.specifier && (e.1 || !fix.type_only)) {
                        Some(at) => at,
                        None => {
                            new.push((fix.specifier.clone(), fix.type_only, None, Vec::new()));
                            new.len() - 1
                        }
                    };
                    new[at].1 &= fix.type_only;
                    if fix.import_kind == 1 {
                        new[at].2 = Some(name);
                    } else if !new[at].3.contains(&name) {
                        new[at].3.push(name);
                    }
                }
                3 => others.push((fix, name)),
                _ => {}
            }
        }
        for (node, default, names, default_name) in existing {
            if let Some(fix) = default {
                self.add_name_to_import(fixes, tracker, &fix, &default_name);
            }
            if self.kind(node) == k::OBJECT_BINDING_PATTERN {
                for (fix, name) in names {
                    self.add_name_to_pattern(fixes, tracker, &fix, &name);
                }
                continue;
            }
            let Some((first, _)) = names.first() else { continue };
            let bindings = self.child(node, F::NamedBindings);
            let empty = bindings.is_none() || self.elements(bindings, F::Elements).is_empty();
            if names.len() == 1 || empty {
                // Braces that are not there yet are written once, around all of the names.
                let first = first.clone();
                let written: Vec<Vec<u16>> = names.iter().map(|n| n.1.clone()).collect();
                self.add_name_to_import(fixes, tracker, &first, &written.join(&units(",")[..]));
                continue;
            }
            let declaration = self.parent(node);
            let own = self.named_imports(declaration);
            let (order, comparer, _) = named_import_order(&own);
            let mut names = names;
            names.sort_by(|a, b| compare_specifiers(&(a.0.type_only, a.1.clone()), &(b.0.type_only, b.1.clone()), order, comparer));
            for (fix, name) in names {
                self.add_name_to_import(fixes, tracker, &fix, &name);
            }
        }
        let quote = self.file_quote(file);
        let mut added = Vec::new();
        for (specifier, type_only, default, named) in new {
            let braced = (!named.is_empty()).then(|| [units("{ "), named.join(&units(",")[..]), units(" }")].concat());
            let quoted = [vec![quote], specifier.clone(), vec![quote]].concat();
            let text = if require {
                let mut bound = named.clone();
                if let Some(default) = &default {
                    bound.insert(0, [units("default: "), default.clone()].concat());
                }
                [units("const { "), bound.join(&units(",")[..]), units(" }=require("), quoted, units(");")].concat()
            } else {
                let clause = match (&default, braced) {
                    (Some(default), Some(braced)) => [default.clone(), units(","), braced].concat(),
                    (Some(default), None) => default.clone(),
                    (None, Some(braced)) => braced,
                    (None, None) => continue,
                };
                let keyword = units(if type_only { "import type " } else { "import " });
                [keyword, clause, units(" from "), quoted, units(";")].concat()
            };
            let order = if require { 6 } else if type_only { 1 } else if default.is_some() { 3 } else { 4 };
            added.push(NewImport { specifier, order, text });
        }
        for (fix, name) in others {
            let text = self.import_text(file, &fix, &name);
            added.push(NewImport { specifier: fix.specifier.clone(), order: new_order(&fix), text });
        }
        if !added.is_empty() {
            self.insert_imports(fixes, tracker, require, added);
        }
    }

    /// `getImportFixes` for the modules that export one symbol. With no `usage`, `type_site`
    /// says that a type-only import would do.
    fn fixes_for_group(&mut self, file: u32, usage: Option<Node>, type_site: bool, group: Vec<ExportInfo>, imports: &[(Node, SymbolId)], require: bool, in_js: bool) -> Vec<ImportFix> {
        let mut found = Vec::new();
        let base = |kind: u8, import_kind: u8| ImportFix {
            kind,
            specifier: Vec::new(),
            node: Node::NONE,
            prefix: Vec::new(),
            import_kind,
            require,
            type_only: false,
            promote: false,
            reexport_of_importer: false,
        };
        let existing: Vec<(Node, ExportInfo)> = group
            .iter()
            // A JavaScript file only takes values through its imports.
            .filter(|info| !in_js || info.flags & sf::VALUE != 0)
            .flat_map(|&info| imports.iter().filter(move |i| i.1 == info.module).map(move |i| (i.0, info)))
            .collect();
        // A namespace import of the module can qualify the name.
        let namespace = existing.iter().find_map(|&(declaration, info)| {
            if info.import_kind != 0 || usage.is_none() {
                return None;
            }
            let prefix = self.namespace_of_import(declaration)?;
            Some(ImportFix { node: declaration, prefix, ..base(0, info.import_kind) })
        });
        found.extend(namespace);
        let add_as_type_only = |c: &mut Self, info: ExportInfo| match usage {
            Some(node) => c.add_as_type_only(node, info),
            None if type_site => c.type_only_for(info),
            None => 4,
        };
        // An `import type` takes a name used as a type, and another import a value; else
        // the first that can take it.
        let mut add: Option<ImportFix> = None;
        for &(declaration, info) in &existing {
            if self.kind(declaration) == k::VARIABLE_DECLARATION {
                let pattern = self.name(declaration);
                if info.import_kind <= 1 && self.kind(pattern) == k::OBJECT_BINDING_PATTERN {
                    let specifier = self.specifier_of_import(declaration);
                    add = Some(ImportFix { node: pattern, specifier, ..base(2, info.import_kind) });
                    break;
                }
                continue;
            }
            let as_type_only = add_as_type_only(self, info);
            let Some(fix) = self.add_to_import(declaration, info, as_type_only) else { continue };
            let clause_type_only = self.is_type_only_import_or_export_declaration(fix.node);
            if (as_type_only == 4) != clause_type_only {
                add = Some(fix);
                break;
            }
            add.get_or_insert(fix);
        }
        if let Some(add) = add {
            found.push(add);
            return found;
        }
        // A module that is already imported is named as it was.
        if let Some(&(declaration, info)) = existing.first() {
            let specifier = self.specifier_of_import(declaration);
            let type_only = !require && add_as_type_only(self, info) == 2;
            found.push(ImportFix { specifier, type_only, ..base(3, info.import_kind) });
            return found;
        }
        for (i, info) in group.iter().enumerate() {
            let Some(specifier) = self.module_specifier(file, *info) else { continue };
            if in_js && info.flags & sf::VALUE == 0 && usage.is_some() {
                found.push(ImportFix { specifier, ..base(1, info.import_kind) });
                continue;
            }
            let type_only = add_as_type_only(self, *info) == 2;
            let reexport_of_importer = i > 0
                && info.file.is_some_and(|target| {
                    let target = &self.program.files[target].file_name;
                    let base = target.rsplit('/').next().unwrap_or("");
                    strip_extension(base) == "index"
                        && self.program.files[file as usize].file_name.starts_with(crate::program::directory_path(target))
                });
            found.push(ImportFix { specifier, type_only, reexport_of_importer, ..base(3, info.import_kind) });
        }
        found
    }

    /// A global that a UMD module declares, in a file that is a module.
    fn fix_import_umd(&mut self, fixes: &mut Fixes<'p>, token: Token, out: &mut Vec<CodeFix>) {
        let node = token.node;
        let identifier = token.written && token.kind == k::IDENTIFIER;
        let mut umd = if identifier { self.get_symbol_at_location(node) } else { 0 };
        let declares = |c: &Self, s: SymbolId| {
            s != 0 && c.symbol(s).declarations.first().is_some_and(|&d| c.kind(d) == k::NAMESPACE_EXPORT_DECLARATION)
        };
        if !declares(self, umd) {
            // The `<` of a fragment is no node of its own.
            let parent = if token.written { self.parent(node) } else { self.token_parent(token) };
            if !matches!(self.kind(parent), k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT | k::JSX_OPENING_FRAGMENT) {
                return;
            }
            let namespace = self.jsx_namespace_name(parent);
            let atom = self.atom(&String::from_utf16_lossy(&namespace));
            umd = self.resolve_name(node, atom, sf::VALUE, None, false, false);
        }
        if !declares(self, umd) {
            return;
        }
        let file = fixes.file;
        let name = self.symbol_name(umd).to_vec();
        let target = self.symbol(umd).declarations[0].file as usize;
        let module = self.node_symbol(self.source_file_node(target as u32));
        let flags = self.get_symbol_flags(umd);
        let info = ExportInfo { symbol: umd, module, file: Some(target), import_kind: self.umd_import_kind(file), flags };
        let imports = self.existing_imports(file);
        let require = self.should_use_require(file);
        let in_js = self.is_in_js_file(node);
        let found = self.fixes_for_group(file, None, false, vec![info], &imports, require, in_js);
        let found = found.into_iter().map(|fix| (false, name.clone(), fix)).collect();
        let written = if identifier { self.text_u16(node).to_vec() } else { Vec::new() };
        self.write_import_fixes(fixes, token.start, &written, found, out);
    }

    /// `getUmdImportKind`
    fn umd_import_kind(&mut self, file: u32) -> u8 {
        if self.program.options.verbatim_module_syntax && self.program.options.emit_module_kind() == 1 {
            return 3;
        }
        if self.program.options.allow_synthetic_default_imports() {
            return 1;
        }
        match self.program.options.emit_module_kind() {
            1..=3 => {
                if self.is_in_js_file(self.source_file_node(file)) && self.is_external_module(file) {
                    2
                } else {
                    3
                }
            }
            _ => 2,
        }
    }

    /// `getTypeOnlyPromotionFix`: the `type` of an import goes, so that its name is a value.
    fn fix_promote_to_value_import(&mut self, fixes: &mut Fixes<'p>, node: Node, out: &mut Vec<CodeFix>) {
        let names = self.symbol_names_to_import(node);
        let [name] = names.as_slice() else { return };
        let atom = self.atom(&String::from_utf16_lossy(name));
        let symbol = self.resolve_name(node, atom, sf::VALUE, None, false, true);
        if symbol == 0 {
            return;
        }
        let declaration = self.get_type_only_alias_declaration(symbol, 0);
        if !declaration.is_some() || declaration.file != fixes.file {
            return;
        }
        let file = fixes.file;
        let verbatim = self.program.options.verbatim_module_syntax;
        let mut tracker = Tracker::default();
        let message = match self.kind(declaration) {
            k::IMPORT_SPECIFIER if self.is_type_only_specifier(declaration) => {
                let bindings = self.parent(declaration);
                let import = self.parent(self.parent(bindings));
                let elements = self.elements(bindings, F::Elements);
                let property = self.child(declaration, F::PropertyName);
                let written = self.name(declaration);
                let mut moved = false;
                if elements.len() > 1 {
                    let own = self.named_imports(import);
                    let (order, comparer, _) = named_import_order(&own);
                    let new = (false, self.text_u16(written).to_vec());
                    let index = own.iter().position(|other| compare_specifiers(other, &new, order, comparer) != std::cmp::Ordering::Less).unwrap_or(own.len());
                    if elements.iter().position(|&e| e == declaration) != Some(index) {
                        let mut text = Vec::new();
                        if property.is_some() {
                            text.extend(self.node_text(property));
                            text.extend(units(" as "));
                        }
                        text.extend(self.node_text(written));
                        tracker.delete(declaration);
                        self.insert_specifier(fixes, &mut tracker, bindings, &elements, index, &text);
                        moved = true;
                    }
                }
                if !moved {
                    let from = self.fix_start(declaration);
                    let to = self.fix_start(if property.is_some() { property } else { written });
                    tracker.changes.push((file, from, to, Vec::new()));
                }
                let specifier = self.text_u16(self.child(import, F::ModuleSpecifier)).to_vec();
                description(d::Remove_type_from_import_of_0_from_1, &[name, &specifier])
            }
            k::IMPORT_SPECIFIER | k::IMPORT_CLAUSE | k::NAMESPACE_IMPORT => {
                let clause = match self.kind(declaration) {
                    k::IMPORT_SPECIFIER => self.parent(self.parent(declaration)),
                    k::NAMESPACE_IMPORT => self.parent(declaration),
                    _ => declaration,
                };
                self.remove_type_keyword(fixes, &mut tracker, clause);
                if verbatim {
                    let bindings = self.child(clause, F::NamedBindings);
                    if bindings.is_some() && self.kind(bindings) == k::NAMED_IMPORTS {
                        let elements = self.elements(bindings, F::Elements);
                        if elements.len() > 1 {
                            let own = self.named_imports(self.parent(clause));
                            let (_, _, sorted) = named_import_order(&own);
                            if sorted && self.kind(declaration) == k::IMPORT_SPECIFIER && elements.first() != Some(&declaration) {
                                let text = self.node_text(declaration);
                                tracker.delete(declaration);
                                self.insert_specifier(fixes, &mut tracker, bindings, &elements, 0, &text);
                            }
                            for element in elements {
                                if element != declaration && !self.is_type_only_specifier(element) {
                                    let at = self.fix_start(element);
                                    tracker.changes.push((file, at, at, units("type ")));
                                }
                            }
                        }
                    }
                }
                let specifier = self.text_u16(self.child(self.parent(clause), F::ModuleSpecifier)).to_vec();
                description(d::Remove_type_from_import_declaration_from_0, &[&specifier])
            }
            k::IMPORT_EQUALS_DECLARATION => {
                self.remove_type_keyword(fixes, &mut tracker, declaration);
                let reference = self.child(declaration, F::ModuleReference);
                let specifier = if self.kind(reference) == k::EXTERNAL_MODULE_REFERENCE {
                    self.text_u16(self.expression(reference)).to_vec()
                } else {
                    self.node_text(reference)
                };
                description(d::Remove_type_from_import_declaration_from_0, &[&specifier])
            }
            _ => return,
        };
        self.fix_if_changed(fixes, tracker, "import", message, out);
    }

    /// Whether an import specifier is written with `type`.
    fn is_type_only_specifier(&self, specifier: Node) -> bool {
        let text = self.source(specifier);
        let at = self.fix_start(specifier) as usize;
        let name = self.name(specifier);
        let property = self.child(specifier, F::PropertyName);
        let first = if property.is_some() { property } else { name };
        at < self.fix_start(first) as usize && text[at..].starts_with(&units("type"))
    }

    /// Takes the `type` keyword of an import away, with the space before it.
    fn remove_type_keyword(&self, fixes: &Fixes, tracker: &mut Tracker, declaration: Node) {
        let text = fixes.text;
        let mut at = self.fix_start(declaration) as usize;
        // The keyword of `import x = require(...)` comes after `import`.
        if !text[at..].starts_with(&units("type")) {
            at = ferroedit_ts_syntax::chars::skip_trivia(text, at + "import".len());
        }
        let mut from = at;
        while from > 0 && matches!(text[from - 1], 9 | 32) {
            from -= 1;
        }
        tracker.changes.push((declaration.file, from as u32, at as u32 + 4, Vec::new()));
    }

    /// `written` is what the error is on: a fix for another name says which.
    fn write_import_fixes(&mut self, fixes: &mut Fixes<'p>, usage: u32, written: &[u16], mut found: Vec<(bool, Vec<u16>, ImportFix)>, out: &mut Vec<CodeFix>) {
        let file = fixes.file;
        let separators = |s: &[u16]| s.iter().filter(|&&c| c == u16::from(b'/')).count();
        found.sort_by(|(namespace_a, _, a), (namespace_b, _, b)| {
            namespace_a.cmp(namespace_b).then_with(|| a.kind.cmp(&b.kind)).then_with(|| {
                if a.kind == 0 || b.kind == 0 {
                    return std::cmp::Ordering::Equal;
                }
                a.reexport_of_importer
                    .cmp(&b.reexport_of_importer)
                    .then_with(|| separators(&a.specifier).cmp(&separators(&b.specifier)))
            })
        });
        for (_, name, fix) in found {
            let mut tracker = Tracker::default();
            let message = match fix.kind {
                0 => {
                    let mut qualified = fix.prefix.clone();
                    qualified.push(u16::from(b'.'));
                    tracker.changes.push((file, usage, usage, qualified.clone()));
                    qualified.extend_from_slice(&name);
                    description(d::Change_0_to_1, &[&name, &qualified])
                }
                1 => {
                    let quote = self.file_quote(file);
                    let mut prefix = units("import(");
                    prefix.push(quote);
                    prefix.extend_from_slice(&fix.specifier);
                    prefix.push(quote);
                    prefix.extend(units(")."));
                    tracker.changes.push((file, usage, usage, prefix.clone()));
                    prefix.extend_from_slice(&name);
                    description(d::Change_0_to_1, &[&name, &prefix])
                }
                2 if self.kind(fix.node) == k::OBJECT_BINDING_PATTERN => {
                    self.add_name_to_pattern(fixes, &mut tracker, &fix, &name);
                    if name == written {
                        description(d::Update_import_from_0, &[&fix.specifier])
                    } else {
                        description(d::Import_0_from_1, &[&name, &fix.specifier])
                    }
                }
                2 => {
                    self.add_name_to_import(fixes, &mut tracker, &fix, &name);
                    if fix.promote {
                        self.promote_from_type_only(fixes, &mut tracker, fix.node);
                    }
                    if name == written {
                        description(d::Update_import_from_0, &[&fix.specifier])
                    } else {
                        description(d::Import_0_from_1, &[&name, &fix.specifier])
                    }
                }
                _ => {
                    self.add_import(fixes, &mut tracker, &fix, &name);
                    if name == written {
                        description(d::Add_import_from_0, &[&fix.specifier])
                    } else {
                        description(d::Import_0_from_1, &[&name, &fix.specifier])
                    }
                }
            };
            self.fix_if_changed(fixes, tracker, "import", message, out);
        }
    }

    /// The modules that export `name` with one of `meaning`, grouped by the symbol they export.
    fn export_infos(&mut self, file: u32, name: &[u16], meaning: u32) -> Vec<Vec<ExportInfo>> {
        let mut modules: Vec<(SymbolId, Option<usize>)> = self.ambient_modules().into_iter().map(|m| (m, None)).collect();
        for i in 0..self.program.files.len() {
            if i as u32 != file && self.is_external_or_common_js_module(i as u32) {
                let symbol = self.node_symbol(self.source_file_node(i as u32));
                if symbol != 0 {
                    modules.push((symbol, Some(i)));
                }
            }
        }
        let atom = self.atom(&String::from_utf16_lossy(name));
        let default_atom = self.atom("default");
        let equals_atom = self.atom("export=");
        let mut groups: Vec<(SymbolId, Vec<ExportInfo>)> = Vec::new();
        for (module, target) in modules {
            let exports = self.get_exports_of_module(module);
            let own = self.symbol(module).exports;
            let equals = if self.table_get(own, equals_atom) != 0 { self.resolve_external_module_symbol(module, false) } else { module };
            let mut found: Vec<(SymbolId, u8)> = Vec::new();
            // `getDefaultLikeExportInfo`: `default`, or what `export =` gives.
            let (default, kind) = if equals != module {
                let exports = self.get_exports_of_module(equals);
                match self.table_get(exports, default_atom) {
                    0 => (equals, 2),
                    default => (default, 1),
                }
            } else {
                (self.table_get(exports, default_atom), 1)
            };
            if default != 0 && self.default_export_matches(default, name) {
                found.push((default, self.import_kind(file, kind)));
            }
            let mut named = if atom != default_atom { self.table_get(exports, atom) } else { 0 };
            if named == 0 && equals != module && atom != default_atom {
                let t = self.get_type_of_symbol(equals);
                if self.flags(t) & tf::PRIMITIVE == 0
                    && self.object_flags(t) & crate::generated::flags::object_flags::CLASS == 0
                    && !self.is_array_or_tuple_type(t)
                {
                    named = self.get_property_of_type(t, atom);
                }
            }
            if named != 0 {
                found.push((named, self.import_kind(file, 0)));
            }
            for (symbol, import_kind) in found {
                let flags = self.get_symbol_flags(symbol);
                if flags & meaning == 0 {
                    continue;
                }
                let resolved = if self.symbol(symbol).flags & sf::ALIAS != 0 { self.resolve_alias(symbol) } else { symbol };
                let info = ExportInfo { symbol, module, file: target, import_kind, flags };
                match groups.iter_mut().find(|g| g.0 == resolved) {
                    Some(group) => group.1.push(info),
                    None => groups.push((resolved, vec![info])),
                }
            }
        }
        groups.into_iter().map(|g| g.1).collect()
    }

    /// `getImportKind` for an export that is named (0), `default` (1) or `export =` (2).
    fn import_kind(&mut self, file: u32, export_kind: u8) -> u8 {
        if self.program.options.verbatim_module_syntax && self.program.options.emit_module_kind() == 1 {
            return 3;
        }
        if export_kind != 2 {
            return export_kind;
        }
        // `getExportEqualsImportKind`
        let synthetic = self.program.options.allow_synthetic_default_imports();
        let js = self.is_in_js_file(self.source_file_node(file));
        if !js && self.program.options.emit_module_kind() >= 5 {
            return if synthetic { 1 } else { 2 };
        }
        if js {
            return match (self.is_external_module(file), synthetic) {
                (false, _) => 3,
                (true, true) => 1,
                (true, false) => 2,
            };
        }
        let equals = self.elements(self.source_file_node(file), F::Statements).into_iter().any(|s| self.kind(s) == k::IMPORT_EQUALS_DECLARATION);
        if equals || !synthetic {
            3
        } else {
            1
        }
    }

    /// `shouldUseRequire`
    fn should_use_require(&mut self, file: u32) -> bool {
        if !self.is_in_js_file(self.source_file_node(file)) {
            return false;
        }
        let indicated = |c: &Self, f: u32| match (c.is_common_js_module(f), c.is_external_module(f)) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        };
        if let Some(require) = indicated(self, file) {
            return require;
        }
        for other in 0..self.program.files.len() as u32 {
            if other == file || !self.is_in_js_file(self.source_file_node(other)) || self.program.files[other as usize].file_name.contains("/node_modules/") {
                continue;
            }
            if let Some(require) = indicated(self, other) {
                return require;
            }
        }
        true
    }

    /// `forEachNameOfDefaultExport`: whether `name` is one a default export may be imported by.
    fn default_export_matches(&mut self, symbol: SymbolId, name: &[u16]) -> bool {
        let mut chain = Vec::new();
        let mut current = symbol;
        while current != 0 && !chain.contains(&current) {
            for declaration in self.symbol(current).declarations.clone() {
                let written = match self.kind(declaration) {
                    k::EXPORT_ASSIGNMENT => {
                        let expression = self.expression(declaration);
                        (self.kind(expression) == k::IDENTIFIER).then_some(expression)
                    }
                    k::EXPORT_SPECIFIER if self.symbol(current).flags == sf::ALIAS => {
                        Some(self.child(declaration, F::PropertyName)).filter(|&p| p.is_some() && self.kind(p) == k::IDENTIFIER)
                    }
                    _ => Some(self.name(declaration)).filter(|&n| n.is_some() && self.kind(n) == k::IDENTIFIER),
                };
                if let Some(written) = written {
                    if self.text_u16(written) == name {
                        return true;
                    }
                    break;
                }
            }
            let own = String::from_utf16_lossy(&self.symbol_name(current));
            if !matches!(own.as_str(), "default" | "export=") && !own.starts_with('"') && units(&own) == name {
                return true;
            }
            chain.push(current);
            current = if self.symbol(current).flags & sf::ALIAS != 0 { self.get_immediate_aliased_symbol(current) } else { 0 };
        }
        // Failing that, the name of the file that exports it.
        for symbol in chain {
            let parent = self.symbol(symbol).parent;
            if parent == 0 {
                continue;
            }
            let module = self.atoms.get(self.symbol(parent).name).to_vec();
            if module.len() > 2 && module.first() == Some(&u16::from(b'"')) && super::es_module::module_identifier(&module[1..module.len() - 1]) == name {
                return true;
            }
        }
        false
    }

    /// `isVariableDeclarationInitializedToRequire`: by the call itself, not a property of it.
    fn is_initialized_to_require(&self, node: Node) -> bool {
        self.kind(node) == k::VARIABLE_DECLARATION && {
            let initializer = self.initializer(node);
            initializer.is_some() && self.is_require_call(initializer, true)
        }
    }

    /// What an import declaration or a `require` variable names its module by.
    fn specifier_of_import(&self, declaration: Node) -> Vec<u16> {
        let specifier = match self.kind(declaration) {
            k::IMPORT_DECLARATION => self.child(declaration, F::ModuleSpecifier),
            k::IMPORT_EQUALS_DECLARATION => self.expression(self.child(declaration, F::ModuleReference)),
            _ => self.elements(self.child(declaration, F::Initializer), F::Arguments).first().copied().unwrap_or(Node::NONE),
        };
        if specifier.is_some() && self.kind(specifier) == k::STRING_LITERAL {
            self.text_u16(specifier).to_vec()
        } else {
            Vec::new()
        }
    }

    /// The file's import declarations with the module each names.
    fn existing_imports(&mut self, file: u32) -> Vec<(Node, SymbolId)> {
        let mut out = Vec::new();
        for statement in self.elements(self.source_file_node(file), F::Statements) {
            let specifier = match self.kind(statement) {
                k::IMPORT_DECLARATION => self.child(statement, F::ModuleSpecifier),
                k::IMPORT_EQUALS_DECLARATION => {
                    let reference = self.child(statement, F::ModuleReference);
                    if self.kind(reference) != k::EXTERNAL_MODULE_REFERENCE {
                        continue;
                    }
                    self.expression(reference)
                }
                _ => continue,
            };
            if specifier.is_none() || self.kind(specifier) != k::STRING_LITERAL {
                continue;
            }
            let module = self.resolve_external_module_name(statement, specifier, true);
            if module != 0 {
                out.push((statement, module));
            }
        }
        if self.is_in_js_file(self.source_file_node(file)) {
            for id in self.program.files[file as usize].imports.clone() {
                let specifier = Node { file, id };
                let call = self.parent(specifier);
                if !call.is_some() || !self.is_require_call(call, true) {
                    continue;
                }
                let declaration = self.parent(call);
                if !declaration.is_some() || !self.is_initialized_to_require(declaration) {
                    continue;
                }
                let module = self.resolve_external_module_name(declaration, specifier, true);
                if module != 0 {
                    out.push((declaration, module));
                }
            }
            out.sort_by_key(|i| self.fix_start(i.0));
        }
        out
    }

    fn namespace_of_import(&self, declaration: Node) -> Option<Vec<u16>> {
        if self.kind(declaration) == k::VARIABLE_DECLARATION {
            let name = self.name(declaration);
            return (self.kind(name) == k::IDENTIFIER).then(|| self.text_u16(name).to_vec());
        }
        if self.kind(declaration) == k::IMPORT_EQUALS_DECLARATION {
            return Some(self.text_u16(self.name(declaration)).to_vec());
        }
        let clause = self.child(declaration, F::ImportClause);
        if clause.is_none() {
            return None;
        }
        let bindings = self.child(clause, F::NamedBindings);
        (bindings.is_some() && self.kind(bindings) == k::NAMESPACE_IMPORT).then(|| self.text_u16(self.name(bindings)).to_vec())
    }

    /// `getAddAsTypeOnly`: 1 allowed, 2 required, 4 not allowed.
    fn add_as_type_only(&mut self, use_site: Node, info: ExportInfo) -> u8 {
        if !self.is_valid_type_only_alias_use_site(use_site) {
            4
        } else {
            self.type_only_for(info)
        }
    }

    /// `getAddAsTypeOnly` for a use that a type-only import would serve.
    fn type_only_for(&mut self, info: ExportInfo) -> u8 {
        if self.program.options.verbatim_module_syntax
            && (info.flags & sf::VALUE == 0 || self.get_type_only_alias_declaration(info.symbol, 0).is_some())
        {
            2
        } else {
            1
        }
    }

    fn add_to_import(&mut self, declaration: Node, info: ExportInfo, as_type_only: u8) -> Option<ImportFix> {
        if self.kind(declaration) != k::IMPORT_DECLARATION {
            return None;
        }
        let clause = self.child(declaration, F::ImportClause);
        if clause.is_none() {
            return None;
        }
        // `import type` only takes names into its braces.
        let clause_type_only = self.is_type_only_import_or_export_declaration(clause);
        if clause_type_only && !(info.import_kind == 0 && self.child(clause, F::NamedBindings).is_some()) {
            return None;
        }
        let bindings = self.child(clause, F::NamedBindings);
        if info.import_kind > 1 {
            return None;
        }
        if info.import_kind == 1 && (self.name(clause).is_some() || as_type_only == 2 && bindings.is_some()) {
            return None;
        }
        if info.import_kind == 0 && bindings.is_some() && self.kind(bindings) == k::NAMESPACE_IMPORT {
            return None;
        }
        let specifier = self.text_u16(self.child(declaration, F::ModuleSpecifier)).to_vec();
        Some(ImportFix {
            kind: 2,
            specifier,
            node: clause,
            prefix: Vec::new(),
            import_kind: info.import_kind,
            require: false,
            type_only: as_type_only == 2,
            promote: clause_type_only && as_type_only == 4,
            reexport_of_importer: false,
        })
    }

    /// Takes the `type` off an `import type` and puts it on each of its names.
    fn promote_from_type_only(&mut self, fixes: &Fixes, tracker: &mut Tracker, clause: Node) {
        let file = clause.file;
        // The keyword goes, with the space before it.
        let at = self.fix_start(clause);
        let mut from = at;
        while from > 0 && matches!(fixes.text[from as usize - 1], 9 | 32) {
            from -= 1;
        }
        tracker.changes.push((file, from, at + 4, Vec::new()));
        let bindings = self.child(clause, F::NamedBindings);
        for element in self.elements(bindings, F::Elements) {
            let at = self.fix_start(element);
            tracker.changes.push((file, at, at, units("type ")));
        }
    }

    /// The names and type-only marks of an import declaration's named imports.
    fn named_imports(&self, declaration: Node) -> Vec<(bool, Vec<u16>)> {
        let clause = self.child(declaration, F::ImportClause);
        if clause.is_none() {
            return Vec::new();
        }
        let bindings = self.child(clause, F::NamedBindings);
        if bindings.is_none() || self.kind(bindings) != k::NAMED_IMPORTS {
            return Vec::new();
        }
        self.elements(bindings, F::Elements)
            .into_iter()
            .map(|e| {
                let type_only = self.tree(e).node(e.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0;
                (type_only, self.text_u16(self.name(e)).to_vec())
            })
            .collect()
    }

    fn add_name_to_import(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, fix: &ImportFix, name: &[u16]) {
        let clause = fix.node;
        let default = fix.import_kind == 1;
        let file = clause.file;
        let text = fixes.text;
        if default {
            let at = self.fix_start(clause);
            let mut added = name.to_vec();
            added.extend(units(", "));
            tracker.changes.push((file, at, at, added));
            return;
        }
        let bindings = self.child(clause, F::NamedBindings);
        let elements = if bindings.is_some() { self.elements(bindings, F::Elements) } else { Vec::new() };
        let written_name = name;
        let name: Vec<u16> = if fix.type_only { [units("type "), name.to_vec()].concat() } else { name.to_vec() };
        let name = name.as_slice();
        if elements.is_empty() {
            let mut added = units("{ ");
            added.extend_from_slice(name);
            added.extend(units(" }"));
            if bindings.is_some() {
                tracker.changes.push((file, self.fix_start(bindings), self.end(bindings), added));
            } else {
                let at = self.end(self.name(clause));
                tracker.changes.push((file, at, at, [units(", "), added].concat()));
            }
            return;
        }
        let declaration = self.parent(clause);
        let mut own = self.named_imports(declaration);
        let (order, comparer, sorted) = named_import_order(&own);
        if fix.promote {
            own.iter_mut().for_each(|s| s.0 = true);
        }
        let new = (fix.type_only, written_name.to_vec());
        let index = if sorted {
            own.iter()
                .position(|other| compare_specifiers(other, &new, order, comparer) == std::cmp::Ordering::Greater)
                .unwrap_or(own.len())
        } else {
            own.len()
        };
        self.insert_specifier(fixes, tracker, bindings, &elements, index, name);
    }

    /// `insertImportSpecifierAtIndex`
    fn insert_specifier(&mut self, fixes: &Fixes, tracker: &mut Tracker, bindings: Node, elements: &[Node], index: usize, name: &[u16]) {
        let text = fixes.text;
        let file = bindings.file;
        let declaration = self.parent(self.parent(bindings));
        let line_start = |at: u32| {
            let mut at = at as usize;
            while at > 0 && !ferroedit_ts_syntax::chars::is_line_break(i32::from(text[at - 1])) {
                at -= 1;
            }
            at
        };
        let settings = fixes.options.clone();
        // The column of the first thing written on the line of `at`.
        let column = |at: u32| {
            let mut column = 0;
            for &c in &text[line_start(at)..] {
                match c {
                    9 => column += settings.tab_size - column % settings.tab_size.max(1),
                    32 => column += 1,
                    _ => break,
                }
            }
            column
        };
        let indentation = |columns: i64| {
            let (tabs, spaces) = if settings.convert_tabs_to_spaces || settings.tab_size <= 0 {
                (0, columns)
            } else {
                (columns / settings.tab_size, columns % settings.tab_size)
            };
            let mut out = vec![9u16; tabs as usize];
            out.extend(std::iter::repeat_n(32u16, spaces as usize));
            out
        };
        if index == 0 {
            let first = elements[0];
            let written = self.fix_start(first);
            if line_start(written) != line_start(self.fix_start(declaration)) {
                let at = self.adjusted_start(first, 4);
                let mut added = Vec::new();
                if at as usize == line_start(at) {
                    added = indentation(column(self.fix_start(declaration)) + settings.indent_size);
                }
                added.extend_from_slice(name);
                added.extend(units(",\n"));
                tracker.changes.push((file, at, at, added));
            } else {
                let mut added = name.to_vec();
                added.extend(units(", "));
                tracker.changes.push((file, written, written, added));
            }
            return;
        }
        let after = elements[index - 1];
        if index < elements.len() {
            let next = self.fix_start(elements[index]);
            let comma = ferroedit_ts_syntax::chars::skip_trivia(text, self.end(after) as usize);
            let mut added = name.to_vec();
            added.push(u16::from(b','));
            added.extend_from_slice(&text[comma + 1..next as usize]);
            tracker.changes.push((file, next, next, added));
            return;
        }
        let previous = if elements.len() > 1 { elements[index - 2] } else { Node::NONE };
        self.append_to_list(fixes, tracker, bindings, previous, after, name);
    }

    /// `insertNodeInListAfter` for the last element of a braced list.
    fn append_to_list(&mut self, fixes: &Fixes, tracker: &mut Tracker, list: Node, previous: Node, after: Node, name: &[u16]) {
        let text = fixes.text;
        let file = list.file;
        let line_start = |at: u32| {
            let mut at = at as usize;
            while at > 0 && !ferroedit_ts_syntax::chars::is_line_break(i32::from(text[at - 1])) {
                at -= 1;
            }
            at
        };
        let end = self.end(after);
        let after_start = self.fix_start(after);
        let brace = self.end(list);
        let multiline = previous.is_some() && line_start(self.fix_start(previous)) != line_start(after_start)
            || line_start(self.fix_start(list)) != line_start(brace);
        if multiline {
            tracker.changes.push((file, end, end, units(",")));
            let mut at = ferroedit_ts_syntax::chars::skip_trivia_ex(text, end as usize, true, false, false);
            while at != end as usize && at > 0 && ferroedit_ts_syntax::chars::is_line_break(i32::from(text[at - 1])) {
                at -= 1;
            }
            let settings = &fixes.options;
            let mut columns = 0;
            for &c in &text[line_start(after_start)..] {
                match c {
                    9 => columns += settings.tab_size - columns % settings.tab_size.max(1),
                    32 => columns += 1,
                    _ => break,
                }
            }
            let (tabs, spaces) = if settings.convert_tabs_to_spaces || settings.tab_size <= 0 {
                (0, columns)
            } else {
                (columns / settings.tab_size, columns % settings.tab_size)
            };
            let mut added = vec![10];
            added.extend(std::iter::repeat_n(9u16, tabs as usize));
            added.extend(std::iter::repeat_n(32u16, spaces as usize));
            added.extend_from_slice(name);
            tracker.changes.push((file, at as u32, at as u32, added));
        } else {
            let mut added = units(", ");
            added.extend_from_slice(name);
            tracker.changes.push((file, end, end, added));
        }
    }

    /// Adds a name to the `{ ... }` of `const { a } = require("m")`.
    fn add_name_to_pattern(&mut self, fixes: &Fixes, tracker: &mut Tracker, fix: &ImportFix, name: &[u16]) {
        let pattern = fix.node;
        let element = if fix.import_kind == 1 { [units("default: "), name.to_vec()].concat() } else { name.to_vec() };
        let elements = self.elements(pattern, F::Elements);
        let Some(&after) = elements.last() else {
            let added = [units("{ "), element, units(" }")].concat();
            tracker.changes.push((pattern.file, self.fix_start(pattern), self.end(pattern), added));
            return;
        };
        let previous = if elements.len() > 1 { elements[elements.len() - 2] } else { Node::NONE };
        self.append_to_list(fixes, tracker, pattern, previous, after, &element);
    }

    /// The specifier the importing file would name a module by.
    /// `getModuleSpecifierEndingPreference`: the extension to write for `target`, when the
    /// first relative import of `file` has one.
    fn written_extension(&mut self, file: u32, target: &str) -> Option<&'static str> {
        let f = &self.program.files[file as usize];
        let written = f.imports.iter().map(|&id| Node { file, id }).filter(|&n| self.kind(n) == k::STRING_LITERAL).find_map(|n| {
            let text = String::from_utf16_lossy(self.text_u16(n));
            let relative = text == "." || text == ".." || text.starts_with("./") || text.starts_with("../") || text.starts_with('/');
            let unsupported = [".mts", ".mjs", ".cts", ".cjs"].iter().any(|e| text.ends_with(e));
            (relative && !unsupported).then(|| [".js", ".jsx", ".ts", ".tsx"].iter().any(|e| text.ends_with(e)))
        });
        if written != Some(true) || self.program.options.written.contains_key("allowImportingTsExtensions") {
            return None;
        }
        let preserve = self.program.options.jsx == Some(1);
        if target.ends_with(".json") {
            None
        } else if target.ends_with(".tsx") || target.ends_with(".jsx") {
            Some(if preserve { ".jsx" } else { ".js" })
        } else {
            Some(".js")
        }
    }

    /// `getSpecifierForModuleSymbol`: the name that the declaration file of `file` gives the
    /// module in `target`.
    pub(crate) fn declared_specifier(&mut self, file: u32, module: SymbolId, target: u32) -> Option<Vec<u16>> {
        if self.program.options.text("outFile").is_some() {
            return super::emit::module_name_of(self.program, target as usize);
        }
        // What the file already calls it comes first.
        let imports = self.program.files[file as usize].imports.clone();
        for id in imports {
            let written = Node { file, id };
            if self.kind(written) == k::STRING_LITERAL && self.resolve_external_module_name(written, written, true) == module {
                return Some(self.text_u16(written).to_vec());
            }
        }
        // A package inside another package cannot be asked for by its name.
        let to = self.program.files[target as usize].file_name.clone();
        let nested = to.split('/').filter(|&part| part == "node_modules").count() > 1;
        if nested {
            let from = self.program.files[file as usize].file_name.clone();
            let mut from_directory: Vec<&str> = from.split('/').collect();
            from_directory.pop();
            let to_parts: Vec<&str> = to.split('/').collect();
            let common = from_directory.iter().zip(&to_parts).take_while(|(a, b)| a == b).count();
            let mut relative = "../".repeat(from_directory.len() - common);
            relative.push_str(&to_parts[common..].join("/"));
            let relative = strip_extension(&relative);
            let relative = relative.strip_suffix("/index").unwrap_or(relative);
            let dot = if relative.starts_with("../") { "" } else { "./" };
            return Some(units(&format!("{dot}{relative}")));
        }
        self.module_specifier(file, ExportInfo { symbol: 0, module, file: Some(target as usize), import_kind: 0, flags: 0 })
    }

    fn module_specifier(&mut self, file: u32, info: ExportInfo) -> Option<Vec<u16>> {
        let Some(target) = info.file else {
            let name = self.atoms.get(self.symbol(info.module).name).to_vec();
            return (name.len() >= 2).then(|| name[1..name.len() - 1].to_vec());
        };
        let from = &self.program.files[file as usize].file_name;
        let to = &self.program.files[target].file_name;
        let classic = self.program.options.emit_module_resolution_kind() == 1;
        if let Some(at) = to.rfind("/node_modules/") {
            let inside = &to[at + "/node_modules/".len()..];
            let mut parts: Vec<&str> = inside.split('/').collect();
            let count = if inside.starts_with('@') { 2 } else { 1 };
            if parts.len() <= count {
                return None;
            }
            let rest = parts.split_off(count).join("/");
            let mut package = parts.join("/");
            if let Some(typed) = package.strip_prefix("@types/") {
                package = typed.to_string();
            }
            let rest = strip_extension(&rest);
            let rest = rest.strip_suffix("/index").unwrap_or(rest);
            return Some(units(&if rest == "index" { package } else { format!("{package}/{rest}") }));
        }
        let mut from_directory: Vec<&str> = from.split('/').collect();
        from_directory.pop();
        let to_parts: Vec<&str> = to.split('/').collect();
        let mut common = 0;
        while common < from_directory.len() && common + 1 < to_parts.len() && from_directory[common] == to_parts[common] {
            common += 1;
        }
        let mut relative = String::new();
        for _ in common..from_directory.len() {
            relative.push_str("../");
        }
        relative.push_str(&to_parts[common..].join("/"));
        let mut relative = strip_extension(&relative).to_string();
        if !relative.starts_with("../") {
            relative = format!("./{relative}");
        }
        let mapping = crate::resolution::Mapping::new(&self.program.options.written);
        if let Some(across) = mapping.across_root_dirs(&from[..from.rfind('/').map_or(0, |at| at + 1)], to) {
            relative = strip_extension(&across).to_string();
        }
        // A file that writes extensions on its imports gets one on a new import too.
        let extension = self.written_extension(file, to);
        if let Some(extension) = extension {
            relative.push_str(extension);
        }
        if !classic && extension.is_none() {
            if let Some(directory) = relative.strip_suffix("/index") {
                relative = directory.to_string();
            }
        }
        if let Some(other) = mapping.specifier(to, &relative, extension) {
            relative = other;
        }
        Some(units(&relative))
    }

    fn add_import(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, fix: &ImportFix, name: &[u16]) {
        let text = self.import_text(fixes.file, fix, name);
        self.insert_imports(fixes, tracker, fix.require, vec![NewImport { specifier: fix.specifier.clone(), order: new_order(fix), text }]);
    }

    /// The declaration that an import fix of kind 3 adds.
    fn import_text(&mut self, file: u32, fix: &ImportFix, name: &[u16]) -> Vec<u16> {
        let quote = self.file_quote(file);
        let mut quoted = vec![quote];
        quoted.extend_from_slice(&fix.specifier);
        quoted.push(quote);
        let braced = || [units("{ "), name.to_vec(), units(" }")].concat();
        let mut import = if fix.require {
            // The formatter that the worker runs puts no spaces around the `=`.
            let bound = match fix.import_kind {
                0 => braced(),
                1 => [units("{ default: "), name.to_vec(), units(" }")].concat(),
                _ => name.to_vec(),
            };
            [units("const "), bound, units("=require("), quoted, units(")")].concat()
        } else {
            let keyword = units(if fix.type_only { "import type " } else { "import " });
            match fix.import_kind {
                3 => [keyword, name.to_vec(), units("=require("), quoted, units(")")].concat(),
                kind => {
                    let bound = match kind {
                        0 => braced(),
                        1 => name.to_vec(),
                        _ => [units("* as "), name.to_vec()].concat(),
                    };
                    [keyword, bound, units(" from "), quoted].concat()
                }
            }
        };
        import.push(u16::from(b';'));
        import
    }

    /// `insertImports`
    fn insert_imports(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, require: bool, mut new: Vec<NewImport>) {
        let file = fixes.file;
        let text = fixes.text;
        let statements = self.elements(self.source_file_node(file), F::Statements);
        let mut imports: Vec<Node> = Vec::new();
        for &s in &statements {
            let wanted = if require {
                // `isRequireVariableStatement`
                self.kind(s) == k::VARIABLE_STATEMENT && {
                    let list = self.child(s, F::DeclarationList);
                    let declarations = self.elements(list, F::Declarations);
                    !declarations.is_empty() && declarations.into_iter().all(|d| self.is_initialized_to_require(d))
                }
            } else {
                self.kind(s) == k::IMPORT_DECLARATION
                    || self.kind(s) == k::IMPORT_EQUALS_DECLARATION && self.kind(self.child(s, F::ModuleReference)) == k::EXTERNAL_MODULE_REFERENCE
            };
            if wanted {
                imports.push(s);
            }
        }
        let specifier_of = |c: &Self, s: Node| -> Vec<u16> {
            if c.kind(s) != k::VARIABLE_STATEMENT {
                return c.specifier_of_import(s);
            }
            let list = c.child(s, F::DeclarationList);
            c.elements(list, F::Declarations).first().map(|&d| c.specifier_of_import(d)).unwrap_or_default()
        };
        let names: Vec<(bool, Vec<u16>)> = imports.iter().map(|&s| (false, specifier_of(self, s))).collect();
        let (comparer, sorted) = detect(&[names]);
        let compare = |a: &[u16], a_order: u8, b: &[u16], b_order: u8| is_relative(a).cmp(&is_relative(b)).then_with(|| comparer(a, b)).then_with(|| a_order.cmp(&b_order));
        new.sort_by(|a, b| compare(&a.specifier, a.order, &b.specifier, b.order));
        if imports.is_empty() {
            let at = self.top_of_file(file);
            let mut added = Vec::new();
            if at != 0 {
                added.push(10);
            }
            for (i, import) in new.into_iter().enumerate() {
                if i > 0 {
                    added.push(10);
                }
                added.extend(import.text);
            }
            if !text.get(at as usize).is_some_and(|&c| ferroedit_ts_syntax::chars::is_line_break(i32::from(c))) {
                added.push(10);
            }
            added.push(10);
            tracker.changes.push((file, at, at, added));
            return;
        }
        let order = |c: &Self, s: Node| -> u8 {
            if c.kind(s) == k::VARIABLE_STATEMENT {
                return 6;
            }
            if c.kind(s) == k::IMPORT_EQUALS_DECLARATION {
                return 5;
            }
            let clause = c.child(s, F::ImportClause);
            if clause.is_none() {
                return 0;
            }
            if c.source(clause)[c.fix_start(clause) as usize..].starts_with(&units("type ")) {
                return 1;
            }
            let bindings = c.child(clause, F::NamedBindings);
            if bindings.is_some() && c.kind(bindings) == k::NAMESPACE_IMPORT {
                2
            } else if c.name(clause).is_some() {
                3
            } else {
                4
            }
        };
        for import in new {
            let index = if sorted {
                imports
                    .iter()
                    .position(|&s| compare(&specifier_of(self, s), order(self, s), &import.specifier, import.order) != std::cmp::Ordering::Less)
                    .unwrap_or(imports.len())
            } else {
                imports.len()
            };
            let mut added = import.text;
            if index == 0 {
                let first = imports[0];
                let at = if statements.first() == Some(&first) { self.fix_start(first) } else { self.adjusted_start(first, 4) };
                added.push(10);
                tracker.changes.push((file, at, at, added));
                continue;
            }
            let previous = imports[index - 1];
            let at = self.adjusted_end(previous, false);
            if self.end(previous) as usize == text.len() {
                added.insert(0, 10);
            }
            added.push(10);
            tracker.changes.push((file, at, at, added));
        }
    }


    /// `getInsertionPositionAtSourceFileTop`
    /// `getQuotePreference`: the quote of the first module specifier, `require` included, else
    /// a double one.
    pub(crate) fn file_quote(&self, file: u32) -> u16 {
        let f = &self.program.files[file as usize];
        let first = f
            .imports
            .iter()
            .map(|&id| Node { file, id })
            .filter(|&n| self.kind(n) == k::STRING_LITERAL)
            .map(|n| self.fix_start(n))
            .min();
        first.map_or(u16::from(b'"'), |at| f.text[at as usize])
    }

    fn top_of_file(&mut self, file: u32) -> u32 {
        let text: &[u16] = &self.program.files[file as usize].text;
        let statements = self.elements(self.source_file_node(file), F::Statements);
        let past_break = |mut at: usize| {
            if text.get(at) == Some(&13) {
                at += 1;
            }
            if text.get(at) == Some(&10) {
                at += 1;
            }
            at as u32
        };
        let prologue = statements
            .iter()
            .copied()
            .take_while(|&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.expression(s)) == k::STRING_LITERAL)
            .last();
        if let Some(prologue) = prologue {
            return past_break(self.end(prologue) as usize);
        }
        let mut position = 0;
        if text.starts_with(&units("#!")) {
            let end = text.iter().position(|&c| c == 10 || c == 13).unwrap_or(text.len());
            position = past_break(end) as usize;
        }
        let ranges = ferroedit_ts_syntax::chars::leading_comment_ranges(text, position);
        let line = |at: usize| text[..at].iter().filter(|&&c| c == 10).count();
        let mut last: Option<(usize, bool)> = None;
        for range in ranges {
            let (from, to) = (range.pos as usize, range.end as usize);
            let written = String::from_utf16_lossy(&text[from..to]);
            let pinned = written.starts_with("/*!") || written.starts_with("/// <");
            if pinned {
                last = Some((to, true));
                continue;
            }
            if let Some((end, was_pinned)) = last {
                if was_pinned || line(from) >= line(end) + 2 {
                    break;
                }
            }
            if let Some(&first) = statements.first() {
                if line(self.fix_start(first) as usize) < line(to) + 2 {
                    break;
                }
            }
            last = Some((to, false));
        }
        match last {
            Some((end, _)) => past_break(end),
            None => position as u32,
        }
    }
}
