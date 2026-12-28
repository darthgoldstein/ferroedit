//! TypeScript's `fixUnreferenceableDecoratorMetadata` quick fix: a type that a decorated
//! signature names is imported as a namespace, or for its type only.

use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::Node;
use super::es_module::module_identifier;
use super::Checker;
use crate::generated::flags::symbol_flags as sf;

const NAME: &str = "fixUnreferenceableDecoratorMetadata";

impl<'p> Checker<'p> {
    pub(crate) fn fix_decorator_metadata(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start).node;
        if token.is_none() || self.kind(token) != k::IDENTIFIER || self.kind(self.parent(token)) != k::TYPE_REFERENCE {
            return;
        }
        let symbol = self.get_symbol_at_location(token);
        if symbol == 0 {
            return;
        }
        let declarations = self.symbol(symbol).declarations.to_vec();
        let found = declarations.into_iter().find(|&n| matches!(self.kind(n), k::IMPORT_CLAUSE | k::IMPORT_SPECIFIER | k::IMPORT_EQUALS_DECLARATION));
        let Some(import) = found else { return };
        if self.kind(import) == k::IMPORT_SPECIFIER {
            let tracker = self.named_to_namespace(fixes, self.parent(import));
            self.fix_if_changed(fixes, tracker, NAME, description(d::Convert_named_imports_to_namespace_import, &[]), out);
        }
        let mut tracker = Tracker::default();
        if self.kind(import) == k::IMPORT_EQUALS_DECLARATION {
            let at = self.fix_start(self.name(import));
            tracker.changes.push((import.file, at, at, units("type ")));
        } else {
            let clause = if self.kind(import) == k::IMPORT_CLAUSE { import } else { self.parent(self.parent(import)) };
            let name = self.child(clause, F::Name);
            let bindings = self.child(clause, F::NamedBindings);
            if name.is_some() && bindings.is_some() {
                return;
            }
            let mut declared = Vec::new();
            if name.is_some() {
                declared.push(clause);
            }
            if bindings.is_some() {
                if self.kind(bindings) == k::NAMESPACE_IMPORT {
                    declared.push(bindings);
                } else {
                    declared.extend(self.elements(bindings, F::Elements));
                }
            }
            for declaration in declared {
                let symbol = self.get_symbol_of_declaration(declaration);
                let target = self.skip_alias_symbol(symbol);
                if self.symbol(target).flags & sf::VALUE != 0 {
                    return;
                }
            }
            let at = self.fix_start(clause);
            tracker.changes.push((clause.file, at, at, units("type ")));
        }
        self.fix_if_changed(fixes, tracker, NAME, description(d::Use_import_type, &[]), out);
    }

    fn identifiers_spelled(&self, n: Node, text: &[u16], out: &mut Vec<Node>) {
        if self.kind(n) == k::IDENTIFIER && self.text_u16(n) == text {
            out.push(n);
        }
        for child in self.children(n) {
            self.identifiers_spelled(child, text, out);
        }
    }

    /// `eachSymbolReferenceInFile`
    fn uses_in_file(&mut self, fixes: &Fixes, definition: Node) -> Vec<Node> {
        let symbol = self.get_symbol_at_location(definition);
        let mut named = Vec::new();
        let text = self.text_u16(definition).to_vec();
        self.identifiers_spelled(self.source_file_node(fixes.file), &text, &mut named);
        named.retain(|&n| {
            if n == definition || symbol == 0 {
                return false;
            }
            let parent = self.parent(n);
            self.get_symbol_at_location(n) == symbol
                || (self.kind(parent) == k::SHORTHAND_PROPERTY_ASSIGNMENT && self.resolve_name(n, self.text(n), sf::VALUE | sf::ALIAS, None, false, false) == symbol)
                || (self.kind(parent) == k::EXPORT_SPECIFIER && self.export_specifier_local_target(parent) == symbol)
        });
        named
    }

    /// `doChangeNamedToNamespaceOrDefault`
    fn named_to_namespace(&mut self, fixes: &mut Fixes<'p>, named: Node) -> Tracker {
        let declaration = self.parent(self.parent(named));
        let specifier = self.child(declaration, F::ModuleSpecifier);
        let elements = self.elements(named, F::Elements);
        let symbols: Vec<_> = elements.iter().map(|&e| self.get_symbol_at_location(self.name(e))).collect();
        let preferred = if self.kind(specifier) == k::STRING_LITERAL { module_identifier(self.text_u16(specifier)) } else { units("module") };
        let atom = self.atoms.intern(&preferred);
        let uses: Vec<Vec<Node>> = elements.iter().map(|&e| self.uses_in_file(fixes, self.name(e))).collect();
        let conflicts = uses.iter().flatten().any(|&id| {
            let found = self.resolve_name(id, atom, u32::MAX, None, false, true);
            found != 0 && (!symbols.contains(&found) || self.kind(self.parent(id)) == k::EXPORT_SPECIFIER)
        });
        let mut name = preferred.clone();
        if conflicts {
            let used = self.identifiers_of(fixes.text);
            let mut i = 1;
            while used.contains(&name) {
                name = [preferred.clone(), units(&format!("_{i}"))].concat();
                i += 1;
            }
        }
        let mut tracker = Tracker::default();
        let mut kept: Vec<Vec<u16>> = Vec::new();
        for (&element, uses) in elements.iter().zip(uses) {
            let written = self.child(element, F::PropertyName);
            let property = if written.is_some() { written } else { self.name(element) };
            let quoted = self.kind(property) == k::STRING_LITERAL;
            let property_text = fixes.text[self.fix_start(property) as usize..self.end(property) as usize].to_vec();
            let access = if quoted {
                [name.clone(), units("["), property_text, units("]")].concat()
            } else {
                [name.clone(), units("."), property_text].concat()
            };
            for id in uses {
                let parent = self.parent(id);
                match self.kind(parent) {
                    k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                        let text = [self.text_u16(id).to_vec(), units(": "), access.clone()].concat();
                        self.replace(&mut tracker, parent, text);
                    }
                    k::EXPORT_SPECIFIER => {
                        let text = fixes.text[self.fix_start(element) as usize..self.end(element) as usize].to_vec();
                        if !kept.contains(&text) {
                            kept.push(text);
                        }
                    }
                    _ => self.replace(&mut tracker, id, access.clone()),
                }
            }
        }
        let default = self.program.options.allow_synthetic_default_imports() && {
            let module = self.resolve_external_module_name(specifier, specifier, false);
            module != 0 && self.resolve_external_module_symbol(module, false) != module
        };
        let binding = if default { name } else { [units("* as "), name].concat() };
        self.replace(&mut tracker, named, binding);
        if !kept.is_empty() {
            let from = fixes.text[self.fix_start(specifier) as usize..self.end(specifier) as usize].to_vec();
            let list = kept.join(units(", ").as_slice());
            // On the line after the declaration.
            let end = self.end(declaration);
            let import = [units("import { "), list, units(" } from "), from, units(";")].concat();
            let after = fixes.text[end as usize..].iter().position(|&c| c == 10);
            match after {
                Some(at) => {
                    let at = end + at as u32 + 1;
                    tracker.changes.push((declaration.file, at, at, [import, units("\n")].concat()));
                }
                None => tracker.changes.push((declaration.file, end, end, [units("\n"), import].concat())),
            }
        }
        tracker
    }
}
