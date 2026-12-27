//! TypeScript's `import` quick fix (`services/codefixes/importFixes`) for named and default
//! exports: a new import, a name added to an existing one, or a use of a namespace import.
//! `export =`, UMD globals, promoting a type-only import and `require` are not ported.

use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::*;
use super::Checker;
use crate::generated::flags::symbol_flags as sf;

/// A module that exports the wanted name.
#[derive(Clone, Copy)]
struct ExportInfo {
    symbol: SymbolId,
    module: SymbolId,
    /// The file of the module, or none for an ambient module.
    file: Option<usize>,
    default: bool,
    flags: u32,
}

/// An import fix, before its changes are written.
struct ImportFix {
    /// `ImportFixKind`: 0 uses a namespace import, 2 adds to an import, 3 adds one.
    kind: u8,
    specifier: Vec<u16>,
    /// The namespace to qualify with, or the import clause to add to.
    node: Node,
    prefix: Vec<u16>,
    default: bool,
    type_only: bool,
    /// Whether an `import type` must lose its `type` to take the name.
    promote: bool,
    /// Whether it re-exports and might re-export the importing file.
    reexport_of_importer: bool,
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
        if code == d::_0_refers_to_a_UMD_global_but_the_current_file_is_a_module_Consider_adding_an_import_instead.code
            || code == d::_0_cannot_be_used_as_a_value_because_it_was_imported_using_import_type.code
            || code == d::This_JSX_tag_requires_0_to_be_in_scope_but_it_could_not_be_found.code
        {
            return;
        }
        let token = self.token_for(fixes, start);
        if !token.written || token.kind != k::IDENTIFIER {
            return;
        }
        let node = token.node;
        let file = fixes.file;
        if self.is_in_js_file(node) && !self.is_external_module(file) {
            return;
        }
        let name = self.text_u16(node).to_vec();
        if name == units("default") {
            return;
        }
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
        let groups = self.export_infos(file, &name, meaning);
        let imports = self.existing_imports(file);
        let mut found = Vec::new();
        for group in groups {
            let existing: Vec<(Node, ExportInfo)> = group
                .iter()
                .flat_map(|&info| imports.iter().filter(move |i| i.1 == info.module).map(move |i| (i.0, info)))
                .collect();
            // A namespace import of the module can qualify the name.
            let namespace = existing.iter().find_map(|&(declaration, info)| {
                if info.default {
                    return None;
                }
                let prefix = self.namespace_of_import(declaration)?;
                Some(ImportFix {
                    kind: 0,
                    specifier: Vec::new(),
                    node: declaration,
                    prefix,
                    default: false,
                    type_only: false,
                    promote: false,
                    reexport_of_importer: false,
                })
            });
            found.extend(namespace);
            // An `import type` takes a name used as a type, and another import a value; else
            // the first that can take it.
            let mut add: Option<ImportFix> = None;
            for &(declaration, info) in &existing {
                let as_type_only = self.add_as_type_only(node, info);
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
                continue;
            }
            for (i, info) in group.iter().enumerate() {
                let Some(specifier) = self.module_specifier(file, *info) else { continue };
                let type_only = self.add_as_type_only(node, *info) == 2;
                let reexport_of_importer = i > 0
                    && info.file.is_some_and(|target| {
                        let target = &self.program.files[target].file_name;
                        let base = target.rsplit('/').next().unwrap_or("");
                        strip_extension(base) == "index"
                            && self.program.files[file as usize].file_name.starts_with(crate::program::directory_path(target))
                    });
                found.push(ImportFix {
                    kind: 3,
                    specifier,
                    node: Node::NONE,
                    prefix: Vec::new(),
                    default: info.default,
                    type_only,
                    promote: false,
                    reexport_of_importer,
                });
            }
        }
        let separators = |s: &[u16]| s.iter().filter(|&&c| c == u16::from(b'/')).count();
        found.sort_by(|a, b| {
            a.kind.cmp(&b.kind).then_with(|| {
                if a.kind == 0 || b.kind == 0 {
                    return std::cmp::Ordering::Equal;
                }
                a.reexport_of_importer
                    .cmp(&b.reexport_of_importer)
                    .then_with(|| separators(&a.specifier).cmp(&separators(&b.specifier)))
            })
        });
        for fix in found {
            let mut tracker = Tracker::default();
            let message = match fix.kind {
                0 => {
                    let mut qualified = fix.prefix.clone();
                    qualified.push(u16::from(b'.'));
                    tracker.changes.push((file, token.start, token.start, qualified.clone()));
                    qualified.extend_from_slice(&name);
                    description(d::Change_0_to_1, &[&name, &qualified])
                }
                2 => {
                    self.add_name_to_import(fixes, &mut tracker, &fix, &name);
                    if fix.promote {
                        self.promote_from_type_only(fixes, &mut tracker, fix.node);
                    }
                    description(d::Update_import_from_0, &[&fix.specifier])
                }
                _ => {
                    self.add_import(fixes, &mut tracker, &fix, &name);
                    description(d::Add_import_from_0, &[&fix.specifier])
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
        let mut groups: Vec<(SymbolId, Vec<ExportInfo>)> = Vec::new();
        for (module, target) in modules {
            let exports = self.get_exports_of_module(module);
            let mut found = Vec::new();
            let default = self.table_get(exports, default_atom);
            if default != 0 && self.default_export_named(default, target) == name {
                found.push((default, true));
            }
            let named = self.table_get(exports, atom);
            if named != 0 && atom != default_atom {
                found.push((named, false));
            }
            for (symbol, default) in found {
                let flags = self.get_symbol_flags(symbol);
                if flags & meaning == 0 {
                    continue;
                }
                let resolved = if self.symbol(symbol).flags & sf::ALIAS != 0 { self.resolve_alias(symbol) } else { symbol };
                let info = ExportInfo { symbol, module, file: target, default, flags };
                match groups.iter_mut().find(|g| g.0 == resolved) {
                    Some(group) => group.1.push(info),
                    None => groups.push((resolved, vec![info])),
                }
            }
        }
        groups.into_iter().map(|g| g.1).collect()
    }

    /// The name a default export is imported by: its own, or its file's.
    fn default_export_named(&mut self, symbol: SymbolId, file: Option<usize>) -> Vec<u16> {
        let resolved = if self.symbol(symbol).flags & sf::ALIAS != 0 { self.resolve_alias(symbol) } else { symbol };
        for s in [symbol, resolved] {
            let local = self.get_local_symbol_for_export_default(s);
            let s = if local != 0 { local } else { s };
            let name = self.symbol_name(s);
            let text = String::from_utf16_lossy(&name);
            if !matches!(text.as_str(), "default" | "export=" | "__export" | "__function" | "__class" | "__object") && !text.starts_with('"') {
                return name;
            }
        }
        for declaration in self.symbol(symbol).declarations.clone() {
            if self.kind(declaration) == k::EXPORT_ASSIGNMENT {
                let expression = self.expression(declaration);
                if self.kind(expression) == k::IDENTIFIER {
                    return self.text_u16(expression).to_vec();
                }
            }
        }
        let Some(file) = file else { return Vec::new() };
        let path = &self.program.files[file].file_name;
        let mut base = strip_extension(path.rsplit('/').next().unwrap_or(""));
        if base == "index" {
            base = path.rsplit('/').nth(1).unwrap_or(base);
        }
        // `moduleSpecifierToValidIdentifier`
        let mut out = String::new();
        let mut upper = false;
        for c in base.chars() {
            if c.is_alphanumeric() || c == '_' || c == '$' {
                if out.is_empty() && c.is_ascii_digit() {
                    out.push('_');
                }
                out.extend(if upper { c.to_uppercase().next() } else { Some(c) });
                upper = false;
            } else {
                upper = !out.is_empty();
            }
        }
        units(&out)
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
        out
    }

    fn namespace_of_import(&self, declaration: Node) -> Option<Vec<u16>> {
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
        } else if self.program.options.verbatim_module_syntax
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
        if clause_type_only && !(!info.default && self.child(clause, F::NamedBindings).is_some()) {
            return None;
        }
        let bindings = self.child(clause, F::NamedBindings);
        if info.default && (self.name(clause).is_some() || as_type_only == 2 && bindings.is_some()) {
            return None;
        }
        if !info.default && bindings.is_some() && self.kind(bindings) == k::NAMESPACE_IMPORT {
            return None;
        }
        let specifier = self.text_u16(self.child(declaration, F::ModuleSpecifier)).to_vec();
        Some(ImportFix {
            kind: 2,
            specifier,
            node: clause,
            prefix: Vec::new(),
            default: info.default,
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
        let default = fix.default;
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
        let end = self.end(after);
        let after_start = self.fix_start(after);
        let brace = self.end(bindings);
        let multiline = elements.len() > 1 && line_start(self.fix_start(elements[index - 2])) != line_start(after_start)
            || line_start(self.fix_start(bindings)) != line_start(brace);
        if multiline {
            tracker.changes.push((file, end, end, units(",")));
            let mut at = ferroedit_ts_syntax::chars::skip_trivia_ex(text, end as usize, true, false, false);
            while at != end as usize && at > 0 && ferroedit_ts_syntax::chars::is_line_break(i32::from(text[at - 1])) {
                at -= 1;
            }
            let mut added = vec![10];
            added.extend(indentation(column(after_start)));
            added.extend_from_slice(name);
            tracker.changes.push((file, at as u32, at as u32, added));
        } else {
            let mut added = units(", ");
            added.extend_from_slice(name);
            tracker.changes.push((file, end, end, added));
        }
    }

    /// The specifier the importing file would name a module by.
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
        if !classic {
            if let Some(directory) = relative.strip_suffix("/index") {
                relative = directory.to_string();
            }
        }
        Some(units(&relative))
    }

    fn add_import(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, fix: &ImportFix, name: &[u16]) {
        let file = fixes.file;
        let text = fixes.text;
        let statements = self.elements(self.source_file_node(file), F::Statements);
        let imports: Vec<Node> = statements
            .iter()
            .copied()
            .filter(|&s| {
                self.kind(s) == k::IMPORT_DECLARATION
                    || self.kind(s) == k::IMPORT_EQUALS_DECLARATION && self.kind(self.child(s, F::ModuleReference)) == k::EXTERNAL_MODULE_REFERENCE
            })
            .collect();
        let specifier_of = |c: &Self, s: Node| -> Vec<u16> {
            let specifier = if c.kind(s) == k::IMPORT_DECLARATION { c.child(s, F::ModuleSpecifier) } else { c.expression(c.child(s, F::ModuleReference)) };
            if specifier.is_some() && c.kind(specifier) == k::STRING_LITERAL { c.text_u16(specifier).to_vec() } else { Vec::new() }
        };
        let quote = self.file_quote(file);
        let mut import = units(if fix.type_only { "import type " } else { "import " });
        if fix.default {
            import.extend_from_slice(name);
        } else {
            import.extend(units("{ "));
            import.extend_from_slice(name);
            import.extend(units(" }"));
        }
        import.extend(units(" from "));
        import.push(quote);
        import.extend_from_slice(&fix.specifier);
        import.push(quote);
        import.push(u16::from(b';'));
        if imports.is_empty() {
            let at = self.top_of_file(file);
            let mut added = Vec::new();
            if at != 0 {
                added.push(10);
            }
            added.extend(import);
            if !text.get(at as usize).is_some_and(|&c| ferroedit_ts_syntax::chars::is_line_break(i32::from(c))) {
                added.push(10);
            }
            added.push(10);
            tracker.changes.push((file, at, at, added));
            return;
        }
        let names: Vec<(bool, Vec<u16>)> = imports.iter().map(|&s| (false, specifier_of(self, s))).collect();
        let (comparer, sorted) = detect(&[names]);
        let order = |c: &Self, s: Node| -> u8 {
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
        let new_order = if fix.type_only { 1 } else if fix.default { 3 } else { 4 };
        let index = if sorted {
            imports
                .iter()
                .position(|&s| {
                    let other = specifier_of(self, s);
                    is_relative(&other)
                        .cmp(&is_relative(&fix.specifier))
                        .then_with(|| comparer(&other, &fix.specifier))
                        .then_with(|| order(self, s).cmp(&new_order))
                        == std::cmp::Ordering::Greater
                })
                .unwrap_or(imports.len())
        } else {
            imports.len()
        };
        if index == 0 {
            let first = imports[0];
            let at = if statements.first() == Some(&first) { self.fix_start(first) } else { self.adjusted_start(first, 4) };
            import.push(10);
            tracker.changes.push((file, at, at, import));
            return;
        }
        let previous = imports[index - 1];
        let at = self.adjusted_end(previous, false);
        let mut added = Vec::new();
        if self.end(previous) as usize == text.len() {
            added.push(10);
        }
        added.extend(import);
        added.push(10);
        tracker.changes.push((file, at, at, added));
    }

    /// `getInsertionPositionAtSourceFileTop`
    /// `getQuotePreference`: the quotes of the file's first module specifier, else double ones.
    pub(crate) fn file_quote(&mut self, file: u32) -> u16 {
        let statements = self.elements(self.source_file_node(file), F::Statements);
        statements
            .iter()
            .find_map(|&s| {
                let specifier = match self.kind(s) {
                    k::IMPORT_DECLARATION | k::EXPORT_DECLARATION => self.child(s, F::ModuleSpecifier),
                    k::IMPORT_EQUALS_DECLARATION if self.kind(self.child(s, F::ModuleReference)) == k::EXTERNAL_MODULE_REFERENCE => {
                        self.expression(self.child(s, F::ModuleReference))
                    }
                    _ => Node::NONE,
                };
                (specifier.is_some() && self.kind(specifier) == k::STRING_LITERAL)
                    .then(|| self.program.files[file as usize].text[self.fix_start(specifier) as usize])
            })
            .unwrap_or(u16::from(b'"'))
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
