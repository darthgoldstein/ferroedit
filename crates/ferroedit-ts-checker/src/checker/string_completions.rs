//! Completions inside a string: the literals, properties and module names it could be.

use crate::options::CompilerOptions;
use ferroedit_ts_syntax::hash::{HashMap, HashSet};

use ferroedit_ts_syntax::ast::NodeId;
use ferroedit_ts_syntax::chars;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::completions::{simple_details, sort, Details, Entry, Literal};
use super::data::*;
use super::declared::utf16;
use super::print::quoted;
use super::signature_help::{Finder, Invocation};
use super::Checker;
use crate::generated::flags::type_flags as tf;

/// What can go in a string.
enum Found {
    /// Names of modules, each replacing part of the string.
    Modules(Vec<(Vec<u16>, Option<(u32, u32)>, &'static str)>),
    /// Properties of a type or exports of a module.
    Properties(Vec<SymbolId>),
    /// The values of string literal types.
    Values(Vec<Vec<u16>>),
}

const MODULE_NAME_KIND: &str = "external module name";

impl<'p> Checker<'p> {
    /// `None` when the position isn't in a string, or nothing fits it.
    pub(crate) fn string_literal_completions(&mut self, finder: &mut Finder, position: usize, previous: Option<NodeId>) -> Option<Vec<Entry>> {
        if let Some(entries) = reference_comment_completions(finder, position) {
            return entries;
        }
        let token = previous.filter(|&t| finder.is_in_string(position, t))?;
        if !is_string_literal_like(finder.cst.kind(token)) {
            return None;
        }
        let node = finder.written_node(token);
        let found = self.string_completions_of(finder, node, position)?;
        let start = finder.cst.start(token);
        let end = finder.cst.end(token);
        // `createTextSpanFromStringLiteralLikeContent`
        let content = if finder.unterminated(token) {
            (start + 1 != end).then(|| span(start + 1, position.min(end).saturating_sub(start + 1)))
        } else {
            Some(span(start + 1, (end - 1).saturating_sub(start + 1)))
        };
        Some(match found {
            Found::Modules(names) => {
                names.into_iter().map(|(name, span, kind)| simple_string_entry(name, kind, span)).collect()
            }
            Found::Values(values) => {
                let quote = match finder.cst.kind(token) {
                    k::NO_SUBSTITUTION_TEMPLATE_LITERAL => u16::from(b'`'),
                    _ if finder.text.get(start) == Some(&u16::from(b'\'')) => u16::from(b'\''),
                    _ => u16::from(b'"'),
                };
                values.into_iter().map(|value| simple_string_entry(escaped(&value, quote), "string", content)).collect()
            }
            Found::Properties(symbols) => self.property_entries(finder, symbols, content),
        })
    }

    fn property_entries(&mut self, finder: &mut Finder, symbols: Vec<SymbolId>, replacement: Option<(u32, u32)>) -> Vec<Entry> {
        let file = finder.file;
        let location = finder.node(finder.tree.root);
        let mut uniques: HashMap<Vec<u16>, bool> = HashMap::default();
        let mut entries = Vec::new();
        for symbol in symbols {
            let Some(name) = self.string_property_name(symbol) else { continue };
            if uniques.get(&name) == Some(&true) || self.is_javascript(file) && self.appears_type_only(symbol) {
                continue;
            }
            let sort_text = if self.is_deprecated_completion(symbol) {
                format!("z{}", sort::LOCATION_PRIORITY)
            } else {
                sort::LOCATION_PRIORITY.to_string()
            };
            let kind = self.symbol_kind(symbol, location);
            let kind_modifiers = self.symbol_modifiers(symbol);
            let shadows = !(self.get_parent_of_symbol(symbol) == 0 && !self.symbol(symbol).declarations.iter().any(|d| d.file == file));
            uniques.insert(name.clone(), shadows);
            entries.push(Entry { name, kind, kind_modifiers, sort_text, replacement });
        }
        entries
    }

    /// The name of an entry for a property offered in a string, where any name can be written.
    fn string_property_name(&mut self, symbol: SymbolId) -> Option<Vec<u16>> {
        let name = self.symbol_name(symbol);
        let module = self.symbol(symbol).flags & crate::generated::flags::symbol_flags::MODULE != 0
            && name.first().is_some_and(|&c| c == u16::from(b'"') || c == u16::from(b'\''));
        (!module && !name.starts_with(&utf16("__@"))).then_some(name)
    }

    pub(crate) fn string_literal_completion_details(&mut self, finder: &mut Finder, position: usize, token: NodeId, name: &[u16]) -> Option<Details> {
        if !is_string_literal_like(finder.cst.kind(token)) {
            return None;
        }
        let node = finder.written_node(token);
        match self.string_completions_of(finder, node, position)? {
            Found::Modules(names) => names.iter().find(|n| n.0 == name).map(|n| simple_details(name, n.2)),
            Found::Values(values) => values.iter().any(|v| v == name).then(|| simple_details(name, "string")),
            Found::Properties(symbols) => {
                let symbol = symbols.into_iter().find(|&s| self.symbol_name(s) == name)?;
                let symbol_name = self.symbol_name(symbol);
                Some(self.details_of_symbol(symbol, symbol_name, node, node))
            }
        }
    }

    /// `getStringLiteralCompletionEntries`
    fn string_completions_of(&mut self, finder: &mut Finder, node: Node, position: usize) -> Option<Found> {
        let parent = self.walk_up_parentheses(self.parent(node));
        match self.kind(parent) {
            k::LITERAL_TYPE => {
                let grand_parent = self.walk_up_parentheses(self.parent(parent));
                if self.kind(grand_parent) == k::IMPORT_TYPE {
                    return Some(self.module_name_completions(node));
                }
                self.unionable_literal_completions(finder, parent, grand_parent, position)
            }
            k::PROPERTY_ASSIGNMENT => {
                let object = self.parent(parent);
                if self.kind(object) == k::OBJECT_LITERAL_EXPRESSION && self.name(parent) == node {
                    let contextual = self.contextual_type_for_service(object, 0)?;
                    let completions = self.contextual_type_for_service(object, 4);
                    return Some(Found::Properties(self.properties_for_object_expression(contextual, completions, object)));
                }
                self.literal_completions_in_context(node)
            }
            k::ELEMENT_ACCESS_EXPRESSION => {
                let argument = self.child(parent, F::ArgumentExpression);
                if node != self.skip_parentheses(argument) {
                    return None;
                }
                let expression = self.expression(parent);
                let t = self.get_type_of_node(expression);
                Some(self.literal_completions_from_properties(t))
            }
            k::CALL_EXPRESSION | k::NEW_EXPRESSION | k::JSX_ATTRIBUTE
                if !self.is_require_argument(node) && !self.is_import_call(parent) =>
            {
                let at = if self.kind(parent) == k::JSX_ATTRIBUTE { self.parent(parent) } else { node };
                let call = self
                    .immediate_argument_info(finder, at.id, position)
                    .filter(|info| !info.type_parameter_list)
                    .and_then(|info| match info.invocation {
                        Invocation::Call(call) => Some((call, info.argument_index, info.argument_count)),
                        _ => None,
                    });
                call.and_then(|(call, index, count)| self.signature_literal_completions(call, node, index, count))
                    .or_else(|| self.contextual_literal_completions(node, 0))
            }
            k::CALL_EXPRESSION
            | k::NEW_EXPRESSION
            | k::JSX_ATTRIBUTE
            | k::IMPORT_DECLARATION
            | k::EXPORT_DECLARATION
            | k::EXTERNAL_MODULE_REFERENCE
            | k::JS_DOC_IMPORT_TAG => Some(self.module_name_completions(node)),
            k::CASE_CLAUSE => {
                let block = self.parent(parent);
                let tracker = self.case_tracker(block);
                let Found::Values(mut values) = self.contextual_literal_completions(node, 4)? else { return None };
                values.retain(|value| !tracker.has(&Literal::String(value.clone())));
                Some(Found::Values(values))
            }
            k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER => self.specifier_name_completions(node, parent),
            k::BINARY_EXPRESSION => {
                let operator = self.child(parent, F::OperatorToken);
                if self.kind(operator) != k::IN_KEYWORD {
                    return self.contextual_literal_completions(node, 0);
                }
                let right = self.child(parent, F::Right);
                let t = self.get_type_of_node(right);
                let properties = if self.flags(t) & tf::UNION != 0 {
                    let types = self.types_of(t).to_vec();
                    self.all_possible_properties_of_types(&types)
                } else {
                    self.augmented_properties_of_type_apparent(t)
                };
                Some(Found::Properties(self.without_private_identifiers(properties)))
            }
            _ => self.literal_completions_in_context(node),
        }
    }

    /// `import { "|" }` and `export { "|" } from`: the names the module still has to offer.
    fn specifier_name_completions(&mut self, node: Node, specifier: Node) -> Option<Found> {
        let property = self.child(specifier, F::PropertyName);
        if property.is_some() && node != property {
            return None;
        }
        let bindings = self.parent(specifier);
        let mut declaration = self.parent(bindings);
        if self.kind(bindings) == k::NAMED_IMPORTS {
            declaration = self.parent(declaration);
        }
        let module_specifier = self.child(declaration, F::ModuleSpecifier);
        if module_specifier.is_none() {
            return None;
        }
        let module = self.get_symbol_at_location(module_specifier);
        if module == 0 {
            return None;
        }
        let exports = self.exports_and_properties_of_module(module);
        let mut existing = HashSet::default();
        for element in self.elements(bindings, F::Elements) {
            let mut name = self.child(element, F::PropertyName);
            if name.is_none() {
                name = self.name(element);
            }
            let text = self.text_u16(name).to_vec();
            existing.insert(self.atoms.intern(&text));
        }
        let default = utf16("default");
        let uniques = exports
            .into_iter()
            .filter(|&e| {
                let name = self.symbol(e).name;
                self.atoms.get(name) != default.as_slice() && !existing.contains(&name)
            })
            .collect();
        Some(Found::Properties(uniques))
    }

    fn walk_up_parentheses(&self, mut node: Node) -> Node {
        match self.kind(node) {
            k::PARENTHESIZED_TYPE => self.walk_up_parenthesized_types(node),
            k::PARENTHESIZED_EXPRESSION => {
                while self.kind(node) == k::PARENTHESIZED_EXPRESSION {
                    node = self.parent(node);
                }
                node
            }
            _ => node,
        }
    }

    fn is_require_argument(&self, node: Node) -> bool {
        let parent = self.parent(node);
        self.kind(parent) == k::CALL_EXPRESSION
            && self.is_require_call(parent, false)
            && self.elements(parent, F::Arguments).first() == Some(&node)
    }

    /// The literals a string written as a type could be, where it is a type argument, an index or a
    /// member of a union that is one of those.
    fn unionable_literal_completions(&mut self, finder: &mut Finder, literal: Node, grand_parent: Node, position: usize) -> Option<Found> {
        match self.kind(grand_parent) {
            k::EXPRESSION_WITH_TYPE_ARGUMENTS | k::TYPE_REFERENCE => {
                let mut argument = literal;
                while argument.is_some() && self.parent(argument) != grand_parent {
                    argument = self.parent(argument);
                }
                if argument.is_none() {
                    return None;
                }
                let constraint = self.type_argument_constraint(argument);
                let mut uniques = HashSet::default();
                let mut values = Vec::new();
                self.string_literal_values(constraint, &mut uniques, &mut values);
                Some(Found::Values(values))
            }
            k::INDEXED_ACCESS_TYPE => {
                let index = self.child(grand_parent, F::IndexType);
                if !(finder.cst.pos(index.id) <= position && position <= finder.cst.end(index.id)) {
                    return None;
                }
                let object = self.child(grand_parent, F::ObjectType);
                let t = self.get_type_from_type_node(object);
                Some(self.literal_completions_from_properties(t))
            }
            k::UNION_TYPE => {
                let outer = self.walk_up_parentheses(self.parent(grand_parent));
                let found = self.unionable_literal_completions(finder, literal, outer, position)?;
                let mut used: HashSet<Vec<u16>> = HashSet::default();
                for member in self.elements(grand_parent, F::Types) {
                    if member != literal && self.kind(member) == k::LITERAL_TYPE {
                        let written = self.child(member, F::Literal);
                        if self.kind(written) == k::STRING_LITERAL {
                            used.insert(self.text_u16(written).to_vec());
                        }
                    }
                }
                Some(match found {
                    Found::Properties(symbols) => {
                        Found::Properties(symbols.into_iter().filter(|&s| !used.contains(&self.symbol_name(s))).collect())
                    }
                    Found::Values(values) => Found::Values(values.into_iter().filter(|v| !used.contains(v)).collect()),
                    modules => modules,
                })
            }
            _ => None,
        }
    }

    /// The literals of the contextual type, first as completions see it and then as it is.
    fn literal_completions_in_context(&mut self, node: Node) -> Option<Found> {
        self.contextual_literal_completions(node, 4).or_else(|| self.contextual_literal_completions(node, 0))
    }

    fn contextual_literal_completions(&mut self, node: Node, flags: u32) -> Option<Found> {
        let contextual = self.contextual_type_from_parent(node, flags);
        let mut uniques = HashSet::default();
        let mut values = Vec::new();
        self.string_literal_values(contextual, &mut uniques, &mut values);
        (!values.is_empty()).then_some(Found::Values(values))
    }

    /// `getStringLiteralTypes`
    fn string_literal_values(&mut self, t: Option<TypeId>, uniques: &mut HashSet<Vec<u16>>, values: &mut Vec<Vec<u16>>) {
        let Some(mut t) = t else { return };
        if self.flags(t) & tf::TYPE_PARAMETER != 0 {
            t = self.get_constraint_of_type_parameter(t).unwrap_or(t);
        }
        if self.flags(t) & tf::UNION != 0 {
            for member in self.types_of(t).to_vec() {
                self.string_literal_values(Some(member), uniques, values);
            }
        } else if self.flags(t) & tf::STRING_LITERAL != 0 && self.flags(t) & tf::ENUM_LITERAL == 0 {
            if let Some(Literal::String(value)) = self.literal_of_type(t) {
                if uniques.insert(value.clone()) {
                    values.push(value);
                }
            }
        }
    }

    fn literal_completions_from_properties(&mut self, t: TypeId) -> Found {
        let properties = self.augmented_properties_of_type_apparent(t);
        Found::Properties(self.without_private_identifiers(properties))
    }

    fn without_private_identifiers(&mut self, properties: Vec<SymbolId>) -> Vec<SymbolId> {
        properties
            .into_iter()
            .filter(|&p| {
                let value = self.symbol(p).value_declaration;
                !(value.is_some() && self.is_private_identifier_class_element_declaration(value))
            })
            .collect()
    }

    /// The literals the parameter a string is passed as could take, over every signature the call
    /// could mean.
    fn signature_literal_completions(&mut self, call: Node, argument: Node, index: usize, count: usize) -> Option<Found> {
        let jsx = self.is_jsx_opening_like(call);
        let mut editing = argument;
        if jsx {
            editing = self.parent(argument);
            while editing.is_some() && self.kind(editing) != k::JSX_ATTRIBUTE {
                editing = self.parent(editing);
            }
        }
        let mut uniques = HashSet::default();
        let mut values = Vec::new();
        for candidate in self.candidate_signatures_for_literal_completions(call, editing) {
            if !self.has_rest_parameter_flag(candidate) && count > self.signatures[candidate as usize].parameters.len() {
                continue;
            }
            let mut t = self.get_type_at_position(candidate, index);
            if let TypeData::Index { type_, .. } = self.ty(t).data {
                if self.is_this_type_parameter(type_) {
                    if let Some(constraint) = self.get_constraint_of_type_parameter(type_) {
                        t = self.get_index_type(constraint);
                    }
                }
            }
            if jsx {
                let name = self.name(editing);
                let text = self.jsx_attribute_name_text(name);
                let atom = self.atoms.intern(&text);
                if let Some(property) = self.get_type_of_property_of_type(t, atom) {
                    t = property;
                }
            }
            self.string_literal_values(Some(t), &mut uniques, &mut values);
        }
        (!values.is_empty()).then_some(Found::Values(values))
    }

    /// The modules a specifier could name. The host lists no directories, so only the keys of
    /// `paths` and the declared ambient modules are known.
    fn module_name_completions(&mut self, node: Node) -> Found {
        let value = self.text_u16(node).to_vec();
        let slash = u16::from(b'/');
        let written: Vec<u16> = value.iter().map(|&c| if c == u16::from(b'\\') { slash } else { c }).collect();
        let relative = written.starts_with(&utf16("./")) || written.starts_with(&utf16("../"));
        let rooted = written.first() == Some(&slash)
            || written.get(1) == Some(&u16::from(b':'))
            || written.windows(3).any(|w| w == utf16("://").as_slice());
        let options = &self.program.options;
        let mapped = options.written.contains_key("paths") || options.written.contains_key("baseUrl");
        if relative || rooted && !mapped {
            return Found::Modules(Vec::new());
        }
        // The directory the fragment is in, with its separator.
        let directory: Option<Vec<u16>> = written.iter().rposition(|&c| c == slash).map(|i| written[..=i].to_vec());
        let start = chars::skip_trivia(self.source(node), self.pos(node) as usize) + 1;
        let offset = written.iter().rposition(|&c| c == slash).map_or(0, |i| i + 1);
        let tail = &value[offset..];
        let fragment_span = (!tail.is_empty() && !chars::is_identifier_text(tail, self.program.options.emit_script_target()))
            .then(|| span(start + offset, tail.len()));
        let whole_span = (!value.is_empty()).then(|| span(start, value.len()));
        // `createNameAndKindSet`: the kind later in this order wins a name.
        let rank = |kind: &str| match kind {
            "directory" => 0,
            "script" => 1,
            _ => 2,
        };
        let mut seen: HashMap<Vec<u16>, usize> = HashMap::default();
        let mut names: Vec<(Vec<u16>, Option<(u32, u32)>, &'static str)> = Vec::new();
        let mut add = |name: Vec<u16>, kind: &'static str| {
            let span = if name.contains(&slash) || name.contains(&u16::from(b'\\')) { whole_span } else { fragment_span };
            match seen.get(&name) {
                Some(&i) => {
                    if rank(names[i].2) < rank(kind) {
                        names[i] = (name, span, kind);
                    }
                }
                None => {
                    seen.insert(name.clone(), names.len());
                    names.push((name, span, kind));
                }
            }
        };
        for (name, kind) in path_key_completions(&self.program.options, &written) {
            add(name, kind);
        }
        for module in self.ambient_modules() {
            let quoted_name = self.atoms.get(self.symbol(module).name).to_vec();
            let mut name = quoted_name[1..quoted_name.len() - 1].to_vec();
            if !name.starts_with(&written) || name.contains(&u16::from(b'*')) {
                continue;
            }
            if let Some(directory) = &directory {
                if name.starts_with(directory) {
                    name.drain(..directory.len());
                }
            }
            add(name, MODULE_NAME_KIND);
        }
        Found::Modules(names)
    }
}

/// `addCompletionEntriesFromPaths` for a host that lists no directories: what a key of `paths`
/// says by itself.
fn path_key_completions(options: &CompilerOptions, fragment: &[u16]) -> Vec<(Vec<u16>, &'static str)> {
    let Some(serde_json::Value::Object(paths)) = options.written.get("paths").and_then(|t| serde_json::from_str(t).ok()) else {
        return Vec::new();
    };
    // The length of what a key fixes: its prefix, or all of it.
    let fixed = |key: &str| key.find('*').unwrap_or(key.len());
    let mut matched: Option<String> = None;
    let mut results: Vec<(bool, Option<(Vec<u16>, &'static str)>)> = Vec::new();
    for (key, patterns) in &paths {
        if key == "." || patterns.is_null() || key.matches('*').count() > 1 {
            continue;
        }
        let key = key.strip_prefix("./").unwrap_or(key);
        let just = |name: &str, kind: &'static str| {
            let written: Vec<u16> = name.encode_utf16().collect();
            written.starts_with(fragment).then(|| (name.strip_suffix('/').unwrap_or(name).encode_utf16().collect(), kind))
        };
        let pattern = key.split_once('*');
        let is_match = pattern.is_some_and(|(prefix, suffix)| {
            let (prefix, suffix): (Vec<u16>, Vec<u16>) = (prefix.encode_utf16().collect(), suffix.encode_utf16().collect());
            fragment.len() >= prefix.len() + suffix.len() && fragment.starts_with(&prefix) && fragment.ends_with(&suffix)
        });
        if is_match && matched.as_deref().is_none_or(|m| fixed(m) < fixed(key)) {
            matched = Some(key.to_string());
            results.retain(|r| !r.0);
        }
        if pattern.is_some() && matched.as_deref().is_some_and(|m| fixed(m) > fixed(key)) {
            continue;
        }
        let entry = match pattern {
            None => just(key, "script"),
            Some((prefix, _)) => {
                let prefix_units: Vec<u16> = prefix.encode_utf16().collect();
                if !fragment.starts_with(&prefix_units) && key.ends_with("/*") {
                    just(prefix, "directory")
                } else {
                    None
                }
            }
        };
        results.push((is_match, entry));
    }
    results.into_iter().filter_map(|r| r.1).collect()
}

fn span(start: usize, length: usize) -> (u32, u32) {
    (start as u32, length as u32)
}

fn is_string_literal_like(kind: u16) -> bool {
    matches!(kind, k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL)
}

fn simple_string_entry(name: Vec<u16>, kind: &'static str, replacement: Option<(u32, u32)>) -> Entry {
    Entry { name, kind, kind_modifiers: String::new(), sort_text: sort::LOCATION_PRIORITY.to_string(), replacement }
}

/// `escapeString`: the value as it would be written between these quotes.
fn escaped(value: &[u16], quote: u16) -> Vec<u16> {
    let inner = |part: &[u16]| {
        let text = quoted(part, quote);
        text[1..text.len() - 1].to_vec()
    };
    // A template keeps its line feeds.
    if quote == u16::from(b'`') {
        return value.split(|&c| c == 10).map(inner).collect::<Vec<_>>().join(&10);
    }
    inner(value)
}

/// The paths a `/// <reference` comment could name. The host lists no directories, so a comment
/// that asks for one is answered with nothing.
fn reference_comment_completions(finder: &mut Finder, position: usize) -> Option<Option<Vec<Entry>>> {
    if !finder.is_in_comment(position) {
        return None;
    }
    let token = finder.cst.token_at(position);
    let pos = finder.cst.pos(token);
    let range = chars::leading_comment_ranges(finder.text, pos).into_iter().find(|r| position >= r.pos && position <= r.end)?;
    let rest = finder.text[range.pos..range.end].strip_prefix(utf16("///").as_slice())?;
    if spaces(rest).first() != Some(&u16::from(b'<')) {
        return None;
    }
    // Any other triple-slash comment has no string completions, and nothing else fits it either.
    let typed = &finder.text[range.pos..position];
    Some(is_reference_fragment(typed).then(Vec::new))
}

fn is_white(c: u16) -> bool {
    char::from_u32(u32::from(c)).is_some_and(|c| chars::is_white_space_like(c as i32))
}

fn spaces(text: &[u16]) -> &[u16] {
    &text[text.iter().take_while(|&&c| is_white(c)).count()..]
}

/// `^\/\/\/\s*<reference\s+(path|types)\s*=\s*(?:'|")[^\x03"]*$`
fn is_reference_fragment(text: &[u16]) -> bool {
    let Some(rest) = text.strip_prefix(utf16("///").as_slice()) else { return false };
    let Some(rest) = spaces(rest).strip_prefix(utf16("<reference").as_slice()) else { return false };
    if !rest.first().is_some_and(|&c| is_white(c)) {
        return false;
    }
    let rest = spaces(rest);
    let Some(rest) = rest.strip_prefix(utf16("path").as_slice()).or_else(|| rest.strip_prefix(utf16("types").as_slice())) else {
        return false;
    };
    let Some(rest) = spaces(rest).strip_prefix(&[u16::from(b'=')]) else { return false };
    let rest = spaces(rest);
    matches!(rest.first(), Some(&c) if c == u16::from(b'\'') || c == u16::from(b'"'))
        && !rest[1..].iter().any(|&c| c == 3 || c == u16::from(b'"'))
}
