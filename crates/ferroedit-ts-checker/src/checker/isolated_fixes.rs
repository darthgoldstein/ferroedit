//! `fixMissingTypeAnnotationOnExports`: the quick fixes of the `isolatedDeclarations` errors,
//! which write the type, assert it where the value is, or move the value into a variable.

use std::collections::HashSet;

use ferroedit_ts_services::cst::Cst;
use ferroedit_ts_services::formatting::indentation_at;
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::printer::{print_node, Replacements};
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::*;
use super::member_fixes::{indentation_text, Line};
use super::Checker;
use crate::generated::flags::{modifier_flags as mf, object_flags as of, symbol_flags as sf, type_flags as tf};

/// Which type to write (`TypePrintMode`): the whole one, one told by the syntax, or the wider
/// one that the value's type is not assignable to.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Full,
    Relative,
    Widened,
}

#[derive(Clone, Copy)]
enum Action {
    Annotation,
    Assertion,
    Extract,
}

/// A type to write: as it goes into the file, and on one line for the fix's description.
struct Inferred {
    text: Vec<u16>,
    line: Vec<u16>,
    /// The value was changed to give it.
    mutated: bool,
}

struct Change {
    tracker: Tracker,
    mode: Mode,
}

fn join(parts: &[&[u16]]) -> Vec<u16> {
    parts.concat()
}

/// A type that is one tuple, over lines: the fix's copy of the type's node no longer says to
/// write it on one.
fn tuple_lines(text: Vec<u16>) -> Vec<u16> {
    let is = |c: u16, b: u8| c == u16::from(b);
    if text.len() < 3 || !is(text[0], b'[') || !is(text[text.len() - 1], b']') {
        return text;
    }
    let mut depth = 0i32;
    let mut quote = 0u16;
    let mut commas = Vec::new();
    for (i, &c) in text.iter().enumerate() {
        if quote != 0 {
            if c == quote && text[i - 1] != u16::from(b'\\') {
                quote = 0;
            }
            continue;
        }
        match c as u8 as char {
            '"' | '\'' | '`' if c < 128 => quote = c,
            '<' | '(' | '[' | '{' if c < 128 => depth += 1,
            '>' if c < 128 && is(text[i - 1], b'=') => {}
            '>' | ')' | ']' | '}' if c < 128 => {
                depth -= 1;
                if depth == 0 && i + 1 < text.len() {
                    return text;
                }
            }
            ',' if c < 128 && depth == 1 => commas.push(i),
            _ => {}
        }
    }
    let mut out = units("[");
    let mut from = 1;
    for at in commas.into_iter().chain([text.len() - 1]) {
        out.extend(units("\n    "));
        let part = &text[from..at];
        let part = &part[part.iter().position(|&c| c != 32).unwrap_or(0)..];
        for &c in part {
            out.push(c);
            if c == 10 {
                out.extend(units("    "));
            }
        }
        if at + 1 < text.len() {
            out.push(u16::from(b','));
        }
        from = at + 1;
    }
    out.extend(units("\n]"));
    out
}

/// The description of a type (`typeToStringForDiag`): a type literal written on one line, what
/// it holds as it is, and cut off where too long.
fn one_line(text: &[u16]) -> Vec<u16> {
    let text = String::from_utf16_lossy(text);
    let mut depth = 0i32;
    let closes_first = text.char_indices().all(|(at, c)| {
        match c {
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            _ => {}
        }
        depth > 0 || at + 1 == text.len()
    });
    let top = closes_first && (text.starts_with('{') && text.ends_with('}') || text.starts_with('[') && text.ends_with(']'));
    let mut out = String::new();
    let mut after_comment = false;
    for (i, line) in text.split('\n').enumerate() {
        if i == 0 {
            out.push_str(line);
            continue;
        }
        let spaces = line.len() - line.trim_start_matches(' ').len();
        let line = line.trim_start_matches(' ');
        if !top {
            out.push('\n');
            out.push_str(&" ".repeat(spaces));
        } else if spaces >= 8 || spaces == 4 && line.starts_with(['}', ']']) {
            out.push('\n');
            out.push_str(&" ".repeat(spaces - 4));
        } else if !(text.starts_with('[') && (out.ends_with('[') || line.starts_with(']'))) {
            // A comment on its own line stays on one, and one that runs to the end of its
            // line ends it.
            let comment = |line: &str| line.starts_with("/*") || line.starts_with("//");
            if after_comment {
                out.push('\n');
            } else {
                out.push(' ');
                if comment(line) {
                    out.push('\n');
                }
            }
        }
        let ends_in_comment = line.find(';').is_some_and(|at| line[at..].contains(" //"));
        after_comment = line.starts_with("/*") || line.starts_with("//") || ends_in_comment;
        out.push_str(line);
    }
    let units: Vec<u16> = out.encode_utf16().collect();
    // `defaultMaximumTruncationLength`
    if units.len() > 160 {
        let mut cut = units[..157].to_vec();
        cut.extend("...".encode_utf16());
        cut
    } else {
        units
    }
}

/// Where the comments that follow `end` on its line end.
pub(crate) fn comments_end(text: &[u16], mut end: usize) -> usize {
    loop {
        let mut at = end;
        while matches!(text.get(at), Some(9 | 32)) {
            at += 1;
        }
        if text.get(at) != Some(&u16::from(b'/')) {
            return end;
        }
        match text.get(at + 1).map(|&c| c as u8) {
            Some(b'*') => match text[at + 2..].windows(2).position(|w| w == [u16::from(b'*'), u16::from(b'/')]) {
                Some(close) => end = at + 2 + close + 2,
                None => return end,
            },
            Some(b'/') => return at + text[at..].iter().position(|&c| matches!(c, 10 | 13)).unwrap_or(text.len() - at),
            _ => return end,
        }
    }
}

/// `object[argument]`: a property access is made as a link of an optional chain, which an
/// element access outside the chain puts in parentheses.
fn element_access(object: Vec<u16>, dotted: bool, argument: &[u16]) -> Vec<u16> {
    let object = if dotted { join(&[&units("("), &object, &units(")")]) } else { object };
    join(&[&object, &units("["), argument, &units("]")])
}

/// A text over lines as lines with their levels of indentation.
fn lines_of(text: &[u16]) -> Vec<Line> {
    text.split(|&c| c == 10)
        .map(|line| {
            let spaces = line.iter().take_while(|&&c| c == 32).count();
            (spaces as i64 / 4, line[spaces..].to_vec())
        })
        .collect()
}

/// `Name<A, B, C>` with only the first `count` arguments.
fn with_arguments(text: &[u16], count: usize) -> Vec<u16> {
    let Some(open) = text.iter().position(|&c| c == u16::from(b'<')) else { return text.to_vec() };
    if count == 0 {
        return text[..open].to_vec();
    }
    let mut depth = 0i32;
    let mut seen = 1;
    for (i, &c) in text.iter().enumerate().skip(open + 1) {
        match c as u8 as char {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' if i > 0 && text[i - 1] == u16::from(b'=') => {}
            '>' | ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                if seen == count {
                    let mut out = text[..i].to_vec();
                    out.push(u16::from(b'>'));
                    return out;
                }
                seen += 1;
            }
            _ => {}
        }
    }
    text.to_vec()
}

impl<'p> Checker<'p> {
    pub(crate) fn fix_isolated_annotation(&mut self, fixes: &mut Fixes<'p>, start: u32, length: u32, out: &mut Vec<CodeFix>) {
        let actions = [
            (Action::Annotation, "add-annotation", Mode::Full),
            (Action::Annotation, "add-annotation", Mode::Relative),
            (Action::Annotation, "add-annotation", Mode::Widened),
            (Action::Assertion, "add-type-assertion", Mode::Full),
            (Action::Assertion, "add-type-assertion", Mode::Relative),
            (Action::Assertion, "add-type-assertion", Mode::Widened),
            (Action::Extract, "extract-expression", Mode::Full),
        ];
        self.keep_source_lines = true;
        self.writing_fix = true;
        for (action, name, mode) in actions {
            self.pending_imports.clear();
            let mut change = Change { tracker: Tracker::default(), mode };
            let said = match action {
                Action::Annotation => self.add_type_annotation(fixes, &mut change, start),
                Action::Assertion => self.add_inline_assertion(fixes, &mut change, start, length),
                Action::Extract => self.extract_as_variable(fixes, &mut change, start, length),
            };
            let symbols = std::mem::take(&mut self.pending_imports);
            let Some(said) = said else { continue };
            let mut tracker = change.tracker;
            self.write_imports(fixes, &mut tracker, &symbols);
            self.fix_if_changed(fixes, tracker, name, said, out);
        }
        self.keep_source_lines = false;
        self.writing_fix = false;
    }

    /// `canHaveTypeAnnotation`, and `findAncestorWithMissingType`.
    fn missing_type_holder(&self, node: Node) -> Node {
        let mut at = node;
        while at.is_some() {
            let kind = self.kind(at);
            let can = matches!(
                kind,
                k::GET_ACCESSOR | k::METHOD_DECLARATION | k::PROPERTY_DECLARATION | k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION
                    | k::ARROW_FUNCTION | k::VARIABLE_DECLARATION | k::PARAMETER | k::EXPORT_ASSIGNMENT | k::CLASS_DECLARATION
                    | k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN
            );
            let pattern = matches!(kind, k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN);
            if can && (!pattern || self.kind(self.parent(at)) == k::VARIABLE_DECLARATION) {
                return at;
            }
            at = self.parent(at);
        }
        Node::NONE
    }

    /// The function, or the variable holding one, that a property assigned to it belongs to.
    fn expando_holder(&mut self, node: Node) -> Node {
        let access = |kind| matches!(kind, k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION);
        let mut at = node;
        while at.is_some() {
            if u::is_statement(self.tree(at), at.id) {
                return Node::NONE;
            }
            if access(self.kind(at)) || self.kind(at) == k::BINARY_EXPRESSION {
                break;
            }
            at = self.parent(at);
        }
        if at.is_none() {
            return Node::NONE;
        }
        let declaration = at;
        let mut target = at;
        if self.kind(target) == k::BINARY_EXPRESSION {
            target = self.child(target, F::Left);
            if !access(self.kind(target)) && self.kind(target) != k::BINARY_EXPRESSION {
                return Node::NONE;
            }
        }
        if !access(self.kind(target)) {
            return Node::NONE;
        }
        let object = self.expression(target);
        let t = self.get_type_of_node(object);
        let properties = self.get_properties_of_type(t);
        let parent = self.parent(declaration);
        if !properties.iter().any(|&p| {
            let value = self.symbol(p).value_declaration;
            value == declaration || value == parent
        }) {
            return Node::NONE;
        }
        let symbol = self.ty(t).symbol;
        if symbol == 0 {
            return Node::NONE;
        }
        let function = self.symbol(symbol).value_declaration;
        if function.is_none() {
            return Node::NONE;
        }
        match self.kind(function) {
            k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION if self.kind(self.parent(function)) == k::VARIABLE_DECLARATION => {
                self.parent(function)
            }
            k::FUNCTION_DECLARATION => function,
            _ => Node::NONE,
        }
    }

    fn add_type_annotation(&mut self, fixes: &mut Fixes<'p>, change: &mut Change, start: u32) -> Option<Vec<u16>> {
        let token = self.token_for(fixes, start);
        let expando = self.expando_holder(token.node);
        if expando.is_some() {
            if self.kind(expando) == k::FUNCTION_DECLARATION {
                return self.namespace_for_expando(fixes, change, expando);
            }
            return self.fix_isolated_declaration(fixes, change, expando);
        }
        let holder = self.missing_type_holder(token.node);
        if holder.is_none() {
            return None;
        }
        self.fix_isolated_declaration(fixes, change, holder)
    }

    fn namespace_for_expando(&mut self, fixes: &mut Fixes<'p>, change: &mut Change, function: Node) -> Option<Vec<u16>> {
        let t = self.get_type_of_node(function);
        let properties = self.get_properties_of_type(t);
        let name = self.name(function);
        if name.is_none() || properties.is_empty() {
            return None;
        }
        let mut members: Vec<Line> = Vec::new();
        for &property in properties.iter() {
            let written = self.symbol_name(property);
            if !ferroedit_ts_syntax::chars::is_identifier_text(&written, self.program.options.emit_script_target()) {
                continue;
            }
            let value = self.symbol(property).value_declaration;
            if value.is_some() && self.kind(value) == k::VARIABLE_DECLARATION {
                continue;
            }
            let t = self.get_type_of_symbol(property);
            let inferred = self.importable_type(change, t, function, false)?;
            members.push((1, join(&[&units("export var "), &written, &units(": "), &inferred.text, &units(";")])));
        }
        if members.is_empty() {
            return None;
        }
        let export = self.has_modifier(function, mf::EXPORT);
        let head = if export { "export declare namespace " } else { "declare namespace " };
        let mut lines: Vec<Line> = vec![(0, join(&[&units(head), &self.node_text(name), &units(" {")]))];
        lines.extend(members);
        lines.push((0, units("}")));
        self.insert_after_member(fixes, &mut change.tracker, function, &lines);
        Some(description(d::Annotate_types_of_properties_expando_function_in_a_namespace, &[]))
    }

    fn fix_isolated_declaration(&mut self, fixes: &mut Fixes<'p>, change: &mut Change, node: Node) -> Option<Vec<u16>> {
        match self.kind(node) {
            k::PARAMETER | k::PROPERTY_DECLARATION | k::VARIABLE_DECLARATION => {
                let inferred = self.infer_for(fixes, change, node, None)?;
                let written = self.type_node(node);
                if written.is_some() {
                    let text = self.typed_at(fixes, self.fix_start(written), &inferred.text);
                    self.replace(&mut change.tracker, written, text);
                } else {
                    self.try_insert_annotation(fixes, change, node, &inferred.text)?;
                }
                Some(description(d::Add_annotation_of_type_0, &[&inferred.line]))
            }
            k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR => {
                if self.type_node(node).is_some() {
                    return None;
                }
                let inferred = self.infer_for(fixes, change, node, None)?;
                self.try_insert_annotation(fixes, change, node, &inferred.text)?;
                Some(description(d::Add_return_type_0, &[&inferred.line]))
            }
            k::EXPORT_ASSIGNMENT => self.extract_default_export(fixes, change, node),
            k::CLASS_DECLARATION => self.extract_base_class(fixes, change, node),
            k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN => self.extract_destructuring(fixes, change, node),
            _ => None,
        }
    }

    /// A new node's text as it goes into the line that `at` is on: formatted by itself, after
    /// `before` which only makes it parse, and indented as a line at the position would be
    /// (`formatNodeGivenIndentation`).
    fn placed(&mut self, fixes: &mut Fixes<'p>, at: u32, before: &str, text: &[u16]) -> Vec<u16> {
        let base = indentation_at(&mut Cst::new(&mut fixes.tree, fixes.text), at as usize, false, &fixes.options);
        let before = units(before);
        let written = self.formatted_new(fixes, &join(&[&before, text]), base);
        // The formatter may move what stands before.
        let mut skip = before.iter().filter(|&&c| c != 32).count();
        let mut from = 0;
        while skip > 0 && from < written.len() {
            if written[from] != 32 {
                skip -= 1;
            }
            from += 1;
        }
        while written.get(from) == Some(&32) && text.first() != Some(&32) {
            from += 1;
        }
        written[from..].to_vec()
    }

    /// A type as it goes into the line that `at` is on.
    fn typed_at(&mut self, fixes: &mut Fixes<'p>, at: u32, text: &[u16]) -> Vec<u16> {
        self.placed(fixes, at, "type T = ", text)
    }

    /// `insertNodeBefore` for a statement that is written over lines.
    fn insert_lines_before(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, before: Node, text: Vec<u16>) {
        let at = self.adjusted_start(before, 4);
        let base = self.column_of_line(fixes, self.fix_start(before));
        let keep = at == 0 || matches!(fixes.text[at as usize - 1], 10 | 13);
        let mut written = if keep { indentation_text(base, &fixes.options) } else { Vec::new() };
        written.extend(self.formatted_new(fixes, &text, base));
        written.push(10);
        tracker.changes.push((fixes.file, at, at, written));
    }

    /// `tryInsertTypeAnnotation`
    fn try_insert_annotation(&mut self, fixes: &mut Fixes<'p>, change: &mut Change, declaration: Node, text: &[u16]) -> Option<()> {
        let position = self.annotation_position(fixes, declaration).or_else(|| {
            // A function with no name and no parameters.
            if !u::is_function_like_kind(self.kind(declaration)) || !self.elements(declaration, F::Parameters).is_empty() {
                return None;
            }
            let from = self.fix_start(declaration) as usize;
            let open = from + fixes.text[from..].iter().position(|&c| c == u16::from(b'('))?;
            let close = ferroedit_ts_syntax::chars::skip_trivia(fixes.text, open + 1);
            (fixes.text.get(close) == Some(&u16::from(b')'))).then_some(close as u32 + 1)
        });
        let at = match position {
            Some(at) => at,
            None => {
                // An arrow function of one parameter without parentheses gets them.
                let parameters = self.elements(declaration, F::Parameters);
                if self.kind(declaration) != k::ARROW_FUNCTION || parameters.len() != 1 || self.has_parentheses(fixes, parameters[0]) {
                    return None;
                }
                let start = self.fix_start(parameters[0]);
                change.tracker.changes.push((fixes.file, start, start, units("(")));
                let end = self.end(parameters[0]);
                let text = self.typed_at(fixes, end, text);
                change.tracker.changes.push((fixes.file, end, end, join(&[&units("): "), &text])));
                return Some(());
            }
        };
        let text = self.typed_at(fixes, at, text);
        change.tracker.changes.push((fixes.file, at, at, join(&[&units(": "), &text])));
        Some(())
    }

    /// `typeToMinimizedReferenceType`, with what it takes to import the names.
    fn importable_type(&mut self, change: &mut Change, t: TypeId, enclosing: Node, unique: bool) -> Option<Inferred> {
        let _ = change;
        let mut symbols = Vec::new();
        let mut text = self.collecting_imports(&mut symbols, |c| c.declaration_type_text(t, enclosing, unique));
        self.pending_imports.extend(symbols);
        // A description is printed without the source's lines, which the edit keeps.
        let mut plain = self.without_source_lines(|c| c.declaration_type_text(t, enclosing, unique));
        if self.object_flags(t) & of::REFERENCE != 0 {
            let target = self.object(t).target;
            let parameters = self.object(target).local_type_parameters.clone();
            if let Some(parameters) = parameters {
                let arguments = self.get_type_arguments(t);
                if arguments.len() >= parameters.len() {
                    let arguments: Vec<TypeId> = arguments[..parameters.len()].to_vec();
                    let min = self.get_min_type_argument_count(&parameters);
                    let cutoff = (0..arguments.len()).find(|&cutoff| {
                        let filled = self.fill_missing_type_arguments(Some(arguments[..cutoff].to_vec()), &parameters, min, false);
                        filled == arguments
                    });
                    if let Some(cutoff) = cutoff {
                        text = with_arguments(&text, cutoff);
                        plain = with_arguments(&plain, cutoff);
                    }
                }
            }
        }
        let line = one_line(&plain);
        Some(Inferred { text: tuple_lines(text), line, mutated: false })
    }

    /// What `write` gives with copied types on one line.
    fn without_source_lines<R>(&mut self, write: impl FnOnce(&mut Self) -> R) -> R {
        let kept = std::mem::replace(&mut self.keep_source_lines, false);
        let mut symbols = Vec::new();
        let written = self.collecting_imports(&mut symbols, write);
        self.keep_source_lines = kept;
        written
    }

    /// `inferType`
    fn infer_for(&mut self, fixes: &mut Fixes<'p>, change: &mut Change, node: Node, variable: Option<TypeId>) -> Option<Inferred> {
        if change.mode == Mode::Relative {
            return self.relative_type(fixes, change, node);
        }
        let mut enclosing = node;
        while enclosing.is_some() && !u::is_declaration(self.tree(enclosing), enclosing.id) {
            enclosing = self.parent(enclosing);
        }
        if enclosing.is_none() {
            enclosing = self.source_file_node(node.file);
        }
        let signature = matches!(
            self.kind(node),
            k::FUNCTION_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::FUNCTION_EXPRESSION
                | k::ARROW_FUNCTION | k::CONSTRUCTOR
        );
        let mut t = if signature {
            let signature = self.get_signature_from_declaration(node);
            if self.get_type_predicate_of_signature(signature).is_some() {
                let mut symbols = Vec::new();
                let text = self.collecting_imports(&mut symbols, |c| c.declaration_return_text(signature, enclosing));
                self.pending_imports.extend(symbols);
                let line = one_line(&self.without_source_lines(|c| c.declaration_return_text(signature, enclosing)));
                return Some(Inferred { text, line, mutated: false });
            }
            self.get_return_type_of_signature(signature)
        } else {
            self.get_type_of_node(node)
        };
        if t == 0 {
            return None;
        }
        if change.mode == Mode::Widened {
            if let Some(variable) = variable {
                t = variable;
            }
            let widened = self.get_widened_literal_type(t);
            if self.is_type_assignable_to(widened, t) {
                return None;
            }
            t = widened;
        }
        if self.kind(node) == k::PARAMETER && self.requires_adding_implicit_undefined(node) {
            let undefined = self.intrinsics.undefined;
            t = self.get_union_type(&[undefined, t]);
        }
        let constant = self.kind(node) == k::VARIABLE_DECLARATION
            || self.kind(node) == k::PROPERTY_DECLARATION && self.has_modifier(node, mf::STATIC | mf::READONLY);
        let unique = constant && self.flags(t) & tf::UNIQUE_ES_SYMBOL != 0;
        self.importable_type(change, t, enclosing, unique)
    }

    /// A node as a synthesized copy of it prints.
    /// A node as the printer copies it, with the comments that follow it on its line.
    fn printed_copy(&self, node: Node) -> Vec<u16> {
        let mut copy = print_node(self.tree(node), self.source(node), node.id, &Replacements::new());
        let text = self.source(node);
        let end = self.end(node) as usize;
        let comments = &text[end..comments_end(text, end)];
        if let Some(at) = comments.iter().position(|&c| !matches!(c, 9 | 32)) {
            copy.push(32);
            copy.extend_from_slice(&comments[at..]);
            if comments.windows(2).any(|w| w == [u16::from(b'/'), u16::from(b'/')]) {
                copy.push(10);
            }
        }
        copy
    }

    fn const_assertion(&self, node: Node) -> bool {
        matches!(self.kind(node), k::AS_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION) && {
            let written = self.child(node, F::Type);
            written.is_some() && self.kind(written) == k::TYPE_REFERENCE && {
                let name = self.child(written, F::TypeName);
                self.kind(name) == k::IDENTIFIER && self.text_u16(name) == units("const").as_slice()
            }
        }
    }

    fn type_of_name(&mut self, text: Vec<u16>) -> Inferred {
        let written = join(&[&units("typeof "), &text]);
        Inferred { line: written.clone(), text: written, mutated: false }
    }

    /// `relativeType`: what the syntax says of a value, without its type.
    fn relative_type(&mut self, fixes: &mut Fixes<'p>, change: &mut Change, node: Node) -> Option<Inferred> {
        let kind = self.kind(node);
        if kind == k::PARAMETER {
            return None;
        }
        if kind == k::SHORTHAND_PROPERTY_ASSIGNMENT {
            let name = self.node_text(self.name(node));
            return Some(self.type_of_name(name));
        }
        if u::is_entity_name_expression(self.tree(node), node.id) {
            let text = self.printed_copy(node);
            return Some(self.type_of_name(text));
        }
        if self.const_assertion(node) {
            let inner = self.expression(node);
            return self.relative_type(fixes, change, inner);
        }
        if matches!(kind, k::ARRAY_LITERAL_EXPRESSION | k::OBJECT_LITERAL_EXPRESSION) {
            let mut at = node;
            while at.is_some() && self.kind(at) != k::VARIABLE_DECLARATION {
                at = self.parent(at);
            }
            let part = match at.is_some().then(|| self.name(at)) {
                Some(name) if self.kind(name) == k::IDENTIFIER => self.text_u16(name).to_vec(),
                _ => units("temp"),
            };
            return self.type_from_spreads(fixes, change, node, &part);
        }
        if kind == k::VARIABLE_DECLARATION {
            let initializer = self.child(node, F::Initializer);
            if initializer.is_some() {
                return self.relative_type(fixes, change, initializer);
            }
        }
        if kind == k::CONDITIONAL_EXPRESSION {
            let when_true = self.child(node, F::WhenTrue);
            let first = self.relative_type(fixes, change, when_true)?;
            let when_false = self.child(node, F::WhenFalse);
            let second = self.relative_type(fixes, change, when_false)?;
            let text = join(&[&first.text, &units(" | "), &second.text]);
            let line = join(&[&first.line, &units(" | "), &second.line]);
            return Some(Inferred { text, line, mutated: first.mutated || second.mutated });
        }
        None
    }

    /// The names of the file, which a new one must differ from.
    fn unused_name(&mut self, fixes: &Fixes, base: &[u16], optimistic: bool) -> Vec<u16> {
        let file = &self.program.files[fixes.file as usize];
        let mut used: HashSet<&[u16]> = HashSet::new();
        for n in &file.tree.nodes {
            if n.kind == k::IDENTIFIER {
                used.insert(file.tree.atoms.get(n.text));
            }
        }
        if optimistic && !used.contains(base) {
            return base.to_vec();
        }
        let mut stem = base.to_vec();
        if stem.last() != Some(&u16::from(b'_')) {
            stem.push(u16::from(b'_'));
        }
        (1..)
            .map(|i| join(&[&stem, &units(&i.to_string())]))
            .find(|name| !used.contains(name.as_slice()))
            .unwrap_or_default()
    }

    /// The statement that holds a node.
    fn holding_statement(&self, node: Node) -> Node {
        let mut at = node;
        while at.is_some() && !u::is_statement(self.tree(at), at.id) {
            at = self.parent(at);
        }
        at
    }

    /// `typeFromArraySpreadElements` and `typeFromObjectSpreadAssignment`: the parts of a
    /// literal become variables, and its type is that of them together.
    fn type_from_spreads(&mut self, fixes: &mut Fixes<'p>, change: &mut Change, node: Node, name: &[u16]) -> Option<Inferred> {
        let array = self.kind(node) == k::ARRAY_LITERAL_EXPRESSION;
        let mut constant = false;
        let mut at = node;
        while at.is_some() {
            if self.const_assertion(at) {
                constant = true;
                break;
            }
            at = self.parent(at);
        }
        if array && !constant {
            return None;
        }
        let children = self.elements(node, if array { F::Elements } else { F::Properties });
        let spread_kind = if array { k::SPREAD_ELEMENT } else { k::SPREAD_ASSIGNMENT };
        if !children.iter().any(|&c| self.kind(c) == spread_kind) {
            return None;
        }
        let statement = self.holding_statement(node);
        let mut types: Vec<Vec<u16>> = Vec::new();
        let mut spreads: Vec<Vec<u16>> = Vec::new();
        let mut variables: Vec<Vec<u16>> = Vec::new();
        let mut plain: Vec<Vec<u16>> = Vec::new();
        let ellipsis = units("...");
        // Each part that is not a name of its own goes into a variable.
        let mut make = |c: &mut Self, value: Vec<u16>, spreads: &mut Vec<Vec<u16>>, types: &mut Vec<Vec<u16>>| {
            let base = join(&[name, &units("_Part"), &units(&(spreads.len() + 1).to_string())]);
            let part = c.unused_name(fixes, &base, true);
            let value = if constant { join(&[&value, &units(" as const")]) } else { value };
            variables.push(join(&[&units("const "), &part, &units(" = "), &value, &units(";")]));
            types.push(join(&[&units("typeof "), &part]));
            spreads.push(join(&[&units("..."), &part]));
        };
        let literal = |plain: &[Vec<u16>]| {
            let (open, close) = if array { ("[\n", "\n]") } else { ("{\n", "\n}") };
            let separator = units(",\n    ");
            join(&[&units(open), &units("    "), &plain.join(&separator[..]), &units(close)])
        };
        for child in children {
            if self.kind(child) == spread_kind {
                if !plain.is_empty() {
                    let value = literal(&plain);
                    make(self, value, &mut spreads, &mut types);
                    plain.clear();
                }
                let expression = self.expression(child);
                if u::is_entity_name_expression(self.tree(expression), expression.id) {
                    let text = self.printed_copy(expression);
                    types.push(join(&[&units("typeof "), &text]));
                    spreads.push(join(&[&ellipsis, &text]));
                } else {
                    let value = self.printed_copy(expression);
                    make(self, value, &mut spreads, &mut types);
                }
            } else {
                plain.push(self.printed_copy(child));
            }
        }
        if spreads.is_empty() {
            return None;
        }
        if !plain.is_empty() {
            let value = literal(&plain);
            make(self, value, &mut spreads, &mut types);
        }
        for variable in variables {
            self.insert_lines_before(fixes, &mut change.tracker, statement, variable);
        }
        let (open, close) = if array { ("[\n    ", "\n]") } else { ("{\n    ", "\n}") };
        let separator = units(",\n    ");
        let replaced = join(&[&units(open), &spreads.join(&separator[..]), &units(close)]);
        self.replace(&mut change.tracker, node, replaced);
        let text = if array {
            let rest: Vec<Vec<u16>> = types.iter().map(|t| join(&[&ellipsis, t])).collect();
            let separator = units(",\n    ");
            join(&[&units("[\n    "), &rest.join(&separator[..]), &units("\n]")])
        } else {
            let separator = units(" & ");
            types.join(&separator[..])
        };
        Some(Inferred { line: one_line(&text), text, mutated: true })
    }

    /// `findBestFittingNode`
    fn best_fitting_node(&mut self, fixes: &mut Fixes<'p>, start: u32, length: u32) -> Node {
        let token = self.token_for(fixes, start);
        let mut node = token.node;
        while node.is_some() && self.end(node) < start + length {
            node = self.parent(node);
        }
        while node.is_some() {
            let parent = self.parent(node);
            if parent.is_some() && self.pos(parent) == self.pos(node) && self.end(parent) == self.end(node) {
                node = parent;
            } else {
                break;
            }
        }
        if node.is_some() && self.kind(node) == k::IDENTIFIER {
            let parent = self.parent(node);
            if matches!(
                self.kind(parent),
                k::VARIABLE_DECLARATION | k::PARAMETER | k::PROPERTY_DECLARATION | k::PROPERTY_ASSIGNMENT | k::BINDING_ELEMENT
                    | k::ENUM_MEMBER
            ) {
                let initializer = self.child(parent, F::Initializer);
                if initializer.is_some() {
                    return initializer;
                }
            }
        }
        node
    }

    fn has_ancestor(&self, node: Node, of: impl Fn(u16) -> bool) -> bool {
        let mut at = node;
        while at.is_some() {
            if of(self.kind(at)) {
                return true;
            }
            at = self.parent(at);
        }
        false
    }

    fn is_signature_declaration(&self, node: Node) -> bool {
        matches!(
            self.kind(node),
            k::FUNCTION_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::FUNCTION_EXPRESSION
                | k::ARROW_FUNCTION | k::CONSTRUCTOR | k::METHOD_SIGNATURE | k::CALL_SIGNATURE | k::CONSTRUCT_SIGNATURE
        )
    }

    fn asserted(&self, value: Vec<u16>, node: Node) -> Vec<u16> {
        // `needsParenthesizedExpressionForAssertion`
        let bare = u::is_entity_name_expression(self.tree(node), node.id)
            || matches!(self.kind(node), k::CALL_EXPRESSION | k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION);
        if bare {
            value
        } else {
            join(&[&units("("), &value, &units(")")])
        }
    }

    fn add_inline_assertion(&mut self, fixes: &mut Fixes<'p>, change: &mut Change, start: u32, length: u32) -> Option<Vec<u16>> {
        let token = self.token_for(fixes, start);
        if self.expando_holder(token.node).is_some() {
            return None;
        }
        let target = self.best_fitting_node(fixes, start, length);
        if target.is_none() || self.is_signature_declaration(target) || self.is_signature_declaration(self.parent(target)) {
            return None;
        }
        let expression = u::is_expression(self.tree(target), target.id);
        let shorthand = self.kind(target) == k::SHORTHAND_PROPERTY_ASSIGNMENT;
        if !shorthand && u::is_declaration(self.tree(target), target.id) {
            return None;
        }
        if self.has_ancestor(target, |kind| matches!(kind, k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN | k::ENUM_MEMBER)) {
            return None;
        }
        if expression
            && (self.has_ancestor(target, |kind| kind == k::HERITAGE_CLAUSE) || u::is_part_of_type_node(self.tree(target), target.id))
        {
            return None;
        }
        if self.kind(target) == k::SPREAD_ELEMENT {
            return None;
        }
        let mut variable = target;
        while variable.is_some() && self.kind(variable) != k::VARIABLE_DECLARATION {
            variable = self.parent(variable);
        }
        let t = variable.is_some().then(|| self.get_type_of_node(variable));
        if t.is_some_and(|t| self.flags(t) & tf::UNIQUE_ES_SYMBOL != 0) {
            return None;
        }
        if !(expression || shorthand) {
            return None;
        }
        let inferred = self.infer_for(fixes, change, target, t)?;
        if inferred.mutated {
            return None;
        }
        if shorthand {
            let name = self.name(target);
            let value = self.asserted(self.node_text(name), name);
            let end = self.end(target);
            let text = join(&[&value, &units(" as "), &inferred.text]);
            let text = join(&[&units(": "), &self.placed(fixes, end, "x = ", &text)]);
            change.tracker.changes.push((fixes.file, end, end, text));
        } else {
            let value = self.asserted(self.printed_copy(target), target);
            // The copy that `satisfies` takes is written on one line where it is a tuple, and
            // the type after `as` begins on the line of its bracket.
            let (first, second) = match inferred.text.strip_prefix(units("[\n    ").as_slice()) {
                Some(rest) => (inferred.line.clone(), join(&[&units("["), rest])),
                None => (inferred.text.clone(), inferred.text.clone()),
            };
            let text = join(&[&value, &units(" satisfies "), &first, &units(" as "), &second]);
            if text.contains(&10) {
                let from = self.fix_start(target);
                let text = self.placed(fixes, from, "x = ", &text);
                change.tracker.changes.push((fixes.file, from, self.end(target), text));
            } else {
                self.replace(&mut change.tracker, target, text);
            }
        }
        Some(description(d::Add_satisfies_and_an_inline_type_assertion_with_0, &[&inferred.line]))
    }

    fn extract_as_variable(&mut self, fixes: &mut Fixes<'p>, change: &mut Change, start: u32, length: u32) -> Option<Vec<u16>> {
        let target = self.best_fitting_node(fixes, start, length);
        if target.is_none() || self.is_signature_declaration(target) || self.is_signature_declaration(self.parent(target)) {
            return None;
        }
        if !u::is_expression(self.tree(target), target.id) {
            return None;
        }
        if self.kind(target) == k::ARRAY_LITERAL_EXPRESSION {
            let text = join(&[&self.printed_copy(target), &units(" as const")]);
            self.replace(&mut change.tracker, target, text);
            return Some(description(d::Mark_array_literal_as_const, &[]));
        }
        let mut property = target;
        while property.is_some() && self.kind(property) != k::PROPERTY_ASSIGNMENT {
            property = self.parent(property);
        }
        if property.is_none() {
            return None;
        }
        if property == self.parent(target) && u::is_entity_name_expression(self.tree(target), target.id) {
            return None;
        }
        // `getIdentifierForNode`
        let base = if self.kind(target) == k::PROPERTY_ACCESS_EXPRESSION && {
            let name = self.name(target);
            let atom = self.text(name);
            self.kind(name) == k::IDENTIFIER && self.resolve_name(target, atom, sf::VALUE, None, false, false) == 0
        } {
            self.text_u16(self.name(target)).to_vec()
        } else {
            units("newLocal")
        };
        let name = self.unused_name(fixes, &base, true);
        let mut replaced = target;
        let mut value = self.printed_copy(target);
        if self.kind(target) == k::SPREAD_ELEMENT {
            replaced = self.parent(target);
            while self.kind(replaced) == k::PARENTHESIZED_EXPRESSION {
                replaced = self.parent(replaced);
            }
            value = self.printed_copy(replaced);
            if self.const_assertion(self.parent(replaced)) {
                replaced = self.parent(replaced);
                value = self.printed_copy(replaced);
            } else {
                value.extend(units(" as const"));
            }
        }
        if u::is_entity_name_expression(self.tree(replaced), replaced.id) {
            return None;
        }
        let statement = self.holding_statement(target);
        let line = join(&[&units("const "), &name, &units(" = "), &value, &units(";")]);
        self.insert_lines_before(fixes, &mut change.tracker, statement, line);
        let text = join(&[&name, &units(" as typeof "), &name]);
        self.replace(&mut change.tracker, replaced, text);
        Some(description(d::Extract_to_variable_and_replace_with_0_as_typeof_0, &[&name]))
    }

    fn extract_default_export(&mut self, fixes: &mut Fixes<'p>, change: &mut Change, node: Node) -> Option<Vec<u16>> {
        if self.tree(node).node(node.id).aux != 0 {
            return None;
        }
        let expression = self.expression(node);
        let inferred = self.infer_for(fixes, change, expression, None)?;
        let name = self.unused_name(fixes, &units("_default"), false);
        let value = self.printed_copy(expression);
        let declared = join(&[&units("const "), &name, &units(": "), &inferred.text, &units(" = "), &value, &units(";")]);
        let exported = join(&[&units("export default "), &name, &units(";")]);
        self.replace_with_nodes(fixes, &mut change.tracker, node, &[declared, exported]);
        Some(description(d::Extract_default_export_to_variable, &[]))
    }

    fn extract_base_class(&mut self, fixes: &mut Fixes<'p>, change: &mut Change, class: Node) -> Option<Vec<u16>> {
        let extends = self
            .elements(class, F::HeritageClauses)
            .into_iter()
            .find(|&c| u32::from(self.tree(c).node(c.id).aux) == u32::from(k::EXTENDS_KEYWORD))?;
        let heritage = self.elements(extends, F::Types).first().copied()?;
        let expression = self.expression(heritage);
        let inferred = self.infer_for(fixes, change, expression, None)?;
        let class_name = self.name(class);
        let base = if class_name.is_some() {
            join(&[self.text_u16(class_name), &units("Base")])
        } else {
            units("Anonymous")
        };
        let name = self.unused_name(fixes, &base, true);
        // The expression and what follows it on its line go.
        let end = comments_end(fixes.text, self.end(heritage) as usize);
        let value = self.printed_copy(expression);
        let declared = join(&[&units("const "), &name, &units(": "), &inferred.text, &units(" = "), &value, &units(";")]);
        self.insert_lines_before(fixes, &mut change.tracker, class, declared);
        let from = self.pos(heritage);
        change.tracker.changes.push((fixes.file, from, end as u32, join(&[&units(" "), &name])));
        Some(description(d::Extract_base_class_to_variable, &[]))
    }

    fn extract_destructuring(&mut self, fixes: &mut Fixes<'p>, change: &mut Change, pattern: Node) -> Option<Vec<u16>> {
        let declaration = self.parent(pattern);
        let statement = self.parent(self.parent(declaration));
        let initializer = self.child(declaration, F::Initializer);
        if initializer.is_none() {
            return None;
        }
        let mut lines: Vec<Vec<u16>> = Vec::new();
        let base = if self.kind(initializer) == k::IDENTIFIER {
            self.node_text(initializer)
        } else {
            let name = self.unused_name(fixes, &units("dest"), true);
            let value = self.printed_copy(initializer);
            lines.push(join(&[&units("const "), &name, &units(" = "), &value, &units(";")]));
            name
        };
        // Each element with the expression that reads it, in the order found: nested patterns
        // come after their siblings.
        let mut elements: Vec<(Node, Vec<u16>, bool)> = Vec::new();
        self.pattern_elements(pattern, &base, false, &mut elements);
        let mut computed = 0u8;
        let mut at = 0;
        while at < elements.len() {
            let (element, mut access, mut dotted) = elements[at].clone();
            at += 1;
            let property = self.child(element, F::PropertyName);
            if property.is_some() && self.kind(property) == k::COMPUTED_PROPERTY_NAME {
                // The name made for a computed key.
                let name = self.unused_name(fixes, &join(&[&units("_"), &[u16::from(b'a' + computed % 26)]]), true);
                computed += 1;
                let expression = self.expression(property);
                let value = self.printed_copy(expression);
                lines.push(join(&[&units("const "), &name, &units(" = "), &value, &units(";")]));
                access = element_access(access, dotted, &name);
                dotted = false;
            }
            let name = self.name(element);
            if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
                self.pattern_elements(name, &access, dotted, &mut elements);
                continue;
            }
            let inferred = self.infer_for(fixes, change, name, None);
            let fallback = self.child(element, F::Initializer);
            let mut value = access;
            if fallback.is_some() {
                let base = if property.is_some() && self.kind(property) == k::IDENTIFIER {
                    self.text_u16(property).to_vec()
                } else {
                    units("temp")
                };
                let temporary = self.unused_name(fixes, &base, true);
                lines.push(join(&[&units("const "), &temporary, &units(" = "), &value, &units(";")]));
                let fallback = self.printed_copy(fallback);
                value = join(&[&temporary, &units(" === undefined ? "), &fallback, &units(" : "), &value]);
            }
            let export = if self.has_modifier(statement, mf::EXPORT) { "export " } else { "" };
            let written = inferred.map_or_else(Vec::new, |i| join(&[&units(": "), &i.text]));
            let name = self.node_text(name);
            lines.push(join(&[&units(export), &units("const "), &name, &written, &units(" = "), &value, &units(";")]));
        }
        let list = self.parent(declaration);
        let declarations = self.elements(list, F::Declarations);
        if declarations.len() > 1 {
            let kept: Vec<Vec<u16>> = declarations.iter().filter(|&&d| d != declaration).map(|&d| self.printed_copy(d)).collect();
            let start = self.fix_start(list) as usize;
            let keyword: Vec<u16> = fixes.text[start..].iter().copied().take_while(|&c| !matches!(c, 9 | 10 | 13 | 32)).collect();
            let export = if self.has_modifier(statement, mf::EXPORT) { "export " } else { "" };
            let separator = units(", ");
            lines.push(join(&[&units(export), &keyword, &units(" "), &kept.join(&separator[..]), &units(";")]));
        }
        self.replace_with_nodes(fixes, &mut change.tracker, statement, &lines);
        Some(description(d::Extract_binding_expressions_to_variable, &[]))
    }

    /// `addArrayBindingPatterns` and `addObjectBindingPatterns`: each element with what reads it,
    /// and whether that ends in a property access.
    fn pattern_elements(&mut self, pattern: Node, base: &[u16], dotted: bool, out: &mut Vec<(Node, Vec<u16>, bool)>) {
        let array = self.kind(pattern) == k::ARRAY_BINDING_PATTERN;
        for (i, element) in self.elements(pattern, F::Elements).into_iter().enumerate() {
            if self.kind(element) == k::OMITTED_EXPRESSION {
                continue;
            }
            let property = self.child(element, F::PropertyName);
            let (access, dotted) = if array {
                (element_access(base.to_vec(), dotted, &units(&i.to_string())), false)
            } else if property.is_some() && self.kind(property) == k::COMPUTED_PROPERTY_NAME {
                (base.to_vec(), dotted)
            } else {
                let name = if property.is_some() { property } else { self.name(element) };
                (join(&[base, &units("."), self.text_u16(name)]), true)
            };
            out.push((element, access, dotted));
        }
    }
}
