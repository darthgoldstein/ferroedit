//! `convertToEsModule`: what a CommonJS file requires and exports, written as imports and
//! exports.

use std::collections::{HashMap, HashSet};

use ferroedit_ts_syntax::chars::{is_identifier_part, is_identifier_start};
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::*;
use super::print::quoted;
use super::Checker;
use crate::generated::flags::symbol_flags as sf;

/// The names a new declaration must keep clear of.
struct Identifiers {
    original: HashMap<Vec<u16>, Vec<Node>>,
    additional: HashSet<Vec<u16>>,
}

impl Identifiers {
    /// `makeUniqueName`
    fn unique(&mut self, mut name: Vec<u16>) -> Vec<u16> {
        while self.original.contains_key(&name) || self.additional.contains(&name) {
            name.insert(0, u16::from(b'_'));
        }
        self.additional.insert(name.clone());
        name
    }
}

/// The accesses that an import lets be written as a plain name, in the order they were found.
type UseSites = Vec<(Node, Vec<u16>)>;

fn is_reserved_word(text: &[u16]) -> bool {
    ferroedit_ts_syntax::scanner::string_to_token(text).is_some_and(|t| (k::BREAK_KEYWORD..=k::YIELD_KEYWORD).contains(&t))
}

/// `moduleSpecifierToValidIdentifier`
fn module_identifier(specifier: &[u16]) -> Vec<u16> {
    let text = String::from_utf16_lossy(specifier);
    let extensions = [".d.ts", ".d.mts", ".d.cts", ".mjs", ".mts", ".cjs", ".cts", ".ts", ".js", ".tsx", ".jsx", ".json"];
    let without = extensions.iter().find_map(|e| text.strip_suffix(e)).unwrap_or(&text);
    let without = without.strip_suffix("/index").unwrap_or(without);
    let base: Vec<u16> = without.rsplit(['/', '\\']).next().unwrap_or("").encode_utf16().collect();
    let mut result = Vec::new();
    let mut last_valid = true;
    for (i, &c) in base.iter().enumerate() {
        let valid = if i == 0 { is_identifier_start(i32::from(c), 99) } else { is_identifier_part(i32::from(c), 99) };
        if valid {
            if !last_valid && i > 0 {
                result.extend(String::from_utf16_lossy(&[c]).to_uppercase().encode_utf16());
            } else {
                result.push(c);
            }
        }
        last_valid = valid;
    }
    if is_reserved_word(&result) {
        result.insert(0, u16::from(b'_'));
    } else if result.is_empty() {
        result = units("_");
    }
    result
}

impl<'p> Checker<'p> {
    pub(crate) fn fix_convert_to_es_module(&mut self, fixes: &mut Fixes<'p>, out: &mut Vec<CodeFix>) {
        let file = fixes.file;
        let root = self.source_file_node(file);
        let mut identifiers = Identifiers { original: HashMap::new(), additional: HashSet::new() };
        self.free_identifiers(root, &mut identifiers);
        let mut tracker = Tracker::default();

        // Names that are exported and also mean something of their own.
        let mut accesses = Vec::new();
        self.export_references(root, &mut accesses);
        let mut renames: HashMap<Vec<u16>, Vec<u16>> = HashMap::new();
        for &(access, _) in &accesses {
            let name = self.name(access);
            let text = self.text_u16(name).to_vec();
            if renames.contains_key(&text) {
                continue;
            }
            let reserved = is_reserved_word(&text);
            let resolves = reserved || {
                let atom = self.text(name);
                self.resolve_name(access, atom, sf::VALUE, None, false, true) != 0
            };
            if resolves {
                let unique = identifiers.unique([units("_"), text.clone()].concat());
                renames.insert(text, unique);
            }
        }
        for &(access, assigned) in &accesses {
            if !assigned {
                let name = self.name(access);
                let text = self.text_u16(name).to_vec();
                let written = renames.get(&text).cloned().unwrap_or(text);
                tracker.changes.push((file, self.fix_start(access), self.end(access), written));
            }
        }

        let statements = self.elements(root, F::Statements);
        let mut use_sites: UseSites = Vec::new();
        for &statement in &statements {
            if self.kind(statement) == k::VARIABLE_STATEMENT {
                self.convert_variable_statement(fixes, &mut tracker, statement, &mut identifiers, &mut use_sites);
            }
        }
        let mut default_changed = false;
        for &statement in &statements {
            if self.kind(statement) != k::EXPRESSION_STATEMENT {
                continue;
            }
            let expression = self.expression(statement);
            match self.kind(expression) {
                k::CALL_EXPRESSION if self.is_require_call(expression, true) => {
                    let specifier = self.elements(expression, F::Arguments)[0];
                    let text = [units("import "), self.text_of_node(specifier), units(";")].concat();
                    self.replace_with_nodes(fixes, &mut tracker, statement, &[text]);
                }
                k::BINARY_EXPRESSION if self.kind(self.child(expression, F::OperatorToken)) == k::EQUALS_TOKEN => {
                    default_changed |= self.convert_export_assignment(fixes, &mut tracker, expression, &renames, &mut use_sites);
                }
                _ => {}
            }
        }
        for (original, replacement) in use_sites {
            tracker.changes.push((file, self.fix_start(original), self.end(original), replacement));
        }
        if default_changed {
            self.fix_importers_of_module_exports(fixes, &mut tracker);
        }
        self.fix(fixes, tracker, "convertToEsModule", description(d::Convert_to_ES_module, &[]), out);
    }

    /// `collectFreeIdentifiers`
    fn free_identifiers(&mut self, node: Node, identifiers: &mut Identifiers) {
        if self.kind(node) == k::IDENTIFIER {
            let parent = self.parent(node);
            let free = match self.kind(parent) {
                k::PROPERTY_ACCESS_EXPRESSION => self.name(parent) != node,
                k::BINDING_ELEMENT | k::IMPORT_SPECIFIER => self.child(parent, F::PropertyName) != node,
                _ => true,
            };
            if free {
                identifiers.original.entry(self.text_u16(node).to_vec()).or_default().push(node);
            }
        }
        for child in self.children(node) {
            self.free_identifiers(child, identifiers);
        }
    }

    /// `forEachExportReference`: each `exports.name`, and whether it is assigned to.
    fn export_references(&mut self, node: Node, found: &mut Vec<(Node, bool)>) {
        if self.kind(node) == k::PROPERTY_ACCESS_EXPRESSION {
            let expression = self.expression(node);
            let name = self.name(node);
            if self.kind(name) == k::IDENTIFIER && self.is_exports_or_alias(expression) {
                let parent = self.parent(node);
                let assigned = self.kind(parent) == k::BINARY_EXPRESSION
                    && self.child(parent, F::Left) == node
                    && self.kind(self.child(parent, F::OperatorToken)) == k::EQUALS_TOKEN;
                found.push((node, assigned));
            }
        }
        for child in self.children(node) {
            self.export_references(child, found);
        }
    }

    /// `isExportsOrModuleExportsOrAlias`
    fn is_exports_or_alias(&mut self, node: Node) -> bool {
        let mut queue = vec![node];
        let mut next = 0;
        while next < queue.len() && next < 100 {
            let node = queue[next];
            next += 1;
            if u::is_exports_identifier(self.tree(node), node.id) || u::is_module_exports_access_expression(self.tree(node), node.id) {
                return true;
            }
            if self.kind(node) != k::IDENTIFIER {
                continue;
            }
            let root = self.source_file_node(node.file);
            let atom = self.text(node);
            let locals = self.node_locals(root);
            let symbol = if locals != 0 { self.tables[locals as usize].entries.get(&atom).copied().unwrap_or(0) } else { 0 };
            if symbol == 0 {
                continue;
            }
            let declaration = self.symbol(symbol).value_declaration;
            if declaration.is_none() || self.kind(declaration) != k::VARIABLE_DECLARATION {
                continue;
            }
            let initializer = self.child(declaration, F::Initializer);
            if initializer.is_none() {
                continue;
            }
            queue.push(initializer);
            if self.kind(initializer) == k::BINARY_EXPRESSION && self.kind(self.child(initializer, F::OperatorToken)) == k::EQUALS_TOKEN {
                queue.push(self.child(initializer, F::Left));
                queue.push(self.child(initializer, F::Right));
            }
        }
        false
    }

    /// `replaceNodeWithNodes`: each written by itself, one to a line.
    fn replace_with_nodes(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, old: Node, texts: &[Vec<u16>]) {
        let from = self.fix_start(old);
        let written: Vec<Vec<u16>> = texts.iter().map(|t| self.formatted_class(fixes, t, from)).collect();
        let mut text = Vec::new();
        for (i, node) in written.into_iter().enumerate() {
            if i > 0 {
                text.push(10);
            }
            text.extend(node);
        }
        tracker.changes.push((fixes.file, from, self.end(old), text));
    }

    /// The source of a node with the accesses that an import replaced written as their names.
    fn source_without_use_sites(&mut self, fixes: &Fixes<'p>, node: Node, use_sites: &mut UseSites) -> Vec<u16> {
        let (from, to) = (self.fix_start(node), self.end(node));
        let mut inside: Vec<(u32, u32, Vec<u16>)> = Vec::new();
        use_sites.retain(|(original, replacement)| {
            let (start, end) = (self.fix_start(*original), self.end(*original));
            if original.file == node.file && start >= from && end <= to {
                inside.push((start, end, replacement.clone()));
                false
            } else {
                true
            }
        });
        let mut text = self.printed_source(fixes, node);
        if !inside.is_empty() {
            // Applied to the source, from the end, and printed after.
            let mut source = fixes.text[from as usize..to as usize].to_vec();
            inside.sort_by_key(|i| std::cmp::Reverse(i.0));
            for (start, end, replacement) in inside {
                source.splice((start - from) as usize..(end - from) as usize, replacement);
            }
            text = source;
        }
        text
    }

    /// The `import` or `const` that stands for one declaration that requires.
    fn convert_variable_statement(
        &mut self,
        fixes: &mut Fixes<'p>,
        tracker: &mut Tracker,
        statement: Node,
        identifiers: &mut Identifiers,
        use_sites: &mut UseSites,
    ) {
        let list = self.child(statement, F::DeclarationList);
        let flags = self.node_flags(list);
        let keyword = if flags & 2 != 0 { "const " } else if flags & 1 != 0 { "let " } else { "var " };
        let mut found = false;
        let mut texts = Vec::new();
        let mut sites = Vec::new();
        for declaration in self.elements(list, F::Declarations) {
            let name = self.name(declaration);
            let initializer = self.child(declaration, F::Initializer);
            if initializer.is_some() {
                if self.is_exports_or_alias(initializer) {
                    found = true;
                    continue;
                }
                if self.kind(initializer) == k::CALL_EXPRESSION && self.is_require_call(initializer, true) {
                    found = true;
                    let specifier = self.elements(initializer, F::Arguments)[0];
                    self.convert_single_import(fixes, name, specifier, identifiers, &mut texts, &mut sites);
                    continue;
                }
                if self.kind(initializer) == k::PROPERTY_ACCESS_EXPRESSION {
                    let call = self.expression(initializer);
                    if self.kind(call) == k::CALL_EXPRESSION && self.is_require_call(call, true) {
                        found = true;
                        let specifier = self.elements(call, F::Arguments)[0];
                        let property = self.name(initializer);
                        let property = self.text_u16(property).to_vec();
                        if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
                            let temporary = identifiers.unique(property.clone());
                            texts.push(self.single_import(&temporary, &property, specifier));
                            let pattern = self.printed_source(fixes, name);
                            texts.push([units("const "), pattern, units(" = "), temporary, units(";")].concat());
                        } else {
                            let local = self.text_u16(name).to_vec();
                            texts.push(self.single_import(&local, &property, specifier));
                        }
                        continue;
                    }
                }
            }
            let declaration = self.printed_source(fixes, declaration);
            texts.push([units(keyword), declaration, units(";")].concat());
        }
        if found {
            self.replace_with_nodes(fixes, tracker, statement, &texts);
            use_sites.extend(sites);
        }
    }

    /// `makeSingleImport`
    fn single_import(&mut self, local: &[u16], property: &[u16], specifier: Node) -> Vec<u16> {
        let from = [units(" from "), self.text_of_node(specifier), units(";")].concat();
        if property == units("default").as_slice() {
            [units("import "), local.to_vec(), from].concat()
        } else if property == local {
            [units("import { "), local.to_vec(), units(" }"), from].concat()
        } else {
            [units("import { "), property.to_vec(), units(" as "), local.to_vec(), units(" }"), from].concat()
        }
    }

    /// `convertSingleImport`
    fn convert_single_import(
        &mut self,
        fixes: &mut Fixes<'p>,
        name: Node,
        specifier: Node,
        identifiers: &mut Identifiers,
        texts: &mut Vec<Vec<u16>>,
        use_sites: &mut UseSites,
    ) {
        let from = [units(" from "), self.text_of_node(specifier), units(";")].concat();
        match self.kind(name) {
            k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN => {
                if self.kind(name) == k::OBJECT_BINDING_PATTERN {
                    let mut specifiers = Vec::new();
                    let plain = self.elements(name, F::Elements).into_iter().all(|element| {
                        let property = self.child(element, F::PropertyName);
                        let local = self.name(element);
                        if self.child(element, F::DotDotDotToken).is_some()
                            || self.child(element, F::Initializer).is_some()
                            || property.is_some() && self.kind(property) != k::IDENTIFIER
                            || self.kind(local) != k::IDENTIFIER
                        {
                            return false;
                        }
                        let local = self.text_u16(local).to_vec();
                        let written = if property.is_some() && self.text_u16(property) != local.as_slice() {
                            [self.text_u16(property).to_vec(), units(" as "), local].concat()
                        } else {
                            local
                        };
                        specifiers.push(written);
                        true
                    });
                    if plain {
                        texts.push(if specifiers.is_empty() {
                            [units("import"), from].concat()
                        } else {
                            [units("import { "), specifiers.join(&units(", ")[..]), units(" }"), from].concat()
                        });
                        return;
                    }
                }
                let value = self.text_u16(specifier).to_vec();
                let temporary = identifiers.unique(module_identifier(&value));
                texts.push([units("import "), temporary.clone(), from].concat());
                let pattern = self.printed_source(fixes, name);
                texts.push([units("const "), pattern, units(" = "), temporary, units(";")].concat());
            }
            k::IDENTIFIER => {
                // What the name is used for says which imports it needs.
                let symbol = self.get_symbol_at_location(name);
                let text = self.text_u16(name).to_vec();
                let uses = identifiers.original.get(&text).cloned().unwrap_or_default();
                let mut named: Vec<(Vec<u16>, Vec<u16>)> = Vec::new();
                let mut needs_default = false;
                for used in uses {
                    if used == name || self.get_symbol_at_location(used) != symbol {
                        continue;
                    }
                    let parent = self.parent(used);
                    if self.kind(parent) != k::PROPERTY_ACCESS_EXPRESSION {
                        needs_default = true;
                        continue;
                    }
                    let property = self.name(parent);
                    let property = self.text_u16(property).to_vec();
                    if property == units("default") {
                        needs_default = true;
                        use_sites.push((parent, text.clone()));
                    } else {
                        let local = match named.iter().find(|(p, _)| *p == property) {
                            Some((_, local)) => local.clone(),
                            None => {
                                let local = identifiers.unique(property.clone());
                                named.push((property, local.clone()));
                                local
                            }
                        };
                        use_sites.push((parent, local));
                    }
                }
                let bindings: Vec<Vec<u16>> = named
                    .iter()
                    .map(|(property, local)| if property == local { local.clone() } else { [property.clone(), units(" as "), local.clone()].concat() })
                    .collect();
                let braces = (!bindings.is_empty()).then(|| [units("{ "), bindings.join(&units(", ")[..]), units(" }")].concat());
                let clause = match braces {
                    Some(braces) if needs_default => [text, units(", "), braces].concat(),
                    Some(braces) => braces,
                    None => text,
                };
                texts.push([units("import "), clause, from].concat());
            }
            _ => {}
        }
    }

    /// `functionExpressionToDeclaration`
    fn function_as_declaration(&mut self, fixes: &Fixes<'p>, name: &[u16], function: Node, use_sites: &mut UseSites) -> Vec<u16> {
        let mut text = units("export ");
        if self.has_modifier(function, crate::generated::flags::modifier_flags::ASYNC) {
            text.extend(units("async "));
        }
        text.extend(units("function"));
        if self.child(function, F::AsteriskToken).is_some() {
            text.push(u16::from(b'*'));
        }
        text.push(32);
        text.extend_from_slice(name);
        let type_parameters = self.elements(function, F::TypeParameters);
        if let (Some(&first), Some(&last)) = (type_parameters.first(), type_parameters.last()) {
            text.push(u16::from(b'<'));
            text.extend_from_slice(&fixes.text[self.fix_start(first) as usize..self.end(last) as usize]);
            text.push(u16::from(b'>'));
        }
        text.push(u16::from(b'('));
        let parameters = self.elements(function, F::Parameters);
        if let (Some(&first), Some(&last)) = (parameters.first(), parameters.last()) {
            text.extend_from_slice(&fixes.text[self.fix_start(first) as usize..self.end(last) as usize]);
        }
        text.push(u16::from(b')'));
        let written = self.child(function, F::Type);
        if written.is_some() {
            text.extend(units(": "));
            text.extend(self.text_of_node(written));
        }
        text.push(32);
        let body = self.body(function);
        if self.kind(body) == k::BLOCK {
            text.extend(self.source_without_use_sites(fixes, body, use_sites));
        } else {
            text.extend(units("{ return "));
            text.extend(self.source_without_use_sites(fixes, body, use_sites));
            text.extend(units("; }"));
        }
        text
    }

    /// `classExpressionToDeclaration`
    fn class_as_declaration(&mut self, fixes: &Fixes<'p>, name: &[u16], class: Node, use_sites: &mut UseSites) -> Vec<u16> {
        // From the first thing after the name, or after the keyword, to the end.
        let source = self.source_without_use_sites(fixes, class, use_sites);
        let keyword = units("class");
        let at = source.windows(keyword.len()).position(|w| w == keyword.as_slice()).map_or(0, |at| at + keyword.len());
        let mut rest = source[at..].to_vec();
        let written = self.name(class);
        if written.is_some() {
            let written = self.text_u16(written).to_vec();
            if let Some(at) = rest.windows(written.len()).position(|w| w == written.as_slice()) {
                rest.drain(..at + written.len());
            }
        }
        while rest.first() == Some(&32) {
            rest.remove(0);
        }
        [units("export class "), name.to_vec(), units(" "), rest].concat()
    }

    /// `convertExportsDotXEquals_replaceNode`
    fn export_of_value(&mut self, fixes: &Fixes<'p>, name: &[u16], value: Node, use_sites: &mut UseSites) -> Vec<u16> {
        match self.kind(value) {
            k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION => {
                let own = self.name(value);
                if self.kind(value) != k::FUNCTION_EXPRESSION || own.is_none() || self.text_u16(own) == name {
                    return self.function_as_declaration(fixes, name, value, use_sites);
                }
            }
            k::CLASS_EXPRESSION => return self.class_as_declaration(fixes, name, value, use_sites),
            _ => {}
        }
        let value = self.source_without_use_sites(fixes, value, use_sites);
        [units("export const "), name.to_vec(), units(" = "), value, units(";")].concat()
    }

    /// `convertAssignment`; `true` where the module's whole value became its default export.
    fn convert_export_assignment(
        &mut self,
        fixes: &mut Fixes<'p>,
        tracker: &mut Tracker,
        assignment: Node,
        renames: &HashMap<Vec<u16>, Vec<u16>>,
        use_sites: &mut UseSites,
    ) -> bool {
        let left = self.child(assignment, F::Left);
        let right = self.child(assignment, F::Right);
        if self.kind(left) != k::PROPERTY_ACCESS_EXPRESSION {
            return false;
        }
        let statement = self.parent(assignment);
        if self.is_exports_or_alias(left) {
            if self.is_exports_or_alias(right) {
                let mut in_lists = Vec::new();
                self.delete_declaration(fixes, tracker, &mut in_lists, statement);
                return false;
            }
            if self.kind(right) == k::OBJECT_LITERAL_EXPRESSION {
                let properties = self.elements(right, F::Properties);
                let plain = properties.iter().all(|&p| {
                    matches!(self.kind(p), k::PROPERTY_ASSIGNMENT | k::METHOD_DECLARATION) && self.kind(self.name(p)) == k::IDENTIFIER
                });
                if plain {
                    let mut texts = Vec::new();
                    for property in properties {
                        let name = self.name(property);
                        let name = self.text_u16(name).to_vec();
                        texts.push(if self.kind(property) == k::PROPERTY_ASSIGNMENT {
                            let value = self.child(property, F::Initializer);
                            self.export_of_value(fixes, &name, value, use_sites)
                        } else {
                            self.function_as_declaration(fixes, &name, property, use_sites)
                        });
                    }
                    self.replace_with_nodes(fixes, tracker, statement, &texts);
                    return false;
                }
            } else if self.kind(right) == k::CALL_EXPRESSION && self.is_require_call(right, true) {
                // `convertReExportAll`
                let specifier = self.elements(right, F::Arguments)[0];
                let value = self.text_u16(specifier).to_vec();
                let module = self.get_symbol_at_location(specifier);
                let exports = if module != 0 { self.symbol(module).exports } else { 0 };
                let names: Vec<Vec<u16>> = if exports != 0 {
                    self.table_symbols(exports).into_iter().map(|s| self.symbol_name(s)).collect()
                } else {
                    Vec::new()
                };
                let from = [units(" from "), quoted(&value, 34), units(";")].concat();
                let star = [units("export *"), from.clone()].concat();
                let default = [units("export { default }"), from].concat();
                let (texts, changed) = if names.contains(&units("export=")) {
                    (vec![default], true)
                } else if !names.contains(&units("default")) {
                    (vec![star], false)
                } else if names.len() > 1 {
                    (vec![star, default], true)
                } else {
                    (vec![default], true)
                };
                self.replace_with_nodes(fixes, tracker, statement, &texts);
                return changed;
            }
            tracker.changes.push((fixes.file, self.fix_start(left), self.pos(right), units("export default")));
            return true;
        }
        let object = self.expression(left);
        if !self.is_exports_or_alias(object) {
            return false;
        }
        let name = self.name(left);
        let name = self.text_u16(name).to_vec();
        if let Some(local) = renames.get(&name) {
            let value = self.source_without_use_sites(fixes, right, use_sites);
            let texts = [
                [units("const "), local.clone(), units(" = "), value, units(";")].concat(),
                [units("export { "), local.clone(), units(" as "), name, units(" };")].concat(),
            ];
            self.replace_with_nodes(fixes, tracker, statement, &texts);
            return false;
        }
        // `convertExportsPropertyAssignment`
        let own = if matches!(self.kind(right), k::FUNCTION_EXPRESSION | k::CLASS_EXPRESSION) { self.name(right) } else { Node::NONE };
        let declares = matches!(self.kind(right), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::CLASS_EXPRESSION)
            && (own.is_none() || self.text_u16(own) == name.as_slice());
        if !declares {
            // The object and its dot become the keywords, and comments above them go with them.
            let mut dot = self.end(object) as usize;
            while fixes.text.get(dot).is_some_and(|&c| c != u16::from(b'.')) {
                dot += 1;
            }
            tracker.changes.push((fixes.file, self.adjusted_start(object, 4), dot as u32 + 1, units("export const ")));
            return false;
        }
        let start = self.fix_start(right);
        tracker.changes.push((fixes.file, self.fix_start(left), start, units("export ")));
        if own.is_none() {
            self.insert_name(fixes, tracker, right, &name);
        }
        if statement.is_some() && self.kind(statement) == k::EXPRESSION_STATEMENT {
            let end = self.end(statement);
            if end > 0 && fixes.text.get(end as usize - 1) == Some(&u16::from(b';')) {
                tracker.changes.push((fixes.file, end - 1, end, Vec::new()));
            }
        }
        false
    }

    /// `insertName`
    fn insert_name(&mut self, fixes: &Fixes<'p>, tracker: &mut Tracker, node: Node, name: &[u16]) {
        let file = fixes.file;
        if self.kind(node) != k::ARROW_FUNCTION {
            let keyword = units(if self.kind(node) == k::CLASS_EXPRESSION { "class" } else { "function" });
            let from = self.fix_start(node) as usize;
            let at = fixes.text[from..self.end(node) as usize].windows(keyword.len()).position(|w| w == keyword.as_slice());
            if let Some(at) = at {
                let at = (from + at + keyword.len()) as u32;
                tracker.changes.push((file, at, at, [units(" "), name.to_vec()].concat()));
            }
            return;
        }
        let parameters = self.elements(node, F::Parameters);
        let body = self.body(node);
        let arrow = self.child(node, F::EqualsGreaterThanToken);
        let start = self.fix_start(node) as usize;
        let body_start = self.fix_start(body) as usize;
        let open = fixes.text[start..body_start].iter().position(|&c| c == u16::from(b'(')).map(|at| start + at);
        let parenthesized = open.is_some_and(|open| parameters.first().is_none_or(|&p| open < self.fix_start(p) as usize));
        match open {
            Some(open) if parenthesized => {
                let at = open as u32;
                tracker.changes.push((file, at, at, [units("function "), name.to_vec()].concat()));
                let mut from = self.fix_start(arrow) as usize;
                let end = self.end(arrow) as usize;
                while from > 0 && matches!(fixes.text[from - 1], 9 | 32) {
                    from -= 1;
                }
                tracker.changes.push((file, from as u32, end as u32, Vec::new()));
            }
            _ => {
                let Some(&first) = parameters.first() else { return };
                let at = self.fix_start(first);
                tracker.changes.push((file, at, at, [units("function "), name.to_vec(), units("(")].concat()));
                tracker.changes.push((file, self.pos(arrow), self.end(arrow), units(")")));
            }
        }
        if self.kind(body) != k::BLOCK {
            let at = self.fix_start(body);
            tracker.changes.push((file, at, at, units("{ return ")));
            let at = self.end(body);
            tracker.changes.push((file, at, at, units("; }")));
        }
    }

    /// `fixImportOfModuleExports`
    fn fix_importers_of_module_exports(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker) {
        let exporting = fixes.file as usize;
        for file in 0..self.program.files.len() {
            let imports: Vec<_> = self.program.files[file].imports.clone();
            for id in imports {
                let specifier = Node { file: file as u32, id };
                let value = String::from_utf16_lossy(self.text_u16(specifier));
                if self.program.files[file].resolved_imports.get(&value) != Some(&exporting) {
                    continue;
                }
                let parent = self.parent(specifier);
                if self.kind(parent) == k::EXTERNAL_MODULE_REFERENCE {
                    let import = self.parent(parent);
                    let name = self.name(import);
                    let text = [units("import "), self.text_of_node(name), units(" from "), self.text_of_node(specifier), units(";")].concat();
                    tracker.changes.push((file as u32, self.fix_start(import), self.end(import), text));
                } else if self.kind(parent) == k::CALL_EXPRESSION && self.is_require_call(parent, false) {
                    let mut text = self.program.files[file].text[self.fix_start(parent) as usize..self.end(parent) as usize].to_vec();
                    text.extend(units(".default"));
                    tracker.changes.push((file as u32, self.fix_start(parent), self.end(parent), text));
                }
            }
        }
    }
}
