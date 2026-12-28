//! `convertFunctionToEs6Class`: a constructor function and what is assigned to it and to its
//! prototype, written as one class.

use ferroedit_ts_syntax::printer::{print_node, Replacements};
use ferroedit_ts_syntax::scanner::Scanner;
use ferroedit_ts_syntax::chars::{leading_comment_ranges, skip_trivia};
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::*;
use super::member_fixes::indentation_text;
use super::Checker;
use crate::generated::flags::symbol_flags as sf;

/// The members of the class, in order, each with the name it is deduplicated by.
#[derive(Default)]
struct Members {
    named: Vec<(Vec<u16>, Vec<u16>)>,
    deleted: Vec<Node>,
}

impl<'p> Checker<'p> {
    pub(crate) fn fix_convert_to_class(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        if !token.written {
            return;
        }
        let symbol = self.get_symbol_at_location(token.node);
        if symbol == 0 || self.symbol(symbol).flags & (sf::FUNCTION | sf::FUNCTION_SCOPED_VARIABLE | sf::BLOCK_SCOPED_VARIABLE) == 0 {
            return;
        }
        let declaration = self.symbol(symbol).value_declaration;
        if declaration.is_none() || declaration.file != fixes.file {
            return;
        }
        let mut tracker = Tracker::default();
        let mut in_lists = Vec::new();
        match self.kind(declaration) {
            k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION => {
                let name = self.name(declaration);
                let name = if name.is_some() { self.text_of_node(name) } else { Vec::new() };
                let members = self.class_members(fixes, symbol);
                let class = self.class_text(fixes, declaration, declaration, &name, &members);
                for &node in &members.deleted {
                    self.delete_declaration(fixes, &mut tracker, &mut in_lists, node);
                }
                let from = self.fix_start(declaration);
                let class = self.formatted_class(fixes, &class, from);
                tracker.changes.push((fixes.file, from, self.end(declaration), class));
            }
            k::VARIABLE_DECLARATION => {
                let initializer = self.child(declaration, F::Initializer);
                let name = self.name(declaration);
                if initializer.is_none() || self.kind(initializer) != k::FUNCTION_EXPRESSION || self.kind(name) != k::IDENTIFIER {
                    return;
                }
                let name = self.text_of_node(name);
                let list = self.parent(declaration);
                let statement = self.parent(list);
                let own = self.node_symbol(declaration);
                let members = self.class_members_of(fixes, own, symbol);
                let class = self.class_text(fixes, initializer, statement, &name, &members);
                for &node in &members.deleted {
                    self.delete_declaration(fixes, &mut tracker, &mut in_lists, node);
                }
                let from = self.fix_start(statement);
                let mut class = self.formatted_class(fixes, &class, from);
                if self.kind(list) == k::VARIABLE_DECLARATION_LIST && self.elements(list, F::Declarations).len() > 1 {
                    self.delete_declaration(fixes, &mut tracker, &mut in_lists, declaration);
                    let mut at = self.end(statement) as usize;
                    if fixes.text.get(at) == Some(&13) {
                        at += 1;
                    }
                    if fixes.text.get(at) == Some(&10) {
                        at += 1;
                        class.push(10);
                    } else {
                        class.insert(0, 10);
                    }
                    tracker.changes.push((fixes.file, at as u32, at as u32, class));
                } else {
                    tracker.changes.push((fixes.file, from, self.end(statement), class));
                }
            }
            _ => return,
        }
        self.fix(fixes, tracker, "convertFunctionToEs6Class", description(d::Convert_function_to_an_ES2015_class, &[]), out);
    }

    fn class_members(&mut self, fixes: &mut Fixes<'p>, symbol: SymbolId) -> Members {
        self.class_members_of(fixes, symbol, symbol)
    }

    /// `createClassElementsFromSymbol`. A variable's own symbol holds nothing in JavaScript
    /// where the assignments went to the function's.
    fn class_members_of(&mut self, fixes: &mut Fixes<'p>, own: SymbolId, fallback: SymbolId) -> Members {
        let symbol = if self.symbol(own).exports != 0 || self.symbol(own).members != 0 { own } else { fallback };
        let mut members = Members::default();
        let exports = self.symbol(symbol).exports;
        let entries: Vec<SymbolId> = if exports != 0 { self.table_symbols(exports) } else { Vec::new() };
        let mut prototype = 0;
        for member in entries {
            let name = self.symbol_name(member);
            if name == units("prototype") && !self.symbol(member).declarations.is_empty() {
                prototype = member;
                let declarations = self.symbol(member).declarations.clone();
                let first = declarations[0];
                let parent = self.parent(first);
                if declarations.len() == 1
                    && self.kind(first) == k::PROPERTY_ACCESS_EXPRESSION
                    && self.kind(parent) == k::BINARY_EXPRESSION
                    && self.kind(self.child(parent, F::OperatorToken)) == k::EQUALS_TOKEN
                {
                    let right = self.child(parent, F::Right);
                    if self.kind(right) == k::OBJECT_LITERAL_EXPRESSION {
                        let object = self.node_symbol(right);
                        self.class_element(fixes, object, false, &mut members);
                    }
                }
            } else {
                self.class_element(fixes, member, true, &mut members);
            }
        }
        let table = self.symbol(symbol).members;
        let entries: Vec<SymbolId> = if table != 0 { self.table_symbols(table) } else { Vec::new() };
        for member in entries {
            let declaration = self.symbol(member).value_declaration;
            if self.symbol_name(member) == units("constructor") && declaration.is_some() {
                // A `constructor` that the prototype object names is left with it.
                let kept = prototype != 0 && {
                    let first = self.symbol(prototype).declarations.first().copied().unwrap_or(Node::NONE);
                    let assignment = if first.is_some() { self.parent(first) } else { Node::NONE };
                    assignment.is_some() && self.kind(assignment) == k::BINARY_EXPRESSION && {
                        let right = self.child(assignment, F::Right);
                        self.kind(right) == k::OBJECT_LITERAL_EXPRESSION
                            && self.elements(right, F::Properties).into_iter().any(|p| self.is_named_constructor(p))
                    }
                };
                if !kept {
                    members.deleted.push(self.parent(declaration));
                }
                continue;
            }
            self.class_element(fixes, member, false, &mut members);
        }
        members
    }

    fn is_named_constructor(&mut self, node: Node) -> bool {
        let name = self.name(node);
        name.is_some() && self.kind(name) == k::IDENTIFIER && self.text_u16(name).to_vec() == units("constructor")
    }

    /// `createClassElement`
    fn class_element(&mut self, fixes: &mut Fixes<'p>, symbol: SymbolId, is_static: bool, members: &mut Members) {
        if symbol == 0 || self.symbol(symbol).flags & (sf::METHOD | sf::OBJECT_LITERAL) == 0 {
            return;
        }
        let declaration = self.symbol(symbol).value_declaration;
        if declaration.is_none() || declaration.file != fixes.file {
            return;
        }
        let binary = self.parent(declaration);
        if self.kind(binary) != k::BINARY_EXPRESSION {
            return;
        }
        let value = self.child(binary, F::Right);
        let access = matches!(self.kind(declaration), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION);
        let convert = if access {
            self.kind(declaration) == k::PROPERTY_ACCESS_EXPRESSION && self.is_named_constructor(declaration)
                || u::is_function_like_kind(self.kind(value))
        } else {
            self.kind(declaration) == k::OBJECT_LITERAL_EXPRESSION
                && self.elements(declaration, F::Properties).into_iter().all(|property| match self.kind(property) {
                    k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => true,
                    k::PROPERTY_ASSIGNMENT if self.kind(self.child(property, F::Initializer)) == k::FUNCTION_EXPRESSION => true,
                    _ => self.is_named_constructor(property),
                })
        };
        if !convert {
            return;
        }
        let name = self.symbol_name(symbol);
        if members.named.iter().any(|(other, _)| *other == name) {
            return;
        }
        let parent = self.parent(binary);
        members.deleted.push(if self.kind(parent) == k::EXPRESSION_STATEMENT { parent } else { binary });
        let comments = self.copied_comments(fixes, binary);
        if access && matches!(self.kind(value), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
            if let Some(written) = self.member_name(fixes, declaration) {
                let text = self.method_text(fixes, &comments, is_static, &written, value);
                members.named.push((written, text));
            }
        } else if self.kind(value) == k::OBJECT_LITERAL_EXPRESSION {
            for property in self.elements(value, F::Properties) {
                match self.kind(property) {
                    k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => {
                        let written = self.name(property);
                        let written = if self.kind(written) == k::IDENTIFIER { self.text_of_node(written) } else { Vec::new() };
                        // Its own comments come with it.
                        let mut text = self.comments_before(fixes, self.pos(property) as usize);
                        text.extend(self.printed_source(fixes, property));
                        members.named.push((written, text));
                    }
                    k::PROPERTY_ASSIGNMENT => {
                        let initializer = self.child(property, F::Initializer);
                        if self.kind(initializer) == k::FUNCTION_EXPRESSION {
                            let written = self.name(property);
                            let written = self.text_of_node(written);
                            let text = self.method_text(fixes, &comments, false, &written, initializer);
                            members.named.push((written, text));
                        }
                    }
                    _ => {}
                }
            }
        } else if !self.is_in_js_file(declaration) && self.kind(declaration) == k::PROPERTY_ACCESS_EXPRESSION {
            let written = self.name(declaration);
            let written = self.text_of_node(written);
            let mut text = comments;
            if is_static {
                text.extend(units("static "));
            }
            text.extend_from_slice(&written);
            text.extend(units(" = "));
            text.extend(self.printed_source(fixes, value));
            text.push(u16::from(b';'));
            members.named.push((written, text));
        }
    }

    /// `tryGetPropertyName`
    fn member_name(&mut self, fixes: &mut Fixes<'p>, access: Node) -> Option<Vec<u16>> {
        if self.kind(access) == k::PROPERTY_ACCESS_EXPRESSION {
            let name = self.name(access);
            return Some(self.text_of_node(name));
        }
        let argument = self.child(access, F::ArgumentExpression);
        match self.kind(argument) {
            k::NUMERIC_LITERAL => Some(self.text_of_node(argument)),
            k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL => {
                let value = self.text_u16(argument).to_vec();
                if ferroedit_ts_syntax::chars::is_identifier_text(&value, self.program.options.emit_script_target()) {
                    Some(value)
                } else if self.kind(argument) == k::NO_SUBSTITUTION_TEMPLATE_LITERAL {
                    let quote = self.file_quote(fixes.file);
                    Some(super::print::quoted(&value, quote))
                } else {
                    Some(self.text_of_node(argument))
                }
            }
            _ => None,
        }
    }

    /// The comments before `pos`, each as the printer writes a comment it was given.
    fn comments_before(&self, fixes: &Fixes, pos: usize) -> Vec<u16> {
        let mut out = Vec::new();
        for range in leading_comment_ranges(fixes.text, pos) {
            out.extend_from_slice(&fixes.text[range.pos..range.end]);
            let mut after = range.end;
            while matches!(fixes.text.get(after), Some(&(9 | 11 | 12 | 32))) {
                after += 1;
            }
            out.push(if matches!(fixes.text.get(after), Some(&(10 | 13))) { 10 } else { 32 });
        }
        out
    }

    fn copied_comments(&self, fixes: &Fixes, node: Node) -> Vec<u16> {
        self.comments_before(fixes, self.pos(node) as usize)
    }

    /// A node of the file as the printer writes it again.
    pub(crate) fn printed_source(&mut self, fixes: &Fixes, node: Node) -> Vec<u16> {
        print_node(self.tree(node), fixes.text, node.id, &Replacements::new())
    }

    /// The parameters and body of a function, as a member writes them.
    fn parameters_and_body(&mut self, fixes: &Fixes<'p>, function: Node) -> Vec<u16> {
        let parameters = self.elements(function, F::Parameters);
        let mut text = vec![u16::from(b'(')];
        if let (Some(&first), Some(&last)) = (parameters.first(), parameters.last()) {
            let (from, to) = (self.fix_start(first) as usize, self.end(last) as usize);
            text.extend_from_slice(&fixes.text[from..to]);
        }
        text.extend(units(") "));
        let body = self.body(function);
        if self.kind(body) == k::BLOCK {
            text.extend(self.printed_source(fixes, body));
        } else {
            text.extend(units("{ return "));
            text.extend(self.printed_source(fixes, body));
            text.extend(units("; }"));
        }
        text
    }

    fn method_text(&mut self, fixes: &Fixes<'p>, comments: &[u16], is_static: bool, name: &[u16], function: Node) -> Vec<u16> {
        let mut text = comments.to_vec();
        if is_static {
            text.extend(units("static "));
        }
        if self.has_modifier(function, crate::generated::flags::modifier_flags::ASYNC) {
            text.extend(units("async "));
        }
        text.extend_from_slice(name);
        text.extend(self.parameters_and_body(fixes, function));
        text
    }

    fn class_text(&mut self, fixes: &Fixes<'p>, function: Node, statement: Node, name: &[u16], members: &Members) -> Vec<u16> {
        let mut text = Vec::new();
        if self.has_modifier(statement, crate::generated::flags::modifier_flags::EXPORT) {
            // The `export` keyword is the written one, and brings the comments before it.
            text = self.comments_before(fixes, self.pos(statement) as usize);
            text.extend(units("export "));
        }
        text.extend(units("class "));
        text.extend_from_slice(name);
        text.extend(units(" {"));
        if self.body(function).is_some() {
            text.extend(units("\nconstructor"));
            text.extend(self.parameters_and_body(fixes, function));
        }
        for (_, member) in &members.named {
            text.push(10);
            text.extend_from_slice(member);
        }
        text.extend(units("\n}"));
        text
    }

    /// A class written anew: formatted by itself, then indented as the line it goes to.
    pub(crate) fn formatted_class(&mut self, fixes: &Fixes<'p>, source: &[u16], at: u32) -> Vec<u16> {
        let base = self.column_of_line(fixes, at);
        self.formatted_new(fixes, source, base)
    }

    /// A new node: formatted by itself, its later lines indented by `base` columns.
    pub(crate) fn formatted_new(&mut self, fixes: &Fixes<'p>, source: &[u16], base: i64) -> Vec<u16> {
        debug_assert!(skip_trivia(source, 0) <= source.len());
        let mut settings = fixes.options.clone();
        if !self.probably_uses_semicolons(fixes.file) {
            settings.semicolons = Some(false);
        }
        let mut tree = ferroedit_ts_syntax::parser::parse_source_file(
            "new.ts",
            source,
            ferroedit_ts_syntax::parser::ParseOptions {
                language_version: self.program.options.emit_script_target(),
                script_kind: 0,
                module_detection: ferroedit_ts_syntax::parser::ModuleDetection::Auto { react_jsx: false },
            },
        );
        let mut edits = ferroedit_ts_services::formatting::format_document(&mut tree, source, &settings);
        edits.sort_by_key(|e| e.start);
        let mut formatted = source.to_vec();
        for edit in edits.iter().rev() {
            if edit.start + edit.length <= formatted.len() {
                formatted.splice(edit.start..edit.start + edit.length, edit.new_text.iter().copied());
            }
        }
        // The lines inside a template or a string are its text, and stay as they are.
        let mut scanner = Scanner::new(&formatted, self.program.options.emit_script_target(), true);
        let mut inside = Vec::new();
        // Whether each open brace is that of a template's `${`.
        let mut braces = Vec::new();
        loop {
            let mut token = scanner.scan();
            if token == k::END_OF_FILE_TOKEN {
                break;
            }
            if token == k::OPEN_BRACE_TOKEN {
                braces.push(false);
            } else if token == k::CLOSE_BRACE_TOKEN && braces.pop() == Some(true) {
                token = scanner.re_scan_template_token(false);
            }
            if matches!(token, k::TEMPLATE_HEAD | k::TEMPLATE_MIDDLE) {
                braces.push(true);
            }
            if matches!(token, k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::TEMPLATE_HEAD | k::TEMPLATE_MIDDLE | k::TEMPLATE_TAIL) {
                inside.push(scanner.token_start..scanner.pos);
            }
        }
        let tab = settings.tab_size.max(1);
        let mut out = Vec::new();
        let mut start = 0;
        for (i, line) in formatted.split(|&c| c == 10).enumerate() {
            if i > 0 {
                out.push(10);
            }
            let kept = inside.iter().any(|r| r.start < start && start < r.end);
            start += line.len() + 1;
            if i == 0 || line.is_empty() || kept {
                out.extend_from_slice(line);
                continue;
            }
            // The column is the position's indentation and the line's own together.
            let written = line.iter().take_while(|&&c| matches!(c, 9 | 32)).count();
            let own = line[..written].iter().fold(0, |n, &c| if c == 9 { n + tab - n % tab } else { n + 1 });
            out.extend(indentation_text(base + own, &settings));
            out.extend_from_slice(&line[written..]);
        }
        out
    }
}
