//! `addMissingParam` and `addOptionalParam`, for a call with more arguments than the function
//! takes, and `annotateWithTypeFromJSDoc`.

use ferroedit_ts_syntax::ast::bits;
use ferroedit_ts_syntax::chars;
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::*;
use super::Checker;

/// A parameter to add, before the argument at `position`.
struct Added {
    position: usize,
    name: Vec<u16>,
    type_text: Vec<u16>,
    optional: bool,
}

impl<'p> Checker<'p> {
    pub(crate) fn fix_missing_parameters(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let mut call = token.node;
        while call.is_some() && self.kind(call) != k::CALL_EXPRESSION {
            call = self.parent(call);
        }
        if call.is_none() {
            return;
        }
        let arguments = self.elements(call, F::Arguments);
        if arguments.is_empty() {
            return;
        }
        let callee = self.get_type_of_node(self.expression(call));
        let symbol = self.ty(callee).symbol;
        if symbol == 0 {
            return;
        }
        let convertible: Vec<Node> = self
            .symbol(symbol)
            .declarations
            .iter()
            .copied()
            .filter(|&n| matches!(self.kind(n), k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::METHOD_DECLARATION | k::ARROW_FUNCTION))
            .collect();
        let Some(&implementation) = convertible.last() else { return };
        if self.child(implementation, F::Body).is_none() || self.is_from_library(implementation) {
            return;
        }
        let parent = self.parent(implementation);
        let name = if self.name_of_declaration(implementation).is_some() {
            self.name_of_declaration(implementation)
        } else if matches!(self.kind(parent), k::VARIABLE_DECLARATION | k::PROPERTY_DECLARATION | k::PARAMETER) {
            self.name(parent)
        } else {
            return;
        };
        let name = self.node_text(name);
        let parameters = self.elements(implementation, F::Parameters);
        if parameters.len() > arguments.len() {
            return;
        }
        let mut declarations = vec![implementation];
        for &overload in &convertible {
            if self.child(overload, F::Body).is_some() {
                continue;
            }
            let count = self.elements(overload, F::Parameters).len();
            if count == parameters.len() {
                declarations.push(overload);
            } else if count > parameters.len() {
                declarations.truncate(1);
                break;
            }
        }
        let mut all: Vec<Added> = Vec::new();
        let mut optional: Vec<Added> = Vec::new();
        let (mut taken, mut unnamed) = (0, 0);
        let mut symbols = Vec::new();
        for (i, &argument) in arguments.iter().enumerate() {
            let named = match self.kind(argument) {
                k::PROPERTY_ACCESS_EXPRESSION => self.name(argument),
                k::ELEMENT_ACCESS_EXPRESSION => self.child(argument, F::ArgumentExpression),
                _ => argument,
            };
            let t = self.get_type_of_node(argument);
            let t = self.get_base_type_of_literal_type(t);
            let t = self.get_widened_type(t);
            if let Some(&parameter) = parameters.get(taken) {
                let declared = self.get_type_of_node(parameter);
                if self.is_type_assignable_to(t, declared) {
                    taken += 1;
                    continue;
                }
            }
            let argument_name = if self.kind(named) == k::IDENTIFIER {
                self.text_u16(named).to_vec()
            } else {
                unnamed += 1;
                units(&format!("p{}", unnamed - 1))
            };
            let type_text = self.collecting_imports(&mut symbols, |c| c.type_to_node_string_in(t, implementation));
            all.push(Added { position: i, name: argument_name.clone(), type_text: type_text.clone(), optional: false });
            let required_here = declarations.iter().any(|&declaration| {
                self.elements(declaration, F::Parameters).get(taken).is_some_and(|&p| self.child(p, F::QuestionToken).is_none())
            });
            if required_here {
                continue;
            }
            optional.push(Added { position: i, name: argument_name, type_text, optional: true });
        }
        for (added, fix_name, message) in [
            (all, "addMissingParam", [d::Add_missing_parameter_to_0, d::Add_missing_parameters_to_0]),
            (optional, "addOptionalParam", [d::Add_optional_parameter_to_0, d::Add_optional_parameters_to_0]),
        ] {
            if added.is_empty() {
                continue;
            }
            let mut tracker = Tracker::default();
            // The declarations may be in another file than the call.
            let mut elsewhere;
            let fixes = if implementation.file == fixes.file {
                &mut *fixes
            } else {
                elsewhere = self.reaching(fixes, implementation.file);
                &mut elsewhere
            };
            self.write_imports(fixes, &mut tracker, &symbols);
            for &declaration in &declarations {
                self.add_parameters(fixes, &mut tracker, declaration, &added);
            }
            let message = message[usize::from(added.len() > 1)];
            self.fix_if_changed(fixes, tracker, fix_name, description(message, &[&name]), out);
        }
    }

    /// Writes a declaration's parameters anew with the added ones among them.
    fn add_parameters(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, declaration: Node, added: &[Added]) {
        let existing = self.elements(declaration, F::Parameters);
        // Each parameter's text, and whether it has a `?`.
        let mut parameters: Vec<(Vec<u16>, bool)> = existing
            .iter()
            .map(|&p| (self.node_text(p), self.child(p, F::QuestionToken).is_some()))
            .collect();
        for new in added {
            let position = new.position.min(parameters.len());
            let optional = position > 0 && parameters[position - 1].1 || new.optional;
            let mut text = new.name.clone();
            if optional {
                text.push(u16::from(b'?'));
            }
            text.extend(units(": "));
            text.extend(self.formatted_type(fixes, &new.type_text, self.fix_start(declaration)));
            parameters.insert(position, (text, optional));
        }
        let parameters: Vec<Vec<u16>> = parameters.into_iter().map(|p| p.0).collect();
        let joined = parameters.join(&units(", ")[..]);
        match (existing.first(), existing.last()) {
            (Some(&first), Some(&last)) => {
                let from = self.pos(first);
                let to = self.adjusted_end(last, false);
                tracker.changes.push((fixes.file, from, to, joined));
            }
            _ => {
                // Between the parentheses, or where the `(` is missing.
                let name = self.name(declaration);
                let type_parameters = self.elements(declaration, F::TypeParameters);
                let mut at = match type_parameters.last() {
                    Some(&last) => self.end(last),
                    None if name.is_some() => self.end(name),
                    None => self.fix_start(declaration),
                };
                let text = fixes.text;
                let next = |from: u32| chars::skip_trivia(text, from as usize);
                if !type_parameters.is_empty() {
                    if text.get(next(at)) == Some(&u16::from(b'>')) {
                        at = next(at) as u32 + 1;
                    }
                } else if text.get(next(at)) == Some(&u16::from(b'<')) {
                    at = next(at) as u32 + 1;
                    if text.get(next(at)) == Some(&u16::from(b'>')) {
                        at = next(at) as u32 + 1;
                    }
                }
                if name.is_none() && type_parameters.is_empty() {
                    let Some(open) = text[at as usize..].iter().position(|&c| c == u16::from(b'(')) else { return };
                    at += open as u32 + 1;
                } else if text.get(next(at)) == Some(&u16::from(b'(')) {
                    at = next(at) as u32 + 1;
                }
                // One edit per parameter.
                for (i, parameter) in parameters.into_iter().enumerate() {
                    let text = if i == 0 { parameter } else { [units(", "), parameter].concat() };
                    tracker.changes.push((fixes.file, at, at, text));
                }
            }
        }
    }

    pub(crate) fn fix_annotate_from_jsdoc(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let mut declaration = if token.written { self.parent(token.node) } else { token.node };
        if declaration.is_some() && self.kind(declaration) == k::PARAMETER {
            declaration = self.parent(declaration);
        }
        if declaration.is_none() {
            return;
        }
        let function = u::is_function_like_kind(self.kind(declaration));
        if !(function || matches!(self.kind(declaration), k::VARIABLE_DECLARATION | k::PROPERTY_SIGNATURE | k::PROPERTY_DECLARATION)) {
            return;
        }
        let mut tracker = Tracker::default();
        let parameters = if function { self.elements(declaration, F::Parameters) } else { Vec::new() };
        let returned = if function { self.jsdoc_return_annotation(declaration) } else { Node::NONE };
        if function && (returned.is_some() || parameters.iter().any(|&p| self.jsdoc_annotation(p).is_some())) {
            if self.elements(declaration, F::TypeParameters).is_empty() {
                let names = self.template_names(declaration);
                if !names.is_empty() {
                    let name = self.name(declaration);
                    let from = if name.is_some() { self.end(name) } else { self.fix_start(declaration) };
                    if let Some(open) = fixes.text[from as usize..].iter().position(|&c| c == u16::from(b'(')) {
                        let at = from + open as u32;
                        let list = [units("<"), names.join(&units(", ")[..]), units(">")].concat();
                        tracker.changes.push((fixes.file, at, at, list));
                    }
                }
            }
            let parens = self.kind(declaration) == k::ARROW_FUNCTION && !parameters.is_empty() && !self.has_parentheses(fixes, parameters[0]);
            if parens {
                let at = self.fix_start(parameters[0]);
                tracker.changes.push((fixes.file, at, at, units("(")));
            }
            for &parameter in &parameters {
                if self.child(parameter, F::Type).is_some() {
                    continue;
                }
                let annotation = self.jsdoc_annotation(parameter);
                if annotation.is_some() {
                    self.insert_annotation(fixes, &mut tracker, parameter, annotation);
                }
            }
            if parens {
                let at = self.end(parameters[parameters.len() - 1]);
                tracker.changes.push((fixes.file, at, at, units(")")));
            }
            if self.child(declaration, F::Type).is_none() && returned.is_some() {
                self.insert_annotation(fixes, &mut tracker, declaration, returned);
            }
        } else {
            let annotation = self.jsdoc_annotation(declaration);
            if annotation.is_none() || self.child(declaration, F::Type).is_some() {
                return;
            }
            self.insert_annotation(fixes, &mut tracker, declaration, annotation);
        }
        self.fix_if_changed(fixes, tracker, "annotateWithTypeFromJSDoc", description(d::Annotate_with_type_from_JSDoc, &[]), out);
    }

    fn insert_annotation(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, declaration: Node, annotation: Node) {
        let Some(text) = self.transformed_type(annotation) else { return };
        let Some(at) = self.annotation_position(fixes, declaration) else { return };
        let text = self.formatted_type(fixes, &text, at);
        tracker.changes.push((fixes.file, at, at, [units(": "), text].concat()));
    }

    /// `getJSDocType`
    fn jsdoc_annotation(&self, node: Node) -> Node {
        let tag = u::js_doc_type_tag(self.tree(node), node.id);
        if tag != 0 {
            let written = self.tag_type_node(self.at(node, tag));
            if written.is_some() {
                return written;
            }
        }
        if self.kind(node) == k::PARAMETER {
            for tag in u::js_doc_parameter_tags(self.tree(node), node.id) {
                let written = self.tag_type_node(self.at(node, tag));
                if written.is_some() {
                    return written;
                }
            }
        }
        Node::NONE
    }

    fn jsdoc_return_annotation(&self, node: Node) -> Node {
        let tags = u::js_doc_tags(self.tree(node), node.id);
        tags.into_iter()
            .map(|t| self.at(node, t))
            .find(|&t| self.kind(t) == k::JS_DOC_RETURN_TAG)
            .map_or(Node::NONE, |t| self.tag_type_node(t))
    }

    /// The names of a declaration's `@template` tags.
    fn template_names(&self, node: Node) -> Vec<Vec<u16>> {
        let tags = u::js_doc_tags(self.tree(node), node.id);
        tags.into_iter()
            .map(|t| self.at(node, t))
            .filter(|&t| self.kind(t) == k::JS_DOC_TEMPLATE_TAG)
            .flat_map(|t| self.elements(t, F::TypeParameters))
            .map(|p| self.text_u16(self.name(p)).to_vec())
            .collect()
    }

    /// `transformJSDocType`, printed.
    fn transformed_type(&mut self, node: Node) -> Option<Vec<u16>> {
        let inner = |c: &Self| c.child(node, F::Type);
        Some(match self.kind(node) {
            k::JS_DOC_ALL_TYPE | k::JS_DOC_UNKNOWN_TYPE => units("any"),
            k::JS_DOC_OPTIONAL_TYPE => [self.operand(inner(self))?, units(" | undefined")].concat(),
            k::JS_DOC_NON_NULLABLE_TYPE => self.transformed_type(inner(self))?,
            k::JS_DOC_NULLABLE_TYPE => [self.operand(inner(self))?, units(" | null")].concat(),
            k::JS_DOC_VARIADIC_TYPE => [self.element(inner(self))?, units("[]")].concat(),
            k::JS_DOC_FUNCTION_TYPE => {
                let parameters = self.elements(node, F::Parameters);
                let mut printed = Vec::new();
                for (i, &parameter) in parameters.iter().enumerate() {
                    let written = self.child(parameter, F::Type);
                    let rest = written.is_some() && self.kind(written) == k::JS_DOC_VARIADIC_TYPE && i + 1 == parameters.len();
                    let name = self.name(parameter);
                    let mut text = if rest { units("...") } else { Vec::new() };
                    text.extend(if name.is_some() {
                        self.node_text(name)
                    } else {
                        units(&if rest { "rest".to_string() } else { format!("arg{i}") })
                    });
                    if written.is_some() {
                        text.extend(units(": "));
                        text.extend(self.transformed_type(written)?);
                    }
                    printed.push(text);
                }
                let returned = self.child(node, F::Type);
                let returned = if returned.is_some() { self.transformed_type(returned)? } else { units("any") };
                [units("("), printed.join(&units(", ")[..]), units(") => "), returned].concat()
            }
            k::TYPE_REFERENCE => {
                let type_name = self.child(node, F::TypeName);
                let arguments = self.elements(node, F::TypeArguments);
                if self.kind(type_name) != k::IDENTIFIER {
                    return Some(self.node_text(node));
                }
                let written = String::from_utf16_lossy(self.text_u16(type_name));
                if written == "Object" && arguments.len() == 2 && matches!(self.kind(arguments[0]), k::STRING_KEYWORD | k::NUMBER_KEYWORD) {
                    let number = self.kind(arguments[0]) == k::NUMBER_KEYWORD;
                    let value = self.node_text(arguments[1]);
                    let index = if number { "n: number" } else { "s: string" };
                    return Some([units("{ ["), units(index), units("]: "), value, units("; }")].concat());
                }
                let name = match written.as_str() {
                    "String" => "string",
                    "Boolean" => "boolean",
                    "Object" => "object",
                    "Number" => "number",
                    "array" => "Array",
                    "date" => "Date",
                    "promise" => "Promise",
                    other => other,
                };
                let mut out = units(name);
                let mut printed = Vec::new();
                for argument in arguments {
                    printed.push(self.transformed_type(argument)?);
                }
                if printed.is_empty() && matches!(name, "Array" | "Promise") {
                    printed.push(units("any"));
                }
                if !printed.is_empty() {
                    out.push(u16::from(b'<'));
                    out.extend(printed.join(&units(", ")[..]));
                    out.push(u16::from(b'>'));
                }
                out
            }
            k::UNION_TYPE => {
                let mut printed = Vec::new();
                for t in self.elements(node, F::Types) {
                    printed.push(self.operand(t)?);
                }
                printed.join(&units(" | ")[..])
            }
            k::ARRAY_TYPE => [self.element(self.child(node, F::ElementType))?, units("[]")].concat(),
            k::PARENTHESIZED_TYPE => [units("("), self.transformed_type(inner(self))?, units(")")].concat(),
            k::TYPE_LITERAL => {
                let mut out = units("{");
                for member in self.elements(node, F::Members) {
                    let written = self.child(member, F::Type);
                    let mut text = if self.kind(member) == k::PROPERTY_SIGNATURE && written.is_some() {
                        let mut text = self.node_text(self.name(member));
                        if self.child(member, F::QuestionToken).is_some() {
                            text.push(u16::from(b'?'));
                        }
                        text.extend(units(": "));
                        text.extend(self.transformed_type(written)?);
                        text
                    } else {
                        self.node_text(member)
                    };
                    while text.last().is_some_and(|&c| c == u16::from(b';') || c == u16::from(b',')) {
                        text.pop();
                    }
                    out.push(u16::from(b' '));
                    out.extend(text);
                    out.push(u16::from(b';'));
                }
                out.extend(units(" }"));
                out
            }
            k::TUPLE_TYPE => {
                let mut printed = Vec::new();
                for t in self.elements(node, F::Elements) {
                    printed.push(self.transformed_type(t)?);
                }
                [units("["), printed.join(&units(", ")[..]), units("]")].concat()
            }
            k::JS_DOC_TYPE_LITERAL => {
                let mut out = units("{");
                for property in self.elements(node, F::JsDocPropertyTags) {
                    let expression = self.child(property, F::TypeExpression);
                    let written = if expression.is_some() { self.child(expression, F::Type) } else { Node::NONE };
                    let mut name = self.name(property);
                    if name.is_some() && self.kind(name) == k::QUALIFIED_NAME {
                        name = self.child(name, F::Right);
                    }
                    out.push(u16::from(b' '));
                    out.extend(self.node_text(name));
                    let optional = self.tree(property).node(property.id).bits & bits::BRACKETED != 0
                        || written.is_some() && self.kind(written) == k::JS_DOC_OPTIONAL_TYPE;
                    if optional {
                        out.push(u16::from(b'?'));
                    }
                    out.extend(units(": "));
                    out.extend(if written.is_some() { self.transformed_type(written)? } else { units("any") });
                    out.push(u16::from(b';'));
                }
                out.extend(units(" }"));
                out
            }
            _ => self.node_text(node),
        })
    }

    /// A member of a union, in parentheses where it binds less tightly.
    fn operand(&mut self, node: Node) -> Option<Vec<u16>> {
        let text = self.transformed_type(node)?;
        Some(if matches!(self.kind(node), k::FUNCTION_TYPE | k::JS_DOC_FUNCTION_TYPE | k::CONSTRUCTOR_TYPE | k::CONDITIONAL_TYPE) {
            [units("("), text, units(")")].concat()
        } else {
            text
        })
    }

    /// The element of an array type, in parentheses where it binds less tightly.
    fn element(&mut self, node: Node) -> Option<Vec<u16>> {
        let text = self.transformed_type(node)?;
        Some(if matches!(
            self.kind(node),
            k::FUNCTION_TYPE
                | k::JS_DOC_FUNCTION_TYPE
                | k::CONSTRUCTOR_TYPE
                | k::CONDITIONAL_TYPE
                | k::UNION_TYPE
                | k::INTERSECTION_TYPE
                | k::JS_DOC_OPTIONAL_TYPE
                | k::JS_DOC_NULLABLE_TYPE
        ) {
            [units("("), text, units(")")].concat()
        } else {
            text
        })
    }
}
