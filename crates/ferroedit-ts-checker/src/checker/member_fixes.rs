//! TypeScript's `fixMissingMember` family (`services/codefixes/fixAddMissingMember`): a property,
//! method, index signature or enum member a type lacks, a function no one declared, and the
//! properties an object literal is missing. Missing JSX attributes, functions typed by their
//! context and function-valued properties are not ported.

use ferroedit_ts_services::cst::Cst;
use ferroedit_ts_services::formatting::indentation_at;
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::*;
use super::Checker;
use crate::generated::flags::{modifier_flags as mf, object_flags as of, symbol_flags as sf, type_flags as tf};

const NO_TRUNCATION: u32 = 1;

/// Stands for an empty name while a printed node is formatted: the compiler formats the node it
/// made, where an empty name is still a name.
pub(crate) const MISSING_NAME: &str = "missing_name__";

/// What a new node's text parses inside.
#[derive(Clone, Copy)]
pub(crate) enum Wrapper {
    Class,
    Interface,
    Object,
    Statements,
    Type,
    Attributes,
}

/// A line of a new declaration, and how deep it is inside it.
pub(crate) type Line = (i64, Vec<u16>);

fn join(parts: &[&[u16]]) -> Vec<u16> {
    parts.concat()
}

fn is_line_break(c: u16) -> bool {
    ferroedit_ts_syntax::chars::is_line_break(i32::from(c))
}

fn line_start(text: &[u16], mut at: usize) -> usize {
    at = at.min(text.len());
    while at > 0 && !is_line_break(text[at - 1]) {
        at -= 1;
    }
    at
}

impl<'p> Checker<'p> {
    pub(crate) fn fix_missing_member(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let node = token.node;
        if node.is_none() {
            return;
        }
        let parent = if token.written { self.parent(node) } else { node };
        let token_kind = if token.written { self.kind(node) } else { token.kind };

        // An object literal lacking properties.
        if code == d::Argument_of_type_0_is_not_assignable_to_parameter_of_type_1.code {
            self.fix_missing_argument_properties(fixes, token_kind, parent, out);
            return;
        }
        let satisfies_or_return = !parent.is_none() && matches!(self.kind(parent), k::SATISFIES_EXPRESSION | k::RETURN_STATEMENT);
        if token_kind == k::OPEN_BRACE_TOKEN || satisfies_or_return {
            let inner = if satisfies_or_return { self.expression(parent) } else { Node::NONE };
            let expression = if inner.is_some() { inner } else { parent };
            if expression.is_some() && self.kind(expression) == k::OBJECT_LITERAL_EXPRESSION {
                let target = if self.kind(parent) == k::SATISFIES_EXPRESSION {
                    let annotation = self.child(parent, F::Type);
                    self.get_type_from_type_node(annotation)
                } else {
                    match self.get_contextual_type(expression, 0) {
                        Some(t) => t,
                        None => self.get_type_of_node(expression),
                    }
                };
                let source = self.get_type_of_node(parent);
                let returned = matches!(self.kind(self.parent(expression)), k::RETURN_STATEMENT | k::YIELD_EXPRESSION);
                self.add_properties(fixes, expression, source, target, returned.then_some(0), out);
                return;
            }
        }
        if !token.written || !matches!(token_kind, k::IDENTIFIER | k::PRIVATE_IDENTIFIER) {
            return;
        }
        if token_kind == k::IDENTIFIER {
            let initializer = self.initializer(parent);
            if initializer.is_some() && self.kind(initializer) == k::OBJECT_LITERAL_EXPRESSION {
                let target = match self.get_contextual_type(node, 0) {
                    Some(t) => t,
                    None => self.get_type_of_node(node),
                };
                let source = self.get_type_of_node(initializer);
                self.add_properties(fixes, initializer, source, target, None, out);
                return;
            }
        }
        let name = self.text_u16(node).to_vec();
        if token_kind == k::IDENTIFIER {
            if matches!(self.kind(parent), k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT) {
                self.add_jsx_attributes(fixes, parent, out);
                return;
            }
            if let Some(t) = self.get_contextual_type(node, 0) {
                let t = self.get_non_nullable_type(t);
                if self.object_flags(t) & of::ANONYMOUS != 0 {
                    if let Some(&signature) = self.get_signatures_of_type(t, false).first() {
                        self.add_function_of_type(fixes, signature, &name, out);
                        return;
                    }
                }
            }
            if self.kind(parent) == k::CALL_EXPRESSION && self.expression(parent) == node {
                let scope = self.source_file_node(fixes.file);
                self.add_function(fixes, parent, &name, false, scope, out);
                return;
            }
        }
        if self.kind(parent) != k::PROPERTY_ACCESS_EXPRESSION {
            return;
        }
        let left = self.expression(parent);
        let left_type = self.get_type_of_node(left);
        let left_type = self.skip_constraint(left_type);
        let symbol = self.ty(left_type).symbol;
        if symbol == 0 {
            return;
        }
        let declarations = self.symbol(symbol).declarations.clone();
        if declarations.is_empty() {
            return;
        }
        let grandparent = self.parent(parent);
        if token_kind == k::IDENTIFIER && self.kind(grandparent) == k::CALL_EXPRESSION {
            // A function goes into the namespace, or into the module a namespace import names.
            let common_js = self.program.files[fixes.file as usize].bound.common_js_module_indicator != 0;
            let module = declarations.iter().copied().find(|&n| self.kind(n) == k::MODULE_DECLARATION);
            let scope = module.filter(|&m| !self.is_from_library(m)).or_else(|| {
                let file = declarations.iter().copied().find(|&n| self.kind(n) == k::SOURCE_FILE);
                file.filter(|&f| !common_js && !self.is_from_library(f))
            });
            if let Some(scope) = scope {
                let mut elsewhere;
                let fixes = if scope.file == fixes.file {
                    fixes
                } else {
                    elsewhere = self.reaching(fixes, scope.file);
                    &mut elsewhere
                };
                self.add_function(fixes, grandparent, &name, true, scope, out);
                return;
            }
            // A CommonJS file's missing method is offered nothing further.
            if common_js {
                return;
            }
        }
        let class = declarations.iter().copied().find(|&n| matches!(self.kind(n), k::CLASS_DECLARATION | k::CLASS_EXPRESSION));
        if class.is_none() && token_kind == k::PRIVATE_IDENTIFIER {
            return;
        }
        let declaration = class.or_else(|| {
            declarations.iter().copied().find(|&n| matches!(self.kind(n), k::INTERFACE_DECLARATION | k::TYPE_LITERAL))
        });
        if let Some(declaration) = declaration.filter(|&d| !self.is_from_library(d)) {
            // The member goes into the file that declares its holder.
            let mut elsewhere;
            let fixes = if declaration.file == fixes.file {
                fixes
            } else {
                elsewhere = self.reaching(fixes, declaration.file);
                &mut elsewhere
            };
            let literal = self.kind(declaration) == k::TYPE_LITERAL;
            let target = match &self.ty(left_type).data {
                TypeData::Object(object) if object.target != 0 => object.target,
                _ => left_type,
            };
            let make_static = !literal && target != self.get_declared_type_of_symbol(symbol);
            if make_static && (token_kind == k::PRIVATE_IDENTIFIER || self.kind(declaration) == k::INTERFACE_DECLARATION) {
                return;
            }
            let private = !literal && name.first() == Some(&u16::from(b'_'));
            let call = (self.kind(grandparent) == k::CALL_EXPRESSION).then_some(grandparent);
            if let Some(call) = call {
                if token_kind != k::PRIVATE_IDENTIFIER || !self.is_in_js_file(declaration) {
                    self.add_methods(fixes, declaration, call, &name, make_static, private, out);
                }
            }
            if self.is_in_js_file(declaration) {
                self.add_member_in_js(fixes, declaration, &name, token_kind == k::PRIVATE_IDENTIFIER, make_static, out);
            } else {
                self.add_member_declarations(fixes, declaration, node, &name, make_static, private, out);
            }
            return;
        }
        let enumeration = declarations.iter().copied().find(|&n| self.kind(n) == k::ENUM_DECLARATION);
        if let Some(enumeration) = enumeration {
            if self.flags(left_type) & tf::ENUM_LIKE == 0 && token_kind == k::IDENTIFIER && !self.is_from_library(enumeration) {
                let mut elsewhere;
                let fixes = if enumeration.file == fixes.file {
                    fixes
                } else {
                    elsewhere = self.reaching(fixes, enumeration.file);
                    &mut elsewhere
                };
                self.add_enum_member(fixes, enumeration, &name, out);
            }
        }
    }

    /// `isSourceFileFromLibrary`: a fix writes nothing there.
    pub(crate) fn is_from_library(&self, n: Node) -> bool {
        let source = &self.program.files[n.file as usize];
        source.is_default_lib || source.file_name.contains("/node_modules/")
    }

    /// What a fix for this error works with when it writes into `file`.
    pub(crate) fn reaching(&self, fixes: &Fixes<'p>, file: u32) -> Fixes<'p> {
        let mut there = self.fix_context(file, &fixes.options);
        there.origin = fixes.origin;
        there
    }

    fn skip_constraint(&mut self, t: TypeId) -> TypeId {
        if self.flags(t) & tf::TYPE_PARAMETER != 0 {
            self.get_constraint_of_type_parameter(t).unwrap_or(t)
        } else {
            t
        }
    }

    fn fix_missing_argument_properties(&mut self, fixes: &mut Fixes<'p>, token_kind: u16, parent: Node, out: &mut Vec<CodeFix>) {
        if token_kind != k::OPEN_BRACE_TOKEN || self.kind(parent) != k::OBJECT_LITERAL_EXPRESSION {
            return;
        }
        let call = self.parent(parent);
        if self.kind(call) != k::CALL_EXPRESSION {
            return;
        }
        let Some(index) = self.elements(call, F::Arguments).iter().position(|&a| a == parent) else { return };
        let signature = self.get_resolved_signature(call);
        if self.signatures[signature as usize].declaration.is_none() {
            return;
        }
        let Some(&parameter) = self.signatures[signature as usize].parameters.get(index) else { return };
        let declaration = self.symbol(parameter).value_declaration;
        if declaration.is_none() || self.kind(declaration) != k::PARAMETER || self.kind(self.name(declaration)) != k::IDENTIFIER {
            return;
        }
        let target = self.get_type_at_position(signature, index);
        let source = self.get_type_of_node(parent);
        self.add_properties(fixes, parent, source, target, None, out);
    }

    /// `addObjectLiteralProperties`
    fn add_properties(&mut self, fixes: &mut Fixes<'p>, literal: Node, source: TypeId, target: TypeId, indentation: Option<i64>, out: &mut Vec<CodeFix>) {
        let target = self.get_non_nullable_type(target);
        let properties = self.get_unmatched_properties(source, target, false, false);
        if properties.is_empty() {
            return;
        }
        let mut entries: Vec<Vec<Line>> = self.elements(literal, F::Properties).into_iter().map(|p| vec![(0, self.node_text(p))]).collect();
        for property in properties {
            let t = self.get_type_of_symbol(property);
            let value = self.value_from_type(fixes, t, literal);
            let name = self.symbol_name(property);
            let name = self.new_property_name(fixes, &name);
            entries.push(property_lines(&name, value));
        }
        let start = self.fix_start(literal);
        let end = self.end(literal);
        let base = indentation.unwrap_or_else(|| self.column_of_line(fixes, start));
        let mut lines: Vec<Line> = vec![(0, units("{"))];
        let count = entries.len();
        for (i, mut entry) in entries.into_iter().enumerate() {
            if i + 1 < count {
                entry.last_mut().expect("a line").1.push(u16::from(b','));
            }
            lines.extend(entry.into_iter().map(|(level, text)| (level + 1, text)));
        }
        lines.push((0, units("}")));
        let text = self.inserted(fixes, Wrapper::Object, &[], &lines, base, &[], line_start(fixes.text, start as usize) == start as usize);
        let mut tracker = Tracker::default();
        tracker.changes.push((fixes.file, start, end, text));
        self.fix_if_changed(fixes, tracker, "fixMissingProperties", description(d::Add_missing_properties, &[]), out);
    }

    /// `addJsxAttributes`, for the attributes `getUnmatchedAttributes` finds missing.
    fn add_jsx_attributes(&mut self, fixes: &mut Fixes<'p>, element: Node, out: &mut Vec<CodeFix>) {
        let attributes = self.child(element, F::Attributes);
        let Some(wanted) = self.get_contextual_type(attributes, 0) else { return };
        let written = self.elements(attributes, F::Properties);
        let mut seen: Vec<Vec<u16>> = Vec::new();
        for &attribute in &written {
            if self.kind(attribute) == k::JSX_ATTRIBUTE {
                seen.push(self.node_text(self.name(attribute)));
            } else {
                let t = self.get_type_of_node(self.expression(attribute));
                for property in self.get_properties_of_type(t).to_vec() {
                    seen.push(self.symbol_name(property));
                }
            }
        }
        let mut missing = Vec::new();
        for property in self.get_properties_of_type(wanted).to_vec() {
            let name = self.symbol_name(property);
            // Attribute names may hold dashes.
            let plain: Vec<u16> = name.iter().enumerate().filter(|&(i, &c)| i == 0 || c != u16::from(b'-')).map(|(_, &c)| c).collect();
            if ferroedit_ts_syntax::chars::is_identifier_text(&plain, self.program.options.emit_script_target())
                && self.symbol(property).flags & sf::OPTIONAL == 0
                && self.get_check_flags(property) & 48 == 0
                && !seen.contains(&name)
            {
                missing.push((property, name));
            }
        }
        if missing.is_empty() {
            return;
        }
        let mut added: Vec<Vec<Line>> = Vec::new();
        for (property, name) in missing {
            let t = self.get_type_of_symbol(property);
            let mut value = self.value_from_type(fixes, t, element);
            value[0].1 = [name, units("={"), std::mem::take(&mut value[0].1)].concat();
            value.last_mut().expect("a line").1.push(u16::from(b'}'));
            added.push(value);
        }
        // What was written stays on its own lines; a spread stays after what is added.
        let mut originals: Vec<Vec<Line>> = Vec::new();
        let mut previous_end = None;
        for &attribute in &written {
            let start = self.fix_start(attribute) as usize;
            let same_line = previous_end.is_some_and(|end: usize| !fixes.text[end.min(start)..start].contains(&10));
            let text = self.node_text(attribute);
            match originals.last_mut() {
                Some(last) if same_line => {
                    let line = &mut last.last_mut().expect("a line").1;
                    line.push(u16::from(b' '));
                    line.extend(text);
                }
                _ => originals.push(vec![(0, text)]),
            }
            previous_end = Some(self.end(attribute) as usize);
        }
        let spread = written.iter().any(|&a| self.kind(a) == k::JSX_SPREAD_ATTRIBUTE);
        let mut lines: Vec<Line> = Vec::new();
        let join_to = |lines: &mut Vec<Line>, item: Vec<Line>| {
            let mut rest = item.into_iter();
            if let Some(last) = lines.last_mut() {
                let (_, text) = rest.next().expect("a line");
                last.1.push(u16::from(b' '));
                last.1.extend(text);
            }
            lines.extend(rest);
        };
        if spread {
            for item in added {
                join_to(&mut lines, item);
            }
            for (i, item) in originals.into_iter().enumerate() {
                if i == 0 {
                    join_to(&mut lines, item);
                } else {
                    lines.extend(item);
                }
            }
        } else {
            lines.extend(originals.into_iter().flatten());
            for item in added {
                join_to(&mut lines, item);
            }
        }
        let empty = self.pos(attributes) == self.end(attributes);
        let from = if empty { self.pos(attributes) } else { self.adjusted_start(attributes, 4) };
        let to = self.adjusted_end(attributes, false);
        let keep = line_start(fixes.text, from as usize) == from as usize;
        let options = fixes.options.clone();
        let base = {
            let mut cst = ferroedit_ts_services::cst::Cst::new(&mut fixes.tree, fixes.text);
            ferroedit_ts_services::formatting::indentation_at(&mut cst, from as usize, keep, &options)
        };
        let prefix = if empty { units(" ") } else { Vec::new() };
        let text = self.inserted(fixes, Wrapper::Attributes, &prefix, &lines, base, &[], keep);
        let text = space_after_blocks(&text);
        let mut tracker = Tracker::default();
        tracker.changes.push((fixes.file, from, to, text));
        self.fix_if_changed(fixes, tracker, "fixMissingAttributes", description(d::Add_missing_attributes, &[]), out);
    }

    fn new_property_name(&self, fixes: &Fixes, name: &[u16]) -> Vec<u16> {
        let identifier = ferroedit_ts_syntax::chars::is_identifier_text(name, self.program.options.emit_script_target());
        if identifier {
            name.to_vec()
        } else {
            self.string_literal(fixes, name)
        }
    }

    /// A new string literal with the file's quotes.
    pub(crate) fn string_literal(&self, fixes: &Fixes, value: &[u16]) -> Vec<u16> {
        // The quotes are those of the file the error is in, also for a fix that writes elsewhere.
        let quote = self.file_quote(fixes.origin);
        let mut out = vec![quote];
        for &c in value {
            match c {
                c if c == quote || c == u16::from(b'\\') => out.extend([u16::from(b'\\'), c]),
                10 => out.extend(units("\\n")),
                13 => out.extend(units("\\r")),
                9 => out.extend(units("\\t")),
                c => out.push(c),
            }
        }
        out.push(quote);
        out
    }

    /// `tryGetValueFromType`, as the lines the printer writes.
    fn value_from_type(&mut self, fixes: &Fixes, t: TypeId, context: Node) -> Vec<Line> {
        let line = |text: Vec<u16>| vec![(0, text)];
        let flags = self.flags(t);
        if flags & tf::ANY_OR_UNKNOWN != 0 {
            return line(units("undefined"));
        }
        if flags & (tf::STRING | tf::TEMPLATE_LITERAL) != 0 {
            return line(self.string_literal(fixes, &[]));
        }
        if flags & tf::NUMBER != 0 {
            return line(units("0"));
        }
        if flags & tf::BIG_INT != 0 {
            return line(units("0n"));
        }
        if flags & tf::BOOLEAN != 0 {
            return line(units("false"));
        }
        if flags & tf::ENUM_LIKE != 0 {
            let symbol = self.ty(t).symbol;
            let member = self.table_of_exports(symbol).first().copied().unwrap_or(symbol);
            let parent = self.symbol(symbol).parent;
            let enumeration = if parent != 0 && self.symbol(parent).flags & sf::REGULAR_ENUM != 0 { parent } else { symbol };
            let mut out = self.symbol_name(enumeration);
            out.push(u16::from(b'.'));
            out.extend(self.symbol_name(member));
            return line(out);
        }
        if flags & (tf::NUMBER_LITERAL | tf::BIG_INT_LITERAL | tf::BOOLEAN_LITERAL) != 0 {
            return line(self.type_to_string(t));
        }
        if flags & tf::STRING_LITERAL != 0 {
            let printed = self.type_to_string(t);
            let value = printed.get(1..printed.len().saturating_sub(1)).unwrap_or_default().to_vec();
            return line(self.string_literal(fixes, &value));
        }
        if flags & tf::NULL != 0 {
            return line(units("null"));
        }
        if flags & tf::UNION != 0 {
            return match self.types_of(t).first().copied() {
                Some(first) => self.value_from_type(fixes, first, context),
                None => line(units("undefined")),
            };
        }
        if self.is_array_like_type(t) {
            return line(units("[]"));
        }
        let symbol = self.ty(t).symbol;
        let object_flags = self.object_flags(t);
        let literal = flags & tf::OBJECT != 0
            && (object_flags & of::OBJECT_LITERAL != 0
                || symbol != 0 && {
                    let declarations = &self.symbol(symbol).declarations;
                    declarations.len() == 1 && self.kind(declarations[0]) == k::TYPE_LITERAL
                });
        if literal {
            let properties = self.get_properties_of_type(t).to_vec();
            if properties.is_empty() {
                return line(units("{}"));
            }
            let mut lines = vec![(0, units("{"))];
            let count = properties.len();
            for (i, property) in properties.into_iter().enumerate() {
                let type_ = self.get_type_of_symbol(property);
                let value = self.value_from_type(fixes, type_, context);
                let name = self.symbol_name(property);
                let name = self.new_property_name(fixes, &name);
                let mut entry = property_lines(&name, value);
                if i + 1 < count {
                    entry.last_mut().expect("a line").1.push(u16::from(b','));
                }
                lines.extend(entry.into_iter().map(|(level, text)| (level + 1, text)));
            }
            lines.push((0, units("}")));
            return lines;
        }
        if object_flags & of::ANONYMOUS != 0 {
            let function = symbol != 0
                && self.symbol(symbol).declarations.iter().any(|&n| matches!(self.kind(n), k::FUNCTION_TYPE | k::METHOD_SIGNATURE | k::METHOD_DECLARATION));
            let signature = self.get_signatures_of_type(t, false).first().copied();
            let Some(signature) = signature.filter(|_| function) else { return line(units("undefined")) };
            let head = [units("function"), self.signature_header(signature, context), units(" {")].concat();
            let message = self.string_literal(fixes, &units("Function not implemented."));
            let body = [units("throw new Error("), message, units(");")].concat();
            return vec![(0, head), (1, body), (0, units("}"))];
        }
        if object_flags & of::CLASS != 0 {
            let class = self.symbol(symbol).declarations.iter().copied().find(|&n| matches!(self.kind(n), k::CLASS_DECLARATION | k::CLASS_EXPRESSION));
            let Some(class) = class else { return line(units("undefined")) };
            if self.has_modifier(class, mf::ABSTRACT) {
                return line(units("undefined"));
            }
            let constructor = self.first_constructor_with_body(class);
            if constructor.is_some() && !self.elements(constructor, F::Parameters).is_empty() {
                return line(units("undefined"));
            }
            return line(join(&[&units("new "), &self.symbol_name(symbol)]));
        }
        line(units("undefined"))
    }

    fn table_of_exports(&mut self, symbol: SymbolId) -> Vec<SymbolId> {
        let exports = self.symbol(symbol).exports;
        if exports == 0 {
            return Vec::new();
        }
        self.tables[exports as usize].entries.values().copied().collect()
    }

    fn first_constructor_with_body(&self, class: Node) -> Node {
        self.elements(class, F::Members)
            .into_iter()
            .find(|&m| self.kind(m) == k::CONSTRUCTOR && self.child(m, F::Body).is_some())
            .unwrap_or(Node::NONE)
    }

    /// `createDummyParameters` and the types of a call's arguments: the text of the type
    /// parameters and of the parameters.
    fn signature_of_call(&mut self, call: Node, context: Node, javascript: bool) -> (Vec<u16>, Vec<u16>) {
        let arguments = self.elements(call, F::Arguments);
        let mut types = Vec::new();
        // Type parameters by name, with their constraint.
        let mut type_parameters: Vec<(Vec<u16>, Option<Vec<u16>>, Option<TypeId>)> = Vec::new();
        if !javascript {
            for (i, &argument) in arguments.iter().enumerate() {
                let instance = self.get_type_of_node(argument);
                let composite = self.flags(instance) & (tf::UNION | tf::INTERSECTION) != 0
                    && self.types_of(instance).iter().any(|&t| self.flags(t) & tf::TYPE_PARAMETER != 0);
                if composite {
                    let name = type_parameter_name(i);
                    types.push(name.clone());
                    type_parameters.push((name, None, None));
                    continue;
                }
                let widened = self.get_base_type_of_literal_type(instance);
                types.push(self.type_to_node_string_in(widened, context));
                if self.flags(instance) & tf::TYPE_PARAMETER != 0 {
                    let symbol = self.ty(instance).symbol;
                    let name = self.symbol_name(symbol);
                    let constraint = self.get_constraint_of_type_parameter(instance);
                    let constraint = constraint
                        .filter(|&c| self.object_flags(c) & of::ANONYMOUS == 0)
                        .map(|c| self.type_to_node_string_in(c, context));
                    if !type_parameters.iter().any(|p| p.0 == name) {
                        type_parameters.push((name, constraint, Some(instance)));
                    }
                }
            }
            let type_arguments = self.elements(call, F::TypeArguments);
            if !type_arguments.is_empty() {
                let mut new = 0;
                for argument in type_arguments {
                    let t = self.get_type_of_node(argument);
                    if !type_parameters.iter().any(|p| p.2 == Some(t)) {
                        new += 1;
                    }
                }
                let target = type_parameters.len() + new;
                let mut i = 0;
                while type_parameters.len() < target {
                    let name = type_parameter_name(i);
                    if !type_parameters.iter().any(|p| p.0 == name) {
                        type_parameters.push((name, None, None));
                    }
                    i += 1;
                }
            }
        }
        let mut counts: Vec<(Vec<u16>, u32)> = Vec::new();
        let mut parameters = Vec::new();
        for (i, &argument) in arguments.iter().enumerate() {
            let name = match self.kind(argument) {
                k::IDENTIFIER => self.text_u16(argument).to_vec(),
                k::PROPERTY_ACCESS_EXPRESSION if self.kind(self.name(argument)) == k::IDENTIFIER => self.text_u16(self.name(argument)).to_vec(),
                _ => units(&format!("arg{i}")),
            };
            let count = match counts.iter_mut().find(|c| c.0 == name) {
                Some(entry) => {
                    entry.1 += 1;
                    entry.1 - 1
                }
                None => {
                    counts.push((name.clone(), 1));
                    0
                }
            };
            let mut parameter = name;
            if count > 0 {
                parameter.extend(units(&count.to_string()));
            }
            if !javascript {
                parameter.extend(units(": "));
                parameter.extend(types.get(i).cloned().unwrap_or_else(|| units("unknown")));
            }
            parameters.push(parameter);
        }
        let type_parameters = if type_parameters.is_empty() {
            Vec::new()
        } else {
            let list: Vec<Vec<u16>> = type_parameters
                .into_iter()
                .map(|(name, constraint, _)| match constraint {
                    Some(c) => join(&[&name, &units(" extends "), &c]),
                    None => name,
                })
                .collect();
            join(&[&units("<"), &list.join(&units(", ")[..]), &units(">")])
        };
        (type_parameters, parameters.join(&units(", ")[..]))
    }

    /// The header of a method or function a call asks for, without the body.
    fn header_of_call(&mut self, call: Node, context: Node, name: &[u16]) -> (Vec<u16>, Option<Vec<u16>>) {
        let javascript = self.is_in_js_file(context);
        let contextual = if javascript { None } else { self.get_contextual_type(call, 0) };
        let (type_parameters, parameters) = self.signature_of_call(call, context, javascript);
        // The return type is left as written, `import()` and all.
        let collected = self.auto_imports.take();
        let returned = contextual.map(|t| self.type_to_node_in(t, context, 0));
        self.auto_imports = collected;
        let asterisk = if self.kind(self.parent(call)) == k::YIELD_EXPRESSION { units("*") } else { Vec::new() };
        (join(&[&asterisk, name, &type_parameters, &units("("), &parameters, &units(")")]), returned)
    }

    pub(crate) fn stub(&self, fixes: &Fixes, header: Vec<u16>, message: &str) -> Vec<Line> {
        let message = self.string_literal(fixes, &units(message));
        vec![
            (0, join(&[&header, &units(" {")])),
            (1, join(&[&units("throw new Error("), &message, &units(");")])),
            (0, units("}")),
        ]
    }

    fn add_function(&mut self, fixes: &mut Fixes<'p>, call: Node, name: &[u16], export: bool, scope: Node, out: &mut Vec<CodeFix>) {
        let mut symbols = Vec::new();
        let (header, returned) = self.collecting_imports(&mut symbols, |c| c.header_of_call(call, scope, name));
        let asterisk = header.first() == Some(&u16::from(b'*'));
        let header = if asterisk { join(&[&units("function* "), &header[1..]]) } else { join(&[&units("function "), &header]) };
        let header = if export { join(&[&units("export "), &header]) } else { header };
        let header = match returned {
            Some(t) => join(&[&header, &units(": "), &t]),
            None => header,
        };
        let lines = self.stub(fixes, header, "Function not implemented.");
        let mut tracker = Tracker::default();
        self.insert_at_end_of_scope(fixes, &mut tracker, scope, &lines);
        self.write_imports(fixes, &mut tracker, &symbols);
        self.fix_if_changed(fixes, tracker, "fixMissingFunctionDeclaration", description(d::Add_missing_function_declaration_0, &[name]), out);
    }

    /// A function a place expects by its type.
    fn add_function_of_type(&mut self, fixes: &mut Fixes<'p>, signature: SignatureId, name: &[u16], out: &mut Vec<CodeFix>) {
        let parameters = self.signatures[signature as usize].parameters.clone();
        let type_parameters = self.signatures[signature as usize].type_parameters.clone();
        let scope = self.source_file_node(fixes.file);
        let saved = self.auto_imports.replace(Vec::new());
        let mut printed = Vec::new();
        for &parameter in parameters.iter() {
            let declaration = self.symbol(parameter).value_declaration;
            let declared = declaration.is_some() && self.kind(declaration) == k::PARAMETER;
            let rest = declared && self.child(declaration, F::DotDotDotToken).is_some();
            let optional = declared && (self.child(declaration, F::QuestionToken).is_some() || self.child(declaration, F::Initializer).is_some());
            let t = self.get_type_of_parameter(parameter);
            let t = self.type_to_node_string_in(t, scope);
            let mut text = if rest { units("...") } else { Vec::new() };
            text.extend(self.symbol_name(parameter));
            if optional {
                text.push(u16::from(b'?'));
            }
            text.extend(units(": "));
            text.extend(t);
            printed.push(text);
        }
        let mut generics = Vec::new();
        for &t in type_parameters.iter().flat_map(|list| list.iter()) {
            let symbol = self.ty(t).symbol;
            let mut text = self.symbol_name(symbol);
            if let Some(constraint) = self.get_constraint_of_type_parameter(t) {
                text.extend(units(" extends "));
                text.extend(self.type_to_node_string_in(constraint, scope));
            }
            generics.push(text);
        }
        let generics = if generics.is_empty() { Vec::new() } else { join(&[&units("<"), &generics.join(&units(", ")[..]), &units(">")]) };
        let returned = self.get_return_type_of_signature(signature);
        let returned = self.type_to_node_string_in(returned, scope);
        let header = join(&[&units("function "), name, &generics, &units("("), &printed.join(&units(", ")[..]), &units("): "), &returned]);
        let symbols = std::mem::replace(&mut self.auto_imports, saved).unwrap_or_default();
        let lines = self.stub(fixes, header, "Function not implemented.");
        let mut tracker = Tracker::default();
        self.insert_at_end_of_scope(fixes, &mut tracker, scope, &lines);
        self.write_imports(fixes, &mut tracker, &symbols);
        self.fix_if_changed(fixes, tracker, "fixMissingFunctionDeclaration", description(d::Add_missing_function_declaration_0, &[name]), out);
    }

    fn add_methods(&mut self, fixes: &mut Fixes<'p>, declaration: Node, call: Node, name: &[u16], make_static: bool, private: bool, out: &mut Vec<CodeFix>) {
        let class = matches!(self.kind(declaration), k::CLASS_DECLARATION | k::CLASS_EXPRESSION);
        let mut variants = Vec::new();
        if private {
            variants.push(("private ", d::Declare_private_method_0));
        }
        variants.push(if make_static { ("static ", d::Declare_static_method_0) } else { ("", d::Declare_method_0) });
        for (modifier, message) in variants {
            let mut symbols = Vec::new();
            let (header, returned) = self.collecting_imports(&mut symbols, |c| c.header_of_call(call, declaration, name));
            let mut header = join(&[&units(modifier), &header]);
            let lines = if class {
                if let Some(t) = returned {
                    header = join(&[&header, &units(": "), &t]);
                }
                self.stub(fixes, header, "Method not implemented.")
            } else {
                let returned = returned.unwrap_or_else(|| units("unknown"));
                vec![(0, join(&[&header, &units(": "), &returned, &units(";")]))]
            };
            let mut tracker = Tracker::default();
            // After the method the call is in, when it is one of the class's own.
            let mut containing = self.parent(call);
            while containing.is_some() && !matches!(self.kind(containing), k::METHOD_DECLARATION | k::CONSTRUCTOR) {
                containing = self.parent(containing);
            }
            if containing.is_some() && self.parent(containing) == declaration {
                self.insert_after_member(fixes, &mut tracker, containing, &lines);
            } else {
                self.insert_member_at_start(fixes, &mut tracker, declaration, &lines);
            }
            self.write_imports(fixes, &mut tracker, &symbols);
            self.fix_if_changed(fixes, tracker, "fixMissingMember", description(message, &[name]), out);
        }
    }

    /// `getTypeNode`
    fn type_of_new_member(&mut self, declaration: Node, token: Node) -> Vec<u16> {
        let access = self.parent(token);
        let grandparent = self.parent(access);
        if self.kind(grandparent) == k::BINARY_EXPRESSION {
            let left = self.child(grandparent, F::Left);
            let other = if access == left { self.child(grandparent, F::Right) } else { left };
            let t = self.get_type_of_node(other);
            let t = self.get_base_type_of_literal_type(t);
            let t = self.get_widened_type(t);
            self.type_to_node_string_in(t, declaration)
        } else {
            match self.get_contextual_type(access, 0) {
                Some(t) => self.type_to_node_string_in(t, declaration),
                None => units("any"),
            }
        }
    }

    fn add_member_declarations(&mut self, fixes: &mut Fixes<'p>, declaration: Node, token: Node, name: &[u16], make_static: bool, private: bool, out: &mut Vec<CodeFix>) {
        let class = matches!(self.kind(declaration), k::CLASS_DECLARATION | k::CLASS_EXPRESSION);
        let type_node = self.type_of_new_member(declaration, token);
        let hash = self.kind(token) == k::PRIVATE_IDENTIFIER;
        let mut variants = Vec::new();
        if private && !make_static && !hash {
            variants.push(("private ", d::Declare_private_property_0));
        }
        variants.push(if make_static { ("static ", d::Declare_static_property_0) } else { ("", d::Declare_property_0) });
        for (modifier, message) in variants {
            let modifier = if !class { "" } else if make_static && private { "private static " } else { modifier };
            let line = join(&[&units(modifier), name, &units(": "), &type_node, &units(";")]);
            let mut tracker = Tracker::default();
            let members = self.elements(declaration, F::Members);
            let last_property = members.iter().copied().take_while(|&m| self.kind(m) == k::PROPERTY_DECLARATION).last();
            match last_property {
                Some(last) => self.insert_after_member(fixes, &mut tracker, last, &[(0, line)]),
                None => self.insert_member_at_start(fixes, &mut tracker, declaration, &[(0, line)]),
            }
            self.fix_if_changed(fixes, tracker, "fixMissingMember", description(message, &[name]), out);
        }
        if !make_static && !hash {
            let line = join(&[&units("[x: string]: "), &type_node, &units(";")]);
            let mut tracker = Tracker::default();
            self.insert_member_at_start(fixes, &mut tracker, declaration, &[(0, line)]);
            self.fix_if_changed(fixes, tracker, "fixMissingMember", description(d::Add_index_signature_for_property_0, &[name]), out);
        }
    }

    fn add_member_in_js(&mut self, fixes: &mut Fixes<'p>, declaration: Node, name: &[u16], hash: bool, make_static: bool, out: &mut Vec<CodeFix>) {
        if matches!(self.kind(declaration), k::INTERFACE_DECLARATION | k::TYPE_LITERAL) {
            return;
        }
        let mut tracker = Tracker::default();
        let message = if make_static {
            if self.kind(declaration) == k::CLASS_EXPRESSION {
                return;
            }
            let class_name = self.name(declaration);
            if class_name.is_none() {
                return;
            }
            let line = join(&[self.text_u16(class_name), &units("."), name, &units(" = undefined;")]);
            self.insert_after_member(fixes, &mut tracker, declaration, &[(0, line)]);
            d::Initialize_static_property_0
        } else if hash {
            let line = join(&[name, &units(";")]);
            let members = self.elements(declaration, F::Members);
            match members.iter().copied().take_while(|&m| self.kind(m) == k::PROPERTY_DECLARATION).last() {
                Some(last) => self.insert_after_member(fixes, &mut tracker, last, &[(0, line)]),
                None => self.insert_member_at_start(fixes, &mut tracker, declaration, &[(0, line)]),
            }
            d::Declare_a_private_field_named_0
        } else {
            let constructor = self.first_constructor_with_body(declaration);
            if constructor.is_none() {
                return;
            }
            let body = self.child(constructor, F::Body);
            let line = join(&[&units("this."), name, &units(" = undefined;")]);
            let statements = self.elements(body, F::Statements);
            let (from, to) = (self.fix_start(body) as usize, self.end(body) as usize);
            let multiline = fixes.text[from..to].iter().any(|&c| is_line_break(c));
            match statements.last() {
                Some(&last) if multiline => {
                    // `needSemicolonBetween` two statements.
                    let end = self.end(last);
                    let statement = !matches!(self.kind(last), k::BLOCK | k::FUNCTION_DECLARATION | k::CLASS_DECLARATION)
                        && (k::VARIABLE_STATEMENT..=k::DEBUGGER_STATEMENT).contains(&self.kind(last));
                    if statement && fixes.text[end as usize - 1] != u16::from(b';') && self.probably_uses_semicolons(fixes.file) {
                        tracker.changes.push((fixes.file, end, end, units(";")));
                    }
                    self.insert_after_member(fixes, &mut tracker, last, &[(0, line)])
                }
                _ => self.replace_block(fixes, &mut tracker, body, &[], &[line]),
            }
            d::Initialize_property_0_in_the_constructor
        };
        self.fix_if_changed(fixes, tracker, "fixMissingMember", description(message, &[name]), out);
    }

    fn add_enum_member(&mut self, fixes: &mut Fixes<'p>, enumeration: Node, name: &[u16], out: &mut Vec<CodeFix>) {
        let members = self.elements(enumeration, F::Members);
        let strings = members.iter().any(|&m| {
            let t = self.get_type_of_node(m);
            self.flags(t) & tf::STRING_LIKE != 0
        });
        let mut member = name.to_vec();
        if strings {
            // Printed from a new literal, which always takes double quotes; the name needs no
            // escaping.
            member = join(&[name, &units(" = \""), name, &units("\"")]);
        }
        let mut tracker = Tracker::default();
        match members.last() {
            None => self.insert_member_at_start(fixes, &mut tracker, enumeration, &[(0, member)]),
            Some(&last) => {
                let start = self.fix_start(last) as usize;
                let end = self.end(last);
                let count = members.len();
                let mut multiline = count > 1 && line_start(fixes.text, self.fix_start(members[count - 2]) as usize) != line_start(fixes.text, start);
                let list_from = self.pos(members[0]) as usize;
                if fixes.text[list_from..end as usize].iter().any(|&c| is_line_break(c)) {
                    multiline = true;
                }
                if multiline {
                    let file = fixes.file;
                    // The comma goes on the last member even where one already follows it: the
                    // new member then takes the old comma as its trailing one.
                    tracker.changes.push((file, end, end, units(",")));
                    let mut at = ferroedit_ts_syntax::chars::skip_trivia_ex(fixes.text, end as usize, true, false, false);
                    while at != end as usize && at > 0 && is_line_break(fixes.text[at - 1]) {
                        at -= 1;
                    }
                    let columns = self.column_of_line(fixes, start as u32);
                    let mut added = vec![10];
                    added.extend(indentation_text(columns, &fixes.options));
                    added.extend(self.formatted_member(fixes, end, &member));
                    tracker.changes.push((file, at as u32, at as u32, added));
                } else {
                    let member = self.formatted_member(fixes, end, &member);
                    tracker.changes.push((fixes.file, end, end, join(&[&units(", "), &member])));
                }
            }
        }
        self.fix_if_changed(fixes, tracker, "fixMissingMember", description(d::Add_missing_enum_member_0, &[name]), out);
    }

    /// A printed type as the formatter leaves it.
    pub(crate) fn formatted_type(&self, fixes: &Fixes, text: &[u16], at: u32) -> Vec<u16> {
        // A type on several lines is indented from the line it is written on.
        let base = if text.contains(&10) {
            let mut tree = fixes.tree.clone();
            let at_line_start = line_start(fixes.text, at as usize) == at as usize;
            let column = indentation_at(&mut Cst::new(&mut tree, fixes.text), at as usize, at_line_start, &fixes.options);
            column
        } else {
            0
        };
        let formatted = self.inserted(fixes, Wrapper::Type, &[], &[(0, text.to_vec())], base, &[], false);
        formatted.strip_suffix(&[u16::from(b';')]).map(<[u16]>::to_vec).unwrap_or(formatted)
    }

    /// A list member as the formatter leaves it after the one ending at `after`.
    fn formatted_member(&mut self, fixes: &Fixes, after: u32, member: &[u16]) -> Vec<u16> {
        let text = join(&[&units(", "), member]);
        let formatted = self.formatted(fixes.file, after, after, &text, &fixes.options);
        let written = formatted.iter().position(|&c| c != u16::from(b',') && c != 32).unwrap_or(0);
        formatted[written..].to_vec()
    }

    // The change tracker's insertions.

    /// The column of the first thing written on the line of `at`.
    pub(crate) fn column_of_line(&self, fixes: &Fixes, at: u32) -> i64 {
        let mut column = 0;
        let tab = fixes.options.tab_size.max(1);
        for &c in &fixes.text[line_start(fixes.text, at as usize)..] {
            match c {
                9 => column += tab - column % tab,
                32 => column += 1,
                _ => break,
            }
        }
        column
    }

    /// The lines of a new node as the change tracker writes them: formatted by itself, as the
    /// file would be, and indented from `base`, between `prefix` and `suffix`.
    pub(crate) fn printed(&self, fixes: &Fixes, prefix: &[u16], lines: &[Line], base: i64, suffix: &[u16], keep_indentation: bool) -> Vec<u16> {
        self.inserted(fixes, Wrapper::Statements, prefix, lines, base, suffix, keep_indentation)
    }

    pub(crate) fn inserted(&self, fixes: &Fixes, wrapper: Wrapper, prefix: &[u16], lines: &[Line], base: i64, suffix: &[u16], keep_indentation: bool) -> Vec<u16> {
        let mut settings = fixes.options.clone();
        if !self.probably_uses_semicolons(fixes.file) {
            settings.semicolons = Some(false);
        }
        let (open, close) = match wrapper {
            Wrapper::Class => (units("class C {\n"), units("\n}")),
            Wrapper::Interface => (units("interface I {\n"), units("\n}")),
            Wrapper::Object => (units("x = "), Vec::new()),
            Wrapper::Statements => (Vec::new(), Vec::new()),
            Wrapper::Type => (units("type T = "), units(";")),
            Wrapper::Attributes => (units("x = <A "), units(" />")),
        };
        let mut body = Vec::new();
        let mut levels = Vec::new();
        for (i, (level, line)) in lines.iter().enumerate() {
            if i > 0 {
                body.push(10);
            }
            body.extend(std::iter::repeat_n(32u16, *level as usize * 4));
            body.extend_from_slice(line);
            // A line of source text kept inside the node may break.
            levels.extend(std::iter::repeat_n(*level, 1 + line.iter().filter(|&&c| c == 10).count()));
        }
        let source = join(&[&open, &body, &close]);
        let mut tree = ferroedit_ts_syntax::parser::parse_source_file(
            if matches!(wrapper, Wrapper::Attributes) { "new.tsx" } else { "new.ts" },
            &source,
            ferroedit_ts_syntax::parser::ParseOptions {
                language_version: self.program.options.emit_script_target(),
                script_kind: 0,
                module_detection: ferroedit_ts_syntax::parser::ModuleDetection::Auto { react_jsx: false },
            },
        );
        let edits = ferroedit_ts_services::formatting::format_document(&mut tree, &source, &settings);
        let (from, to) = (open.len(), open.len() + body.len());
        let mut formatted = body.clone();
        for edit in edits.iter().rev() {
            if edit.start >= from && edit.start + edit.length <= to && edit.start - from + edit.length <= formatted.len() {
                formatted.splice(edit.start - from..edit.start - from + edit.length, edit.new_text.iter().copied());
            }
        }
        // The stand-ins for names that are missing come out again.
        let missing = units(MISSING_NAME);
        while let Some(at) = formatted.windows(missing.len()).position(|w| w == missing) {
            formatted.drain(at..at + missing.len());
        }
        let mut out = prefix.to_vec();
        for (j, line) in formatted.split(|&c| c == 10).enumerate() {
            if j > 0 {
                out.push(10);
            }
            let written = line.iter().position(|&c| c != 9 && c != 32).unwrap_or(line.len());
            if (j > 0 || keep_indentation) && written < line.len() {
                if matches!(wrapper, Wrapper::Type) {
                    // `formatNodeGivenIndentation`: the formatter's own, from `base`.
                    let tab = settings.tab_size.max(1);
                    let own = line[..written].iter().fold(0, |column, &c| if c == 9 { column + tab - column % tab } else { column + 1 });
                    out.extend(indentation_text(base + own, &settings));
                } else {
                    let level = levels.get(j).copied().unwrap_or(0);
                    out.extend(indentation_text(base + level * settings.indent_size, &settings));
                }
            }
            out.extend_from_slice(&line[written..]);
        }
        if !out.ends_with(suffix) {
            out.extend_from_slice(suffix);
        }
        out
    }

    pub(crate) fn wrapper_of(&self, container: Node) -> Wrapper {
        match self.kind(container) {
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION => Wrapper::Class,
            k::INTERFACE_DECLARATION | k::TYPE_LITERAL => Wrapper::Interface,
            _ => Wrapper::Statements,
        }
    }

    /// The end of the `{` of a class, interface, enum or type literal.
    fn open_brace_end(&self, fixes: &mut Fixes, n: Node) -> Option<u32> {
        let close = self.end(n).checked_sub(1)?;
        let mut cst = ferroedit_ts_services::cst::Cst::new(&mut fixes.tree, fixes.text);
        // Without its closing brace, a node ends on the opening one.
        let last = cst.preceding_token(close as usize + 1, None, false)?;
        let token = if cst.kind(last) == k::OPEN_BRACE_TOKEN { last } else { cst.preceding_token(close as usize, None, false)? };
        let members_end = self.elements(n, F::Members).last().map(|&m| self.end(m));
        match members_end {
            Some(_) => {
                let first = self.elements(n, F::Members)[0];
                Some(self.pos(first))
            }
            None => (cst.kind(token) == k::OPEN_BRACE_TOKEN).then(|| cst.end(token) as u32),
        }
    }

    /// `insertMemberAtStart` and `finishClassesWithNodesInsertedAtStart`.
    fn insert_member_at_start(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, n: Node, lines: &[Line]) {
        self.insert_at_start(fixes, tracker, n, &[lines]);
    }

    pub(crate) fn insert_at_start(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, n: Node, inserted: &[&[Line]]) {
        let Some(open) = self.open_brace_end(fixes, n) else { return };
        let members = self.elements(n, F::Members);
        let mut guessed: Option<i64> = None;
        let mut previous = self.fix_start(n);
        for &member in &members {
            let start = self.fix_start(member);
            if line_start(fixes.text, previous as usize) == line_start(fixes.text, start as usize) {
                guessed = None;
                break;
            }
            let column = self.column_of_line(fixes, start);
            if guessed.is_some_and(|g| g != column) {
                guessed = None;
                break;
            }
            guessed = Some(column);
            previous = start;
        }
        let start = self.fix_start(n);
        let base = guessed.unwrap_or_else(|| self.column_of_line(fixes, start) + fixes.options.indent_size);
        let interface = self.kind(n) == k::INTERFACE_DECLARATION;
        let mut texts = Vec::new();
        for lines in inserted {
            let suffix = if interface && members.is_empty() && lines.last().is_some_and(|l| l.1.last() != Some(&u16::from(b';'))) {
                units(";")
            } else {
                Vec::new()
            };
            texts.push(self.inserted(fixes, self.wrapper_of(n), &units("\n"), lines, base, &suffix, true));
        }
        let close = self.end(n) - 1;
        let single_line = line_start(fixes.text, open as usize) == line_start(fixes.text, close as usize);
        // Braces the parser did not find are left alone.
        let closed = fixes.text.get(close as usize) == Some(&u16::from(b'}'));
        let single_line = single_line && closed;
        if members.is_empty() && single_line && open != close {
            tracker.changes.push((fixes.file, open, close, Vec::new()));
        }
        for text in texts {
            tracker.changes.push((fixes.file, open, open, text));
        }
        if single_line {
            tracker.changes.push((fixes.file, close, close, vec![10]));
        }
    }

    /// `insertNodeAfter` for a class element or a statement.
    pub(crate) fn insert_after_member(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, after: Node, lines: &[Line]) {
        let at = self.adjusted_end(after, false);
        let block = matches!(self.kind(after), k::CLASS_DECLARATION | k::MODULE_DECLARATION);
        let statement = !matches!(
            self.kind(after),
            k::PROPERTY_DECLARATION | k::METHOD_DECLARATION | k::CONSTRUCTOR | k::GET_ACCESSOR | k::SET_ACCESSOR
        );
        let prefix = if statement && self.end(after) as usize == fixes.text.len() {
            if block { units("\n\n") } else { units("\n") }
        } else if block {
            units("\n")
        } else {
            Vec::new()
        };
        // `SmartIndenter` counts from the class, interface or block around the node, one step in
        // unless it all sits on one line; a file's own statements keep their neighbour's.
        let holder = self.parent(after);
        let member = !statement || matches!(self.kind(holder), k::INTERFACE_DECLARATION | k::BLOCK | k::MODULE_BLOCK);
        let base = if member {
            let start = self.fix_start(holder);
            let one_line = line_start(fixes.text, start as usize) == line_start(fixes.text, at as usize);
            self.column_of_line(fixes, start) + if one_line { 0 } else { fixes.options.indent_size }
        } else {
            self.column_of_line(fixes, self.fix_start(after))
        };
        let keep = !prefix.is_empty() || line_start(fixes.text, at as usize) == at as usize;
        let wrapper = self.wrapper_of(self.parent(after));
        let text = self.inserted(fixes, wrapper, &prefix, lines, base, &units("\n"), keep);
        tracker.changes.push((fixes.file, at, at, text));
    }

    /// `insertNodeAtEndOfScope`
    pub(crate) fn insert_at_end_of_scope(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, scope: Node, lines: &[Line]) {
        // The last token: the end of the file, or the closing brace of a namespace.
        let (full, token_start) = if self.kind(scope) == k::SOURCE_FILE {
            let end_token = self.child(scope, F::EndOfFileToken);
            let full = if end_token.is_some() { self.pos(end_token) as usize } else { fixes.text.len() };
            (full, ferroedit_ts_syntax::chars::skip_trivia(fixes.text, full))
        } else {
            let body = self.child(scope, F::Body);
            if body.is_none() || self.kind(body) != k::MODULE_BLOCK {
                return;
            }
            let brace = self.end(body) as usize - 1;
            let statements = self.elements(body, F::Statements);
            let full = match statements.last() {
                Some(&s) => self.end(s) as usize,
                None => self.fix_start(body) as usize + 1,
            };
            (full, brace)
        };
        let text = fixes.text;
        let at = if full == token_start || line_start(text, full) == line_start(text, token_start) {
            token_start
        } else {
            // The start of the line after the one the token's trivia starts on.
            let mut next = full;
            while next < text.len() && !is_line_break(text[next]) {
                next += 1;
            }
            if text.get(next) == Some(&13) {
                next += 1;
            }
            if text.get(next) == Some(&10) {
                next += 1;
            }
            let from = if full > 0 { next } else { full };
            let mut skipped = from;
            while skipped < text.len() && matches!(text[skipped], 9 | 11 | 12 | 32) {
                skipped += 1;
            }
            line_start(text, skipped)
        };
        let prefix = if text.get(full).is_some_and(|&c| is_line_break(c)) { units("\n") } else { units("\n\n") };
        let keep = line_start(text, at) == at;
        // An unclosed block around the end of the file indents what goes there.
        let base = {
            let options = fixes.options.clone();
            let mut cst = ferroedit_ts_services::cst::Cst::new(&mut fixes.tree, fixes.text);
            ferroedit_ts_services::formatting::indentation_at(&mut cst, at, prefix.len() == 1 || keep, &options)
        };
        let at = at as u32;
        let inserted = self.inserted(fixes, Wrapper::Statements, &prefix, lines, base, &units("\n"), keep);
        tracker.changes.push((fixes.file, at, at, inserted));
    }

    /// `insertNodeBefore` for a statement.
    pub(crate) fn insert_before_statement(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, before: Node, line: Vec<u16>) {
        let at = self.adjusted_start(before, 4);
        let base = self.column_of_line(fixes, self.fix_start(before));
        let keep = line_start(fixes.text, at as usize) == at as usize;
        let text = self.inserted(fixes, Wrapper::Statements, &[], &[(0, line)], base, &units("\n"), keep);
        tracker.changes.push((fixes.file, at, at, text));
    }

    /// Writes a block anew with statements before and after its own, one to a line.
    pub(crate) fn replace_block(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, block: Node, before: &[Vec<u16>], after: &[Vec<u16>]) {
        let (from, to) = (self.fix_start(block), self.end(block));
        let base = self.column_of_line(fixes, from);
        let mut lines: Vec<Line> = vec![(0, units("{"))];
        lines.extend(before.iter().map(|s| (1, s.clone())));
        // The statements keep the line breaks between them, as the printer preserves them.
        let mut previous_end = None;
        for statement in self.elements(block, F::Statements) {
            let mut text = self.node_text(statement);
            let terminated = matches!(
                self.kind(statement),
                k::VARIABLE_STATEMENT
                    | k::EXPRESSION_STATEMENT
                    | k::RETURN_STATEMENT
                    | k::THROW_STATEMENT
                    | k::BREAK_STATEMENT
                    | k::CONTINUE_STATEMENT
                    | k::DEBUGGER_STATEMENT
                    | k::DO_STATEMENT
            );
            if terminated && text.last() != Some(&u16::from(b';')) {
                text.push(u16::from(b';'));
            }
            let start = self.fix_start(statement) as usize;
            let breaks = previous_end.map(|end: usize| fixes.text[end.min(start)..start].iter().filter(|&&c| c == 10).count());
            match (breaks, lines.last_mut()) {
                (Some(0), Some(last)) => {
                    last.1.push(u16::from(b' '));
                    last.1.extend(text);
                }
                (breaks, _) => {
                    lines.extend((1..breaks.unwrap_or(1)).map(|_| (1, Vec::new())));
                    lines.push((1, text));
                }
            }
            previous_end = Some(self.end(statement) as usize);
        }
        lines.extend(after.iter().map(|s| (1, s.clone())));
        lines.push((0, units("}")));
        let text = self.inserted(fixes, Wrapper::Statements, &[], &lines, base, &[], false);
        tracker.changes.push((fixes.file, from, to, text));
    }

    /// `probablyUsesSemicolons`
    pub(crate) fn probably_uses_semicolons(&self, file: u32) -> bool {
        let source = &self.program.files[file as usize];
        let text = &source.text;
        let (mut with, mut without) = (0u32, 0u32);
        let line = |at: usize| text[..at.min(text.len())].iter().filter(|&&c| c == 10).count();
        let mut stack = vec![self.source_file_node(file)];
        while let Some(n) = stack.pop() {
            let kind = self.kind(n);
            let end = self.end(n) as usize;
            let semicolon = end > 0 && text.get(end - 1) == Some(&u16::from(b';'));
            match kind {
                k::VARIABLE_STATEMENT
                | k::EXPRESSION_STATEMENT
                | k::DO_STATEMENT
                | k::CONTINUE_STATEMENT
                | k::BREAK_STATEMENT
                | k::RETURN_STATEMENT
                | k::THROW_STATEMENT
                | k::DEBUGGER_STATEMENT
                | k::PROPERTY_DECLARATION
                | k::TYPE_ALIAS_DECLARATION
                | k::IMPORT_DECLARATION
                | k::IMPORT_EQUALS_DECLARATION
                | k::EXPORT_DECLARATION
                | k::NAMESPACE_EXPORT_DECLARATION
                | k::EXPORT_ASSIGNMENT => {
                    if semicolon {
                        with += 1;
                    } else {
                        without += 1;
                    }
                }
                k::CALL_SIGNATURE | k::CONSTRUCT_SIGNATURE | k::INDEX_SIGNATURE | k::PROPERTY_SIGNATURE | k::METHOD_SIGNATURE => {
                    if semicolon {
                        with += 1;
                    } else if end > 0 && text.get(end - 1) != Some(&u16::from(b',')) {
                        let next = ferroedit_ts_syntax::chars::skip_trivia(text, end);
                        if line(end - 1) != line(next) {
                            without += 1;
                        }
                    }
                }
                _ => {}
            }
            if with + without >= 5 {
                break;
            }
            let mut children = self.children(n);
            children.reverse();
            stack.extend(children);
        }
        if with == 0 && without <= 1 {
            return true;
        }
        without == 0 || f64::from(with) / f64::from(without) > 0.2
    }
}

fn type_parameter_name(index: usize) -> Vec<u16> {
    if index <= 6 {
        vec![u16::from(b'T') + index as u16]
    } else {
        units(&format!("T{index}"))
    }
}

/// `getIndentationString`
pub(crate) fn indentation_text(columns: i64, settings: &ferroedit_ts_services::formatting::Settings) -> Vec<u16> {
    let (tabs, spaces) = if settings.convert_tabs_to_spaces || settings.tab_size <= 0 {
        (0, columns)
    } else {
        (columns / settings.tab_size, columns % settings.tab_size)
    };
    let mut out = vec![9u16; tabs.max(0) as usize];
    out.extend(std::iter::repeat_n(32u16, spaces.max(0) as usize));
    out
}

/// `name: value`, the value's first line after the name.
fn property_lines(name: &[u16], mut value: Vec<Line>) -> Vec<Line> {
    value[0].1 = [name, &units(": "), &value[0].1].concat();
    value
}

/// TypeScript puts a space between a function's closing brace and that of the JSX expression it
/// is in: it formats the node it made with the block's rule, not the expression's.
fn space_after_blocks(attributes: &[u16]) -> Vec<u16> {
    let source = join(&[&units("x = <A "), attributes, &units(" />")]);
    let tree = ferroedit_ts_syntax::parser::parse_source_file(
        "new.tsx",
        &source,
        ferroedit_ts_syntax::parser::ParseOptions {
            language_version: Default::default(),
            script_kind: 0,
            module_detection: ferroedit_ts_syntax::parser::ModuleDetection::Auto { react_jsx: false },
        },
    );
    let mut braces = Vec::new();
    let mut stack = vec![tree.root];
    while let Some(node) = stack.pop() {
        if tree.kind(node) == k::JSX_EXPRESSION {
            let expression = tree.child(node, F::Expression);
            let function = expression != 0 && matches!(tree.kind(expression), k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION);
            if function && tree.kind(tree.child(expression, F::Body)) == k::BLOCK {
                let end = tree.node(node).end as usize;
                if source[..end].ends_with(&units("}}")) {
                    braces.push(end - 1 - "x = <A ".len());
                }
            }
        }
        tree.for_each_child(node, &mut |child| {
            stack.push(child);
            false
        });
    }
    braces.sort_unstable();
    let mut out = attributes.to_vec();
    for at in braces.into_iter().rev() {
        out.insert(at, u16::from(b' '));
    }
    out
}
