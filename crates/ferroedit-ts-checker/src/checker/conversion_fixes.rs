//! `requireInTs`, `convertTypedefToType` and `addOptionalPropertyUndefined`.

use ferroedit_ts_services::cst::Cst;
use ferroedit_ts_syntax::ast::bits;
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::*;
use super::member_fixes::Line;
use super::Checker;

impl<'p> Checker<'p> {
    /// Replaces a range with lines printed for a new node, indented as TypeScript indents what
    /// goes at the range's start.
    fn replace_with_printed(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, from: u32, to: u32, prefix: &[u16], lines: &[Line], suffix: &[u16]) {
        let start_of_line = from == 0 || fixes.text[from as usize - 1] == 10 || fixes.text[from as usize - 1] == 13;
        let options = fixes.options.clone();
        let base = {
            let mut cst = Cst::new(&mut fixes.tree, fixes.text);
            ferroedit_ts_services::formatting::indentation_at(&mut cst, from as usize, start_of_line || prefix == [10], &options)
        };
        let text = self.printed(fixes, prefix, lines, base, suffix, start_of_line);
        tracker.changes.push((fixes.file, from, to, text));
    }

    pub(crate) fn fix_require_in_ts(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let call = if token.written { self.parent(token.node) } else { token.node };
        if call.is_none() || !self.is_require_call(call, true) {
            return;
        }
        let declaration = self.parent(call);
        if declaration.is_none() || self.kind(declaration) != k::VARIABLE_DECLARATION {
            return;
        }
        let statement = self.parent(self.parent(declaration));
        if self.kind(statement) != k::VARIABLE_STATEMENT {
            return;
        }
        let name = self.name(declaration);
        let argument = self.elements(call, F::Arguments)[0];
        let specifier = if self.kind(argument) == k::NO_SUBSTITUTION_TEMPLATE_LITERAL {
            let value = self.text_u16(argument).to_vec();
            self.string_literal(fixes, &value)
        } else {
            self.node_text(argument)
        };
        let line = match self.kind(name) {
            k::IDENTIFIER => {
                let name = self.node_text(name);
                if self.program.options.allow_synthetic_default_imports() {
                    [units("import "), name, units(" from "), specifier, units(";")].concat()
                } else {
                    [units("import "), name, units(" = require("), specifier, units(");")].concat()
                }
            }
            k::OBJECT_BINDING_PATTERN => {
                let mut specifiers = Vec::new();
                for element in self.elements(name, F::Elements) {
                    let written = self.name(element);
                    if self.kind(written) != k::IDENTIFIER || self.child(element, F::Initializer).is_some() {
                        return;
                    }
                    let property = self.child(element, F::PropertyName);
                    let mut text = Vec::new();
                    if property.is_some() && self.kind(property) == k::IDENTIFIER {
                        text = [self.node_text(property), units(" as ")].concat();
                    }
                    text.extend(self.node_text(written));
                    specifiers.push(text);
                }
                if specifiers.is_empty() {
                    return;
                }
                [units("import { "), specifiers.join(&units(", ")[..]), units(" } from "), specifier, units(";")].concat()
            }
            _ => return,
        };
        let mut tracker = Tracker::default();
        let (from, to) = (self.fix_start(statement), self.end(statement));
        self.replace_with_printed(fixes, &mut tracker, from, to, &[], &[(0, line)], &[]);
        self.fix_if_changed(fixes, tracker, "requireInTs", description(d::Convert_require_to_import, &[]), out);
    }

    pub(crate) fn fix_convert_typedef(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        // The token at the diagnostic: where a doc comment shares its start with the tokens of the
        // node after it, the search can land on those instead, and nothing is offered.
        let token = self.token_for(fixes, start);
        if !token.written || token.kind != k::JS_DOC_TYPEDEF_TAG {
            return;
        }
        let tag = token.node;
        let expression = self.child(tag, F::TypeExpression);
        let name = self.child(tag, F::FullName);
        if expression.is_none() || name.is_none() {
            return;
        }
        let name = self.node_text(name);
        let mut lines: Vec<Line> = Vec::new();
        match self.kind(expression) {
            k::JS_DOC_TYPE_LITERAL => {
                let members = self.property_signature_lines(expression, 1);
                if members.is_empty() {
                    return;
                }
                lines.push((0, [units("interface "), name, units(" {")].concat()));
                lines.extend(members);
                lines.push((0, units("}")));
            }
            k::JS_DOC_TYPE_EXPRESSION => {
                let written = self.child(expression, F::Type);
                if written.is_none() {
                    return;
                }
                let mut type_lines = self.cloned_type_lines(written, 0);
                let Some(first) = type_lines.first_mut() else { return };
                first.1 = [units("type "), name, units(" = "), std::mem::take(&mut first.1)].concat();
                if let Some(last) = type_lines.last_mut() {
                    last.1.push(u16::from(b';'));
                }
                lines.extend(type_lines);
            }
            _ => return,
        }

        let comment = self.parent(tag);
        let tags = self.elements(comment, F::Tags);
        let Some(index) = tags.iter().position(|&t| t == tag) else { return };
        let comment_start = self.pos(comment);
        let comment_end = self.end(comment);
        let text = fixes.text;
        // The text of the comment before its first tag, if any.
        let leading = &text[(comment_start as usize + 3).min(text.len())..self.pos(tags[0]) as usize];
        let has_comment = leading.iter().any(|&c| !matches!(c, 9 | 10 | 13 | 32 | 42));
        let end_of_text = |from: u32, to: u32| {
            let mut at = to;
            while at > from && matches!(text[at as usize - 1], 9 | 10 | 13 | 32 | 42 | 47) {
                at -= 1;
            }
            if at > from {
                at
            } else {
                to
            }
        };
        let mut from = comment_start;
        let mut prefix = Vec::new();
        if index > 0 {
            from = end_of_text(self.pos(tags[index - 1]), self.pos(tag));
            prefix = units("\n */\n");
        } else if has_comment {
            from = end_of_text(comment_start, self.pos(tag));
            prefix = units("\n */\n");
        }
        let mut to = comment_end;
        let mut suffix = Vec::new();
        if let Some(&next) = tags.get(index + 1) {
            to = self.pos(next);
            suffix = units("\n/**\n * ");
        }
        let mut tracker = Tracker::default();
        self.replace_with_printed(fixes, &mut tracker, from, to, &prefix, &lines, &suffix);
        self.fix_if_changed(fixes, tracker, "convertTypedefToType", description(d::Convert_typedef_to_TypeScript_type, &[]), out);
    }

    /// The property signatures a JSDoc type literal becomes.
    fn property_signature_lines(&mut self, literal: Node, level: i64) -> Vec<Line> {
        let mut lines = Vec::new();
        for property in self.elements(literal, F::JsDocPropertyTags) {
            let expression = self.child(property, F::TypeExpression);
            if expression.is_none() {
                continue;
            }
            let written = self.child(expression, F::Type);
            let mut name = self.name(property);
            if name.is_some() && self.kind(name) == k::QUALIFIED_NAME {
                name = self.child(name, F::Right);
            }
            if written.is_none() || name.is_none() {
                continue;
            }
            let mut head = self.node_text(name);
            if self.tree(property).node(property.id).bits & bits::BRACKETED != 0 {
                head.push(u16::from(b'?'));
            }
            head.extend(units(": "));
            let mut type_lines = if self.kind(written) == k::JS_DOC_TYPE_LITERAL {
                let members = self.property_signature_lines(written, level + 1);
                let mut out = vec![(level, units("{"))];
                out.extend(members);
                out.push((level, units("}")));
                out
            } else {
                self.cloned_type_lines(written, level)
            };
            let Some(first) = type_lines.first_mut() else { continue };
            first.1 = [head, std::mem::take(&mut first.1)].concat();
            if let Some(last) = type_lines.last_mut() {
                last.1.push(u16::from(b';'));
            }
            lines.extend(type_lines);
        }
        lines
    }

    /// A copy of a written type as the printer writes it: a type literal takes a line a member.
    fn cloned_type_lines(&mut self, node: Node, level: i64) -> Vec<Line> {
        if self.kind(node) != k::TYPE_LITERAL {
            return vec![(level, self.node_text(node))];
        }
        let members = self.elements(node, F::Members);
        if members.is_empty() {
            return vec![(level, units("{}"))];
        }
        let members: Vec<Vec<u16>> = members
            .into_iter()
            .map(|member| {
                let mut text = self.node_text(member);
                while text.last().is_some_and(|&c| c == u16::from(b';') || c == u16::from(b',')) {
                    text.pop();
                }
                text.push(u16::from(b';'));
                text
            })
            .collect();
        // One written on a line stays on a line.
        if !self.node_text(node).contains(&10) {
            return vec![(level, [units("{ "), members.join(&units(" ")[..]), units(" }")].concat())];
        }
        let mut lines = vec![(level, units("{"))];
        lines.extend(members.into_iter().map(|text| (level + 1, text)));
        lines.push((level, units("}")));
        lines
    }

    pub(crate) fn fix_optional_undefined(&mut self, fixes: &mut Fixes<'p>, start: u32, length: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let mut error = token.node;
        while error.is_some() {
            if self.fix_start(error) < start || self.end(error) > start + length {
                return;
            }
            if u::is_expression_kind(self.kind(error)) && self.fix_start(error) == start && self.end(error) == start + length {
                break;
            }
            error = self.parent(error);
        }
        if error.is_none() {
            return;
        }
        let Some((source, target)) = self.source_and_target(error) else { return };
        let mut target_type = None;
        // Writing `undefined` to a property: its object's type has the optional properties.
        if self.kind(target) == k::PROPERTY_ACCESS_EXPRESSION {
            let object = self.get_type_of_node(self.expression(target));
            if !self.exact_optional_properties(object).is_empty() && self.get_type_of_node(source) == self.intrinsics.undefined {
                target_type = Some(object);
            }
        }
        let target_type = match target_type {
            Some(t) => t,
            None => self.get_type_of_node(target),
        };
        let symbol = self.ty(target_type).symbol;
        if symbol != 0 {
            let declared = &self.symbol(symbol).declarations;
            if declared.iter().any(|&n| self.program.files[n.file as usize].file_name.ends_with(".d.ts")) {
                return;
            }
        }
        let mut tracker = Tracker::default();
        for property in self.exact_optional_properties(target_type) {
            let declaration = self.symbol(property).value_declaration;
            if declaration.is_none() || !matches!(self.kind(declaration), k::PROPERTY_SIGNATURE | k::PROPERTY_DECLARATION) || declaration.file != fixes.file {
                continue;
            }
            let written = self.child(declaration, F::Type);
            if written.is_none() {
                continue;
            }
            let members = if self.kind(written) == k::UNION_TYPE { self.elements(written, F::Types) } else { vec![written] };
            let mut text = Vec::new();
            for member in members {
                let parens = matches!(self.kind(member), k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE | k::CONDITIONAL_TYPE);
                if parens {
                    text.push(u16::from(b'('));
                }
                text.extend(self.node_text(member));
                if parens {
                    text.push(u16::from(b')'));
                }
                text.push(u16::from(b'|'));
            }
            text.extend(units("undefined"));
            tracker.changes.push((fixes.file, self.fix_start(written), self.end(written), text));
        }
        self.fix_if_changed(fixes, tracker, "addOptionalPropertyUndefined", description(d::Add_undefined_to_optional_property_type, &[]), out);
    }

    /// `getExactOptionalProperties`
    fn exact_optional_properties(&mut self, t: TypeId) -> Vec<SymbolId> {
        let properties = self.get_properties_of_type(t).to_vec();
        properties
            .into_iter()
            .filter(|&p| {
                let t = self.get_type_of_symbol(p);
                self.contains_missing_type(t)
            })
            .collect()
    }

    /// `getSourceTarget`: what is assigned, and where to, at an error.
    fn source_and_target(&mut self, error: Node) -> Option<(Node, Node)> {
        let parent = self.parent(error);
        match self.kind(parent) {
            k::BINARY_EXPRESSION => {
                let operator = self.child(parent, F::OperatorToken);
                (self.kind(operator) == k::EQUALS_TOKEN).then(|| (self.child(parent, F::Right), self.child(parent, F::Left)))
            }
            k::VARIABLE_DECLARATION => {
                let initializer = self.initializer(parent);
                initializer.is_some().then(|| (initializer, self.name(parent)))
            }
            k::CALL_EXPRESSION => {
                let symbol = self.get_symbol_at_location(self.expression(parent));
                if symbol == 0 {
                    return None;
                }
                let declaration = self.symbol(symbol).value_declaration;
                if declaration.is_none() || !u::is_function_like_kind(self.kind(declaration)) {
                    return None;
                }
                let index = self.elements(parent, F::Arguments).iter().position(|&a| a == error)?;
                let parameter = *self.elements(declaration, F::Parameters).get(index)?;
                let name = self.name(parameter);
                (self.kind(name) == k::IDENTIFIER).then_some((error, name))
            }
            kind @ (k::PROPERTY_ASSIGNMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT) => {
                let name = self.name(parent);
                if kind == k::PROPERTY_ASSIGNMENT && self.kind(name) != k::IDENTIFIER {
                    return None;
                }
                let (_, target) = self.source_and_target(self.parent(parent))?;
                let object = self.get_type_of_node(target);
                let atom = self.symbol_at_name(object, name)?;
                let declaration = self.symbol(atom).declarations.first().copied()?;
                let source = if kind == k::PROPERTY_ASSIGNMENT { self.initializer(parent) } else { name };
                Some((source, declaration))
            }
            _ => None,
        }
    }

    fn symbol_at_name(&mut self, object: TypeId, name: Node) -> Option<SymbolId> {
        let text = self.text_u16(name).to_vec();
        self.get_properties_of_type(object).to_vec().into_iter().find(|&p| self.symbol_name(p) == text)
    }
}
