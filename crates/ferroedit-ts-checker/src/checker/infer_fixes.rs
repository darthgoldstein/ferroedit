//! TypeScript's `inferFromUsage` quick fix (`services/codefixes/inferFromUsage`): a type for a
//! variable, property, parameter, accessor or `this` from how it is used. In JavaScript files it
//! writes JSDoc comments, but does not merge tags into a comment that is already there.

use ferroedit_ts_services::cst::Cst;
use ferroedit_ts_services::formatting::indentation_at;
use ferroedit_ts_syntax::ast::Atom;
use ferroedit_ts_syntax::diagnostic::Message;
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::jsdoc_fixes::DocTag;
use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::member_fixes::indentation_text;
use super::data::*;
use super::Checker;
use crate::generated::flags::{object_flags as of, signature_flags as sg, symbol_flags as sf, type_flags as tf, union_reduction};

/// What the uses of a name say about its type.
#[derive(Default, Clone)]
struct Usage {
    /// Merged from others, so that `calls` and `constructs` are there even when empty.
    combined: bool,
    is_number: bool,
    is_string: bool,
    is_number_or_string: bool,
    candidate_types: Vec<TypeId>,
    properties: Vec<(Atom, Usage)>,
    calls: Vec<Call>,
    constructs: Vec<Call>,
    number_index: Option<Box<Usage>>,
    string_index: Option<Box<Usage>>,
    candidate_this_types: Vec<TypeId>,
}

#[derive(Default, Clone)]
struct Call {
    argument_types: Vec<TypeId>,
    result: Usage,
}

struct Inference {
    parameter: Node,
    /// Whether a call leaves the parameter out, as only JavaScript allows.
    optional: bool,
    type_: TypeId,
}

/// The suggestion codes and the error each stands for.
const PAIRS: &[(Message, Message)] = &[
    (d::Variable_0_implicitly_has_type_1_in_some_locations_but_a_better_type_may_be_inferred_from_usage, d::Variable_0_implicitly_has_type_1_in_some_locations_where_its_type_cannot_be_determined),
    (d::Variable_0_implicitly_has_an_1_type_but_a_better_type_may_be_inferred_from_usage, d::Variable_0_implicitly_has_an_1_type),
    (d::Parameter_0_implicitly_has_an_1_type_but_a_better_type_may_be_inferred_from_usage, d::Parameter_0_implicitly_has_an_1_type),
    (d::Rest_parameter_0_implicitly_has_an_any_type_but_a_better_type_may_be_inferred_from_usage, d::Rest_parameter_0_implicitly_has_an_any_type),
    (d::Property_0_implicitly_has_type_any_but_a_better_type_for_its_get_accessor_may_be_inferred_from_usage, d::Property_0_implicitly_has_type_any_because_its_get_accessor_lacks_a_return_type_annotation),
    (d::_0_implicitly_has_an_1_return_type_but_a_better_type_may_be_inferred_from_usage, d::_0_which_lacks_return_type_annotation_implicitly_has_an_1_return_type),
    (d::Property_0_implicitly_has_type_any_but_a_better_type_for_its_set_accessor_may_be_inferred_from_usage, d::Property_0_implicitly_has_type_any_because_its_set_accessor_lacks_a_parameter_type_annotation),
    (d::Member_0_implicitly_has_an_1_type_but_a_better_type_may_be_inferred_from_usage, d::Member_0_implicitly_has_an_1_type),
];

/// Whether `code` is one the fix answers.
pub(crate) fn infers(code: u32) -> bool {
    code == d::this_implicitly_has_type_any_because_it_does_not_have_a_type_annotation.code
        || PAIRS.iter().any(|p| p.0.code == code || p.1.code == code)
}

fn add_candidate(list: &mut Vec<TypeId>, t: Option<TypeId>, checker: &Checker) {
    if let Some(t) = t {
        if checker.flags(t) & (tf::ANY | tf::NEVER) == 0 {
            list.push(t);
        }
    }
}

impl<'p> Checker<'p> {
    pub(crate) fn fix_infer_from_usage(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let kind = if token.written { self.kind(token.node) } else { token.kind };
        if !matches!(kind, k::IDENTIFIER | k::DOT_DOT_DOT_TOKEN | k::THIS_KEYWORD | k::PUBLIC_KEYWORD | k::PRIVATE_KEYWORD | k::PROTECTED_KEYWORD | k::READONLY_KEYWORD | k::OVERRIDE_KEYWORD) {
            return;
        }
        let node = token.node;
        let parent = if token.written { self.parent(node) } else { node };
        let error = PAIRS.iter().find(|p| p.0.code == code).map_or(code, |p| p.1.code);
        let mut tracker = Tracker::default();
        let mut declaration = Node::NONE;
        let message;
        if error == d::Member_0_implicitly_has_an_1_type.code || error == d::Variable_0_implicitly_has_type_1_in_some_locations_where_its_type_cannot_be_determined.code {
            if matches!(self.kind(parent), k::VARIABLE_DECLARATION | k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE) {
                self.annotate_variable(fixes, &mut tracker, parent);
                declaration = parent;
            } else if self.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION {
                // A property that only assignments declare gets an `@type` above the first one.
                let name = self.name(parent);
                let t = self.infer_single(name);
                if let Some(text) = self.jsdoc_type(parent, t) {
                    let statement = self.parent(self.parent(parent));
                    if statement.is_some() && self.kind(statement) == k::EXPRESSION_STATEMENT {
                        self.insert_jsdoc(fixes, &mut tracker, statement, vec![DocTag::typed(k::JS_DOC_TYPE_TAG, &text)]);
                        declaration = parent;
                    }
                }
            }
            message = d::Infer_type_of_0_from_usage;
        } else if error == d::Variable_0_implicitly_has_an_1_type.code {
            let symbol = if token.written { self.get_symbol_at_location(node) } else { 0 };
            if symbol != 0 {
                let value = self.symbol(symbol).value_declaration;
                if value.is_some() && self.kind(value) == k::VARIABLE_DECLARATION && value.file == fixes.file {
                    self.annotate_variable(fixes, &mut tracker, value);
                    declaration = value;
                }
            }
            message = d::Infer_type_of_0_from_usage;
        } else {
            let mut function = parent;
            while function.is_some() && !u::is_function_like_kind(self.kind(function)) {
                function = self.parent(function);
            }
            if function.is_none() {
                return;
            }
            let function_kind = self.kind(function);
            if error == d::Parameter_0_implicitly_has_an_1_type.code || error == d::Rest_parameter_0_implicitly_has_an_any_type.code {
                if error == d::Parameter_0_implicitly_has_an_1_type.code && function_kind == k::SET_ACCESSOR {
                    self.annotate_set_accessor(fixes, &mut tracker, function);
                    declaration = function;
                    message = d::Infer_type_of_0_from_usage;
                } else {
                    if self.kind(parent) != k::PARAMETER {
                        return;
                    }
                    self.annotate_parameters(fixes, &mut tracker, parent, function);
                    declaration = parent;
                    message = d::Infer_parameter_types_from_usage;
                }
            } else if error == d::Property_0_implicitly_has_type_any_because_its_get_accessor_lacks_a_return_type_annotation.code
                || error == d::_0_which_lacks_return_type_annotation_implicitly_has_an_1_return_type.code
            {
                let name = self.name(function);
                if function_kind == k::GET_ACCESSOR && self.kind(name) == k::IDENTIFIER {
                    let t = self.infer_single(name);
                    self.annotate(fixes, &mut tracker, function, t);
                    declaration = function;
                }
                message = d::Infer_type_of_0_from_usage;
            } else if error == d::Property_0_implicitly_has_type_any_because_its_set_accessor_lacks_a_parameter_type_annotation.code {
                if function_kind == k::SET_ACCESSOR {
                    self.annotate_set_accessor(fixes, &mut tracker, function);
                    declaration = function;
                }
                message = d::Infer_type_of_0_from_usage;
            } else {
                if matches!(function_kind, k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION) {
                    self.annotate_this(fixes, &mut tracker, function);
                    declaration = function;
                }
                message = d::Infer_this_type_of_0_from_usage;
            }
        }
        if declaration.is_none() {
            return;
        }
        // An unnamed function goes by the variable it is put in.
        let name = self.name_of_declaration(declaration);
        if name.is_none() {
            return;
        }
        let name = self.node_text(name);
        self.fix_if_changed(fixes, tracker, "inferFromUsage", description(message, &[&name]), out);
    }

    fn annotate_variable(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, declaration: Node) {
        let name = self.name(declaration);
        if self.kind(name) == k::IDENTIFIER {
            let t = self.infer_single(name);
            self.annotate(fixes, tracker, declaration, t);
        }
    }

    fn annotate_set_accessor(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, accessor: Node) {
        let Some(&parameter) = self.elements(accessor, F::Parameters).first() else { return };
        let (name, parameter_name) = (self.name(accessor), self.name(parameter));
        if self.kind(name) != k::IDENTIFIER || self.kind(parameter_name) != k::IDENTIFIER {
            return;
        }
        let mut t = self.infer_single(name);
        if t == self.intrinsics.any {
            t = self.infer_single(parameter_name);
        }
        if self.is_in_js_file(accessor) {
            let inference = Inference { parameter, optional: false, type_: t };
            self.annotate_js_parameters(fixes, tracker, accessor, vec![inference]);
            return;
        }
        self.annotate(fixes, tracker, parameter, t);
    }

    /// The references a function is called or constructed through.
    fn function_references(&mut self, function: Node) -> Option<Vec<Node>> {
        let search = match self.kind(function) {
            k::CONSTRUCTOR => {
                // The references of the `constructor` keyword.
                let from = self.fix_start(function) as usize;
                let word = units("constructor");
                let text = self.source(function);
                let at = text[from..self.end(function) as usize].windows(word.len()).position(|w| w == word.as_slice())?;
                return Some(self.referencing_identifiers_at(function.file as usize, from + at));
            }
            k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION => {
                let parent = self.parent(function);
                let named = matches!(self.kind(parent), k::VARIABLE_DECLARATION | k::PROPERTY_DECLARATION)
                    && self.kind(self.name(parent)) == k::IDENTIFIER;
                Some(if named { self.name(parent) } else { self.name(function) })
            }
            k::FUNCTION_DECLARATION | k::METHOD_DECLARATION | k::METHOD_SIGNATURE => Some(self.name(function)),
            _ => None,
        }?;
        search.is_some().then(|| self.referencing_identifiers(search))
    }

    fn annotate_parameters(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, parameter: Node, function: Node) {
        if self.kind(self.name(parameter)) != k::IDENTIFIER {
            return;
        }
        let parameters = self.elements(function, F::Parameters);
        let references = self.function_references(function).filter(|r| !r.is_empty());
        let inferences = match references {
            Some(references) => self.infer_parameters(&references, &parameters),
            None => parameters
                .iter()
                .map(|&parameter| {
                    let name = self.name(parameter);
                    let type_ = if self.kind(name) == k::IDENTIFIER { self.infer_single(name) } else { self.intrinsics.any };
                    Inference { parameter, optional: false, type_ }
                })
                .collect(),
        };
        if self.is_in_js_file(function) {
            self.annotate_js_parameters(fixes, tracker, function, inferences);
            return;
        }
        let parens = self.kind(function) == k::ARROW_FUNCTION && !self.arrow_has_parentheses(fixes, function, parameters[0]);
        if parens {
            self.open_parenthesis(fixes, tracker, parameters[0]);
        }
        for inference in inferences {
            let p = inference.parameter;
            if self.child(p, F::Type).is_none() && self.child(p, F::Initializer).is_none() {
                self.annotate(fixes, tracker, p, inference.type_);
            }
        }
        if parens {
            let at = self.end(parameters[parameters.len() - 1]);
            tracker.changes.push((fixes.file, at, at, units(")")));
        }
    }

    /// `annotateJSDocParameters`
    fn annotate_js_parameters(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, function: Node, inferences: Vec<Inference>) {
        let parameters = self.elements(function, F::Parameters);
        let inline = matches!(self.kind(function), k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION);
        let mut written = Vec::new();
        for inference in inferences {
            let p = inference.parameter;
            if self.child(p, F::Initializer).is_some() || self.js_doc_type_of(p).is_some() || self.kind(self.name(p)) != k::IDENTIFIER {
                continue;
            }
            let Some(text) = self.jsdoc_type(p, inference.type_) else { continue };
            written.push((p, inference.optional, text));
        }
        if written.is_empty() {
            return;
        }
        if inline {
            let parens = self.kind(function) == k::ARROW_FUNCTION && !self.arrow_has_parentheses(fixes, function, parameters[0]);
            if parens {
                self.open_parenthesis(fixes, tracker, parameters[0]);
            }
            for (p, _, text) in written {
                let at = self.fix_start(p);
                tracker.changes.push((fixes.file, at, at, [units("/** @type {"), text, units("} */ ")].concat()));
            }
            if parens {
                let at = self.end(parameters[parameters.len() - 1]);
                tracker.changes.push((fixes.file, at, at, units(")")));
            }
            return;
        }
        let tags = written
            .into_iter()
            .map(|(p, optional, text)| {
                let name = self.text_u16(self.name(p)).to_vec();
                DocTag::parameter(&name, &text, optional)
            })
            .collect();
        self.insert_jsdoc(fixes, tracker, function, tags);
    }

    fn has_jsdoc(&self, n: Node) -> bool {
        // What the parser gave the node: a comment on the line of the token before is not its own.
        !self.js_docs(n).is_empty()
    }

    /// A type as it is written in a JSDoc comment.
    fn jsdoc_type(&mut self, declaration: Node, t: TypeId) -> Option<Vec<u16>> {
        let text = self.type_to_node_string_in(t, declaration);
        (!text.windows(7).any(|w| w == units("import(").as_slice())).then_some(text)
    }

    /// `addJSDocTags`, which for an undocumented node writes a new comment above it.
    pub(crate) fn insert_jsdoc(&mut self, fixes: &mut Fixes, tracker: &mut Tracker, host: Node, tags: Vec<DocTag>) {
        if self.has_jsdoc(host) {
            self.add_doc_tags(fixes, tracker, host, tags);
        } else {
            self.replace_doc_comment(fixes, tracker, host, tags);
        }
    }

    /// Whether an arrow function's parameters are written in parentheses.
    fn arrow_has_parentheses(&self, fixes: &Fixes, function: Node, first_parameter: Node) -> bool {
        fixes.text[self.fix_start(function) as usize..self.fix_start(first_parameter) as usize].contains(&u16::from(b'('))
    }

    /// `insertNodeBefore` of `(`: a parameter that begins its line has it from the line's start.
    fn open_parenthesis(&mut self, fixes: &Fixes, tracker: &mut Tracker, parameter: Node) {
        let start = self.fix_start(parameter) as usize;
        let mut line = start;
        while line > 0 && matches!(fixes.text[line - 1], 9 | 32) {
            line -= 1;
        }
        if line > 0 && matches!(fixes.text[line - 1], 10 | 13) {
            let mut tree = fixes.tree.clone();
            let column = indentation_at(&mut Cst::new(&mut tree, fixes.text), line, true, &fixes.options);
            let indentation = super::member_fixes::indentation_text(column, &fixes.options);
            let text = [indentation, units("(")].concat();
            tracker.changes.push((fixes.file, line as u32, line as u32, text));
        } else {
            tracker.changes.push((fixes.file, start as u32, start as u32, units("(")));
        }
    }

    pub(crate) fn has_parentheses(&self, fixes: &Fixes, first_parameter: Node) -> bool {
        let mut at = self.fix_start(first_parameter) as usize;
        while at > 0 && matches!(fixes.text[at - 1], 9 | 10 | 13 | 32) {
            at -= 1;
        }
        at > 0 && fixes.text[at - 1] == u16::from(b'(')
    }

    /// The text of a type as `getTypeNodeIfAccessible` would have it printed, formatted.
    fn type_annotation(&mut self, fixes: &Fixes, declaration: Node, t: TypeId) -> Option<Vec<u16>> {
        let text = self.type_to_node_string_in(t, declaration);
        // A type that could only be written with `import()` is left out.
        if text.windows(7).any(|w| w == units("import(").as_slice()) {
            return None;
        }
        Some(self.formatted_type(fixes, &text))
    }

    /// `tryInsertTypeAnnotation`
    fn annotate(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, declaration: Node, t: TypeId) {
        if self.is_in_js_file(declaration) && self.kind(declaration) != k::PROPERTY_SIGNATURE {
            let host = if self.kind(declaration) == k::VARIABLE_DECLARATION {
                self.parent(self.parent(declaration))
            } else {
                declaration
            };
            if self.kind(host) == k::VARIABLE_STATEMENT || self.kind(declaration) != k::VARIABLE_DECLARATION {
                let Some(text) = self.jsdoc_type(declaration, t) else { return };
                let kind = if self.kind(declaration) == k::GET_ACCESSOR { k::JS_DOC_RETURN_TAG } else { k::JS_DOC_TYPE_TAG };
                self.insert_jsdoc(fixes, tracker, host, vec![DocTag::typed(kind, &text)]);
            }
            return;
        }
        let Some(type_text) = self.type_annotation(fixes, declaration, t) else { return };
        let Some(end) = self.annotation_position(fixes, declaration) else { return };
        tracker.changes.push((fixes.file, end, end, [units(": "), type_text].concat()));
    }

    /// Where `tryInsertTypeAnnotation` writes.
    pub(crate) fn annotation_position(&self, fixes: &Fixes, declaration: Node) -> Option<u32> {
        Some(if u::is_function_like_kind(self.kind(declaration)) {
            // After the closing parenthesis, when the parser found one.
            let parameters = self.elements(declaration, F::Parameters);
            let name = self.name(declaration);
            let skip = |at: usize| ferroedit_ts_syntax::chars::skip_trivia(fixes.text, at);
            let at = match parameters.last() {
                Some(&last) => {
                    let after = skip(self.end(last) as usize);
                    if fixes.text.get(after) == Some(&u16::from(b',')) { skip(after + 1) } else { after }
                }
                None => {
                    if name.is_none() {
                        return None;
                    }
                    let open = skip(self.end(name) as usize);
                    if fixes.text.get(open) != Some(&u16::from(b'(')) {
                        return None;
                    }
                    skip(open + 1)
                }
            };
            if fixes.text.get(at) != Some(&u16::from(b')')) {
                return None;
            }
            at as u32 + 1
        } else {
            let mark = if self.kind(declaration) == k::VARIABLE_DECLARATION {
                self.child(declaration, F::ExclamationToken)
            } else {
                self.child(declaration, F::QuestionToken)
            };
            let mark = if mark.is_some() { mark } else { self.name(declaration) };
            self.end(mark)
        })
    }

    fn annotate_this(&mut self, fixes: &mut Fixes<'p>, tracker: &mut Tracker, function: Node) {
        let Some(references) = self.function_references(function).filter(|r| !r.is_empty()) else { return };
        let usage = self.usage_of(&references);
        let t = self.combine_types(usage.candidate_this_types);
        if self.is_in_js_file(function) {
            if let Some(text) = self.jsdoc_type(function, t) {
                self.insert_jsdoc(fixes, tracker, function, vec![DocTag::typed(k::JS_DOC_THIS_TAG, &text)]);
            }
            return;
        }
        let Some(type_text) = self.type_annotation(fixes, function, t) else { return };
        let parameters = self.elements(function, F::Parameters);
        let name = self.name(function);
        let from = if name.is_some() { self.end(name) } else { self.fix_start(function) };
        let Some(open) = fixes.text[from as usize..].iter().position(|&c| c == u16::from(b'(')) else { return };
        let at = from + open as u32 + 1;
        let mut added = units("this: ");
        added.extend(type_text);
        if !parameters.is_empty() {
            added.extend(units(", "));
        }
        tracker.changes.push((fixes.file, at, at, added));
    }

    // The inference.

    fn infer_single(&mut self, name: Node) -> TypeId {
        let references = self.referencing_identifiers(name);
        let types = self.infer_from_references(&references);
        self.combine_types(types)
    }

    fn usage_of(&mut self, references: &[Node]) -> Usage {
        let mut usage = Usage::default();
        for &reference in references {
            self.usage_of_node(reference, &mut usage);
        }
        usage
    }

    fn infer_from_references(&mut self, references: &[Node]) -> Vec<TypeId> {
        let usage = self.usage_of(references);
        self.usage_types(&usage)
    }

    fn infer_parameters(&mut self, references: &[Node], parameters: &[Node]) -> Vec<Inference> {
        let usage = self.usage_of(references);
        let calls: Vec<&Call> = usage.constructs.iter().chain(&usage.calls).collect();
        let mut out = Vec::new();
        for (index, &parameter) in parameters.iter().enumerate() {
            let mut types = Vec::new();
            let rest = self.child(parameter, F::DotDotDotToken).is_some();
            for call in &calls {
                if call.argument_types.len() <= index {
                    types.push(self.intrinsics.undefined);
                } else {
                    let end = if rest { call.argument_types.len() } else { index + 1 };
                    for &argument in &call.argument_types[index..end] {
                        types.push(self.get_base_type_of_literal_type(argument));
                    }
                }
            }
            let name = self.name(parameter);
            if self.kind(name) == k::IDENTIFIER {
                let references = self.referencing_identifiers(name);
                let inferred = self.infer_from_references(&references);
                if rest {
                    for t in inferred {
                        types.extend(self.get_element_type_of_array_type(t));
                    }
                } else {
                    types.extend(inferred);
                }
            }
            let mut type_ = self.combine_types(types);
            if rest {
                type_ = self.create_array_type(type_, false);
            }
            let optional = !rest && self.is_in_js_file(parameter) && calls.iter().any(|c| c.argument_types.len() <= index);
            out.push(Inference { parameter, optional, type_ });
        }
        out
    }

    fn usage_of_node(&mut self, mut node: Node, usage: &mut Usage) {
        loop {
            let parent = self.parent(node);
            let right = match self.kind(parent) {
                k::QUALIFIED_NAME => self.child(parent, F::Right) == node,
                k::PROPERTY_ACCESS_EXPRESSION => self.name(parent) == node,
                _ => false,
            };
            if !right {
                break;
            }
            node = parent;
        }
        let parent = self.parent(node);
        if parent.is_none() {
            return;
        }
        match self.kind(parent) {
            k::EXPRESSION_STATEMENT => {
                let t = if self.kind(node) == k::CALL_EXPRESSION { self.intrinsics.void } else { self.intrinsics.any };
                add_candidate(&mut usage.candidate_types, Some(t), self);
            }
            k::POSTFIX_UNARY_EXPRESSION => usage.is_number = true,
            k::PREFIX_UNARY_EXPRESSION => match self.tree(parent).node(parent.id).aux as u16 {
                k::PLUS_PLUS_TOKEN | k::MINUS_MINUS_TOKEN | k::MINUS_TOKEN | k::TILDE_TOKEN => usage.is_number = true,
                k::PLUS_TOKEN => usage.is_number_or_string = true,
                _ => {}
            },
            k::BINARY_EXPRESSION => self.usage_of_binary(node, parent, usage),
            k::CASE_CLAUSE | k::DEFAULT_CLAUSE => {
                let statement = self.parent(self.parent(parent));
                let t = self.get_type_of_node(self.expression(statement));
                add_candidate(&mut usage.candidate_types, Some(t), self);
            }
            k::CALL_EXPRESSION | k::NEW_EXPRESSION => {
                if self.expression(parent) == node {
                    self.usage_of_call(parent, usage);
                } else {
                    self.usage_of_context(node, usage);
                }
            }
            k::PROPERTY_ACCESS_EXPRESSION => {
                let name = self.name(parent);
                let text = self.text_u16(name).to_vec();
                let name = self.atoms.intern(&text);
                let index = match usage.properties.iter().position(|p| p.0 == name) {
                    Some(index) => index,
                    None => {
                        usage.properties.push((name, Usage::default()));
                        usage.properties.len() - 1
                    }
                };
                let mut property = std::mem::take(&mut usage.properties[index].1);
                self.usage_of_node(parent, &mut property);
                usage.properties[index].1 = property;
            }
            k::ELEMENT_ACCESS_EXPRESSION => {
                let argument = self.child(parent, F::ArgumentExpression);
                if node == argument {
                    usage.is_number_or_string = true;
                } else {
                    let index_type = self.get_type_of_node(argument);
                    let mut element = Usage::default();
                    self.usage_of_node(parent, &mut element);
                    if self.flags(index_type) & tf::NUMBER_LIKE != 0 {
                        usage.number_index = Some(Box::new(element));
                    } else {
                        usage.string_index = Some(Box::new(element));
                    }
                }
            }
            k::PROPERTY_ASSIGNMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                let object = self.parent(parent);
                let outer = self.parent(object);
                let real = if self.kind(outer) == k::VARIABLE_DECLARATION { outer } else { object };
                let t = self.get_type_of_node(real);
                add_candidate(&mut usage.candidate_this_types, Some(t), self);
            }
            k::PROPERTY_DECLARATION => {
                let class = self.parent(parent);
                let t = self.get_type_of_node(class);
                add_candidate(&mut usage.candidate_this_types, Some(t), self);
            }
            k::VARIABLE_DECLARATION if self.name(parent) == node => {
                let initializer = self.child(parent, F::Initializer);
                if initializer.is_some() {
                    let t = self.get_type_of_node(initializer);
                    add_candidate(&mut usage.candidate_types, Some(t), self);
                }
            }
            _ => self.usage_of_context(node, usage),
        }
    }

    fn usage_of_context(&mut self, node: Node, usage: &mut Usage) {
        if u::is_expression_node(self.tree(node), node.id) {
            let t = self.get_contextual_type(node, 0);
            add_candidate(&mut usage.candidate_types, t, self);
        }
    }

    fn usage_of_call(&mut self, call: Node, usage: &mut Usage) {
        let mut found = Call::default();
        for argument in self.elements(call, F::Arguments) {
            found.argument_types.push(self.get_type_of_node(argument));
        }
        self.usage_of_node(call, &mut found.result);
        if self.kind(call) == k::CALL_EXPRESSION {
            usage.calls.push(found);
        } else {
            usage.constructs.push(found);
        }
    }

    fn usage_of_binary(&mut self, node: Node, parent: Node, usage: &mut Usage) {
        let operator = self.kind(self.child(parent, F::OperatorToken));
        let left = self.child(parent, F::Left);
        let other = if left == node { self.child(parent, F::Right) } else { left };
        match operator {
            k::ASTERISK_ASTERISK_TOKEN
            | k::ASTERISK_TOKEN
            | k::SLASH_TOKEN
            | k::PERCENT_TOKEN
            | k::LESS_THAN_LESS_THAN_TOKEN
            | k::GREATER_THAN_GREATER_THAN_TOKEN
            | k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN
            | k::AMPERSAND_TOKEN
            | k::BAR_TOKEN
            | k::CARET_TOKEN
            | k::MINUS_EQUALS_TOKEN
            | k::ASTERISK_ASTERISK_EQUALS_TOKEN
            | k::ASTERISK_EQUALS_TOKEN
            | k::SLASH_EQUALS_TOKEN
            | k::PERCENT_EQUALS_TOKEN
            | k::AMPERSAND_EQUALS_TOKEN
            | k::BAR_EQUALS_TOKEN
            | k::CARET_EQUALS_TOKEN
            | k::LESS_THAN_LESS_THAN_EQUALS_TOKEN
            | k::GREATER_THAN_GREATER_THAN_GREATER_THAN_EQUALS_TOKEN
            | k::GREATER_THAN_GREATER_THAN_EQUALS_TOKEN
            | k::MINUS_TOKEN
            | k::LESS_THAN_TOKEN
            | k::LESS_THAN_EQUALS_TOKEN
            | k::GREATER_THAN_TOKEN
            | k::GREATER_THAN_EQUALS_TOKEN => {
                let t = self.get_type_of_node(other);
                if self.flags(t) & tf::ENUM_LIKE != 0 {
                    add_candidate(&mut usage.candidate_types, Some(t), self);
                } else {
                    usage.is_number = true;
                }
            }
            k::PLUS_EQUALS_TOKEN | k::PLUS_TOKEN => {
                let t = self.get_type_of_node(other);
                let flags = self.flags(t);
                if flags & tf::ENUM_LIKE != 0 {
                    add_candidate(&mut usage.candidate_types, Some(t), self);
                } else if flags & tf::NUMBER_LIKE != 0 {
                    usage.is_number = true;
                } else if flags & tf::STRING_LIKE != 0 {
                    usage.is_string = true;
                } else if flags & tf::ANY == 0 {
                    usage.is_number_or_string = true;
                }
            }
            k::EQUALS_TOKEN
            | k::EQUALS_EQUALS_TOKEN
            | k::EQUALS_EQUALS_EQUALS_TOKEN
            | k::EXCLAMATION_EQUALS_EQUALS_TOKEN
            | k::EXCLAMATION_EQUALS_TOKEN
            | k::AMPERSAND_AMPERSAND_EQUALS_TOKEN
            | k::QUESTION_QUESTION_EQUALS_TOKEN
            | k::BAR_BAR_EQUALS_TOKEN => {
                let t = self.get_type_of_node(other);
                add_candidate(&mut usage.candidate_types, Some(t), self);
            }
            k::IN_KEYWORD => {
                if node == left {
                    usage.is_string = true;
                }
            }
            k::BAR_BAR_TOKEN | k::QUESTION_QUESTION_TOKEN => {
                let outer = self.parent(parent);
                let assigned = self.kind(outer) == k::VARIABLE_DECLARATION
                    || self.kind(outer) == k::BINARY_EXPRESSION && self.kind(self.child(outer, F::OperatorToken)) == k::EQUALS_TOKEN;
                if node == left && assigned {
                    let t = self.get_type_of_node(self.child(parent, F::Right));
                    add_candidate(&mut usage.candidate_types, Some(t), self);
                }
            }
            _ => {}
        }
    }

    fn string_or_number(&mut self) -> TypeId {
        let types = [self.intrinsics.string, self.intrinsics.number];
        self.get_union_type_ex(&types, union_reduction::LITERAL, 0, None, 0)
    }

    fn combine_types(&mut self, inferences: Vec<TypeId>) -> TypeId {
        if inferences.is_empty() {
            return self.intrinsics.any;
        }
        let string_number = self.string_or_number();
        let (string, number) = (self.intrinsics.string, self.intrinsics.number);
        let any_void = tf::ANY | tf::VOID;
        // A more telling inference takes the place of the less telling ones.
        let drop_string_number = inferences.iter().any(|&t| t == string || t == number);
        let drop_any_void = inferences.iter().any(|&t| self.flags(t) & any_void == 0);
        let drop_anonymous = inferences
            .iter()
            .any(|&t| self.flags(t) & (tf::NULLABLE | any_void) == 0 && self.object_flags(t) & of::ANONYMOUS == 0);
        let mut good: Vec<TypeId> = inferences
            .into_iter()
            .filter(|&t| {
                !(drop_string_number && t == string_number
                    || drop_any_void && self.flags(t) & any_void != 0
                    || drop_anonymous && self.object_flags(t) & of::ANONYMOUS != 0)
            })
            .collect();
        let anonymous: Vec<TypeId> = good.iter().copied().filter(|&t| self.object_flags(t) & of::ANONYMOUS != 0).collect();
        if !anonymous.is_empty() {
            good.retain(|&t| self.object_flags(t) & of::ANONYMOUS == 0);
            let combined = self.combine_anonymous(&anonymous);
            good.push(combined);
        }
        let base: Vec<TypeId> = good.into_iter().map(|t| self.get_base_type_of_literal_type(t)).collect();
        let union = self.get_union_type_ex(&base, union_reduction::SUBTYPE, 0, None, 0);
        self.get_widened_type(union)
    }

    fn combine_anonymous(&mut self, types: &[TypeId]) -> TypeId {
        if types.len() == 1 {
            return types[0];
        }
        let mut calls = Vec::new();
        let mut constructs = Vec::new();
        let mut strings = Vec::new();
        let mut numbers = Vec::new();
        let (mut string_readonly, mut number_readonly) = (false, false);
        let mut properties: Vec<(Atom, Vec<TypeId>)> = Vec::new();
        for &t in types {
            for property in self.get_properties_of_type(t).to_vec() {
                let declaration = self.symbol(property).value_declaration;
                let type_ = if declaration.is_some() { self.get_type_of_symbol_at_location(property, declaration) } else { self.intrinsics.any };
                let name = self.symbol(property).name;
                match properties.iter_mut().find(|p| p.0 == name) {
                    Some(entry) => entry.1.push(type_),
                    None => properties.push((name, vec![type_])),
                }
            }
            calls.extend(self.get_signatures_of_type(t, false).iter().copied());
            constructs.extend(self.get_signatures_of_type(t, true).iter().copied());
            let string = self.intrinsics.string;
            if let Some(info) = self.get_index_info_of_type(t, string) {
                strings.push(self.index_infos[info as usize].type_);
                string_readonly |= self.index_infos[info as usize].is_readonly;
            }
            let number = self.intrinsics.number;
            if let Some(info) = self.get_index_info_of_type(t, number) {
                numbers.push(self.index_infos[info as usize].type_);
                number_readonly |= self.index_infos[info as usize].is_readonly;
            }
        }
        let members = self.create_symbol_table();
        for (name, property_types) in properties {
            let optional = if property_types.len() < types.len() { sf::OPTIONAL } else { 0 };
            let symbol = self.create_symbol(sf::PROPERTY | optional, name);
            let t = self.get_union_type_ex(&property_types, union_reduction::LITERAL, 0, None, 0);
            self.links_mut(symbol).type_ = Some(t);
            self.tables[members as usize].entries.insert(name, symbol);
        }
        let mut indexes = Vec::new();
        for (key, list, readonly) in [(self.intrinsics.string, strings, string_readonly), (self.intrinsics.number, numbers, number_readonly)] {
            if !list.is_empty() {
                let t = self.get_union_type_ex(&list, union_reduction::LITERAL, 0, None, 0);
                indexes.push(self.create_index_info(key, t, readonly, Node::NONE, 0));
            }
        }
        let symbol = self.ty(types[0]).symbol;
        self.create_anonymous_type(symbol, members, List::from(calls), List::from(constructs), List::from(indexes))
    }

    fn usage_types(&mut self, usage: &Usage) -> Vec<TypeId> {
        let mut types = Vec::new();
        if usage.is_number {
            types.push(self.intrinsics.number);
        }
        if usage.is_string {
            types.push(self.intrinsics.string);
        }
        if usage.is_number_or_string {
            types.push(self.string_or_number());
        }
        if let Some(index) = &usage.number_index {
            let inferred = self.usage_types(index);
            let element = self.combine_types(inferred);
            types.push(self.create_array_type(element, false));
        }
        if !usage.properties.is_empty() || !usage.constructs.is_empty() || usage.string_index.is_some() {
            types.push(self.structural_type(usage));
        }
        let candidates: Vec<TypeId> = usage.candidate_types.iter().map(|&t| self.get_base_type_of_literal_type(t)).collect();
        if usage.calls.is_empty() {
            types.extend(candidates);
        } else {
            let mut all = vec![self.structural_type(usage)];
            all.extend(candidates);
            types.push(self.get_union_type_ex(&all, union_reduction::SUBTYPE, 0, None, 0));
        }
        types.extend(self.named_types(usage));
        types
    }

    fn structural_type(&mut self, usage: &Usage) -> TypeId {
        let members = self.create_symbol_table();
        for (name, property) in &usage.properties {
            let symbol = self.create_symbol(sf::PROPERTY, *name);
            let inferred = self.usage_types(property);
            let t = self.combine_types(inferred);
            self.links_mut(symbol).type_ = Some(t);
            self.tables[members as usize].entries.insert(*name, symbol);
        }
        let calls = if usage.calls.is_empty() && !usage.combined { Vec::new() } else { vec![self.signature_from_calls(&usage.calls)] };
        let constructs = if usage.constructs.is_empty() && !usage.combined { Vec::new() } else { vec![self.signature_from_calls(&usage.constructs)] };
        let mut indexes = Vec::new();
        if let Some(index) = &usage.string_index {
            let inferred = self.usage_types(index);
            let t = self.combine_types(inferred);
            let string = self.intrinsics.string;
            indexes.push(self.create_index_info(string, t, false, Node::NONE, 0));
        }
        self.create_anonymous_type(0, members, List::from(calls), List::from(constructs), List::from(indexes))
    }

    fn signature_from_calls(&mut self, calls: &[Call]) -> SignatureId {
        let length = calls.iter().map(|c| c.argument_types.len()).max().unwrap_or(0);
        let mut parameters = Vec::new();
        for i in 0..length {
            let name = self.atoms.intern(&units(&format!("arg{i}")));
            let symbol = self.create_symbol(sf::FUNCTION_SCOPED_VARIABLE, name);
            let undefined = self.intrinsics.undefined;
            let types = calls.iter().map(|c| c.argument_types.get(i).copied().unwrap_or(undefined)).collect();
            let t = self.combine_types(types);
            self.links_mut(symbol).type_ = Some(t);
            if calls.iter().any(|c| c.argument_types.len() <= i) {
                self.sym(symbol).flags |= sf::OPTIONAL;
            }
            parameters.push(symbol);
        }
        // The uses of every call's result together.
        let results: Vec<&Usage> = calls.iter().map(|c| &c.result).collect();
        let combined = combine_usages(&results);
        let inferred = self.usage_types(&combined);
        let result = self.combine_types(inferred);
        self.create_signature(Signature {
            flags: sg::NONE,
            parameters: List::from(parameters),
            resolved_return_type: Some(result),
            min_argument_count: length as u32,
            ..Default::default()
        })
    }

    fn named_types(&mut self, usage: &Usage) -> Vec<TypeId> {
        if usage.properties.is_empty() {
            return Vec::new();
        }
        let any = self.intrinsics.any;
        let array = self.create_array_type(any, false);
        let promise = self.create_promise_type(any);
        let builtins = [self.intrinsics.string, self.intrinsics.number, array, promise];
        let mut types = Vec::new();
        for builtin in builtins {
            if self.all_properties_assignable(builtin, usage) {
                types.push(builtin);
            }
        }
        if types.is_empty() || types.len() >= 3 {
            return Vec::new();
        }
        types.into_iter().map(|t| self.instantiation_from_usage(t, usage)).collect()
    }

    fn all_properties_assignable(&mut self, t: TypeId, usage: &Usage) -> bool {
        usage.properties.iter().all(|(name, property)| {
            let Some(source) = self.get_type_of_property_of_type(t, *name) else { return false };
            if property.calls.is_empty() && !property.combined {
                let inferred = self.usage_types(property);
                let target = self.combine_types(inferred);
                self.is_type_assignable_to(source, target)
            } else {
                if self.get_signatures_of_type(source, false).is_empty() {
                    return true;
                }
                let signature = self.signature_from_calls(&property.calls);
                let members = self.create_symbol_table();
                let target = self.create_anonymous_type(0, members, List::from(vec![signature]), empty_list(), empty_list());
                self.is_type_assignable_to(source, target)
            }
        })
    }

    fn instantiation_from_usage(&mut self, t: TypeId, usage: &Usage) -> TypeId {
        if self.object_flags(t) & of::REFERENCE == 0 {
            return t;
        }
        let TypeData::Object(object) = &self.ty(t).data else { return t };
        let generic = object.target;
        let parameters = match &self.ty(generic).data {
            TypeData::Object(object) => object.type_parameters.clone(),
            _ => None,
        };
        let Some(&[parameter]) = parameters.as_deref() else { return t };
        let mut types = Vec::new();
        for (name, property) in &usage.properties {
            let Some(declared) = self.get_type_of_property_of_type(generic, *name) else { continue };
            let inferred = self.usage_types(property);
            let used = self.combine_types(inferred);
            self.infer_type_parameters(declared, used, parameter, &mut types, 0);
        }
        let argument = self.combine_types(types);
        let symbol = self.ty(t).symbol;
        match self.symbol_name(symbol) {
            name if name == units("Array") => self.create_array_type(argument, false),
            name if name == units("Promise") => self.create_promise_type(argument),
            _ => t,
        }
    }

    fn infer_type_parameters(&mut self, generic: TypeId, usage: TypeId, parameter: TypeId, out: &mut Vec<TypeId>, depth: u32) {
        if generic == parameter {
            out.push(usage);
            return;
        }
        if depth > 5 {
            return;
        }
        if self.flags(generic) & (tf::UNION | tf::INTERSECTION) != 0 {
            for t in self.types_of(generic) {
                self.infer_type_parameters(t, usage, parameter, out, depth + 1);
            }
            return;
        }
        if self.object_flags(generic) & of::REFERENCE != 0 && self.object_flags(usage) & of::REFERENCE != 0 {
            let generic_arguments = self.get_type_arguments(generic);
            let usage_arguments = self.get_type_arguments(usage);
            for (i, &argument) in generic_arguments.iter().enumerate() {
                if let Some(&used) = usage_arguments.get(i) {
                    self.infer_type_parameters(argument, used, parameter, out, depth + 1);
                }
            }
            return;
        }
        let generic_signatures = self.get_signatures_of_type(generic, false);
        let usage_signatures = self.get_signatures_of_type(usage, false);
        if generic_signatures.len() != 1 || usage_signatures.len() != 1 {
            return;
        }
        let (declared, used) = (generic_signatures[0], usage_signatures[0]);
        let declared_parameters = self.signatures[declared as usize].parameters.clone();
        let used_parameters = self.signatures[used as usize].parameters.clone();
        for (i, &declared_parameter) in declared_parameters.iter().enumerate() {
            let Some(&used_parameter) = used_parameters.get(i) else { break };
            let mut declared_type = self.get_type_of_symbol(declared_parameter);
            let declaration = self.symbol(declared_parameter).value_declaration;
            if declaration.is_some() && self.kind(declaration) == k::PARAMETER && self.child(declaration, F::DotDotDotToken).is_some() {
                if let Some(element) = self.get_element_type_of_array_type(declared_type) {
                    declared_type = element;
                }
            }
            let used_type = self.get_type_of_symbol(used_parameter);
            self.infer_type_parameters(declared_type, used_type, parameter, out, depth + 1);
        }
        let declared_return = self.get_return_type_of_signature(declared);
        let used_return = self.get_return_type_of_signature(used);
        self.infer_type_parameters(declared_return, used_return, parameter, out, depth + 1);
    }
}

fn combine_usages(usages: &[&Usage]) -> Usage {
    let mut properties: Vec<(Atom, Vec<&Usage>)> = Vec::new();
    for usage in usages {
        for (name, property) in &usage.properties {
            match properties.iter_mut().find(|p| p.0 == *name) {
                Some(entry) => entry.1.push(property),
                None => properties.push((*name, vec![property])),
            }
        }
    }
    Usage {
        combined: true,
        is_number: usages.iter().any(|u| u.is_number),
        is_string: usages.iter().any(|u| u.is_string),
        is_number_or_string: usages.iter().any(|u| u.is_number_or_string),
        candidate_types: usages.iter().flat_map(|u| u.candidate_types.iter().copied()).collect(),
        properties: properties.into_iter().map(|(name, list)| (name, combine_usages(&list))).collect(),
        calls: usages.iter().flat_map(|u| u.calls.iter().cloned()).collect(),
        constructs: usages.iter().flat_map(|u| u.constructs.iter().cloned()).collect(),
        number_index: usages.iter().find_map(|u| u.number_index.clone()),
        string_index: usages.iter().find_map(|u| u.string_index.clone()),
        candidate_this_types: usages.iter().flat_map(|u| u.candidate_this_types.iter().copied()).collect(),
    }
}

