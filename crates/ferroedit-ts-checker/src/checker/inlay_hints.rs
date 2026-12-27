//! `provideInlayHints`: `inlayHints.ts`. Monaco shows each hint's `text`, so the parts an
//! interactive hint would have instead are not built; its text is empty, as TypeScript's is.

use ferroedit_ts_services::cst::Cst;
use ferroedit_ts_syntax::chars;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::signature_help::is_type_node_kind;
use super::Checker;
use crate::generated::flags::{element_flags as ef, symbol_flags as sf, type_format_flags as tff};

/// `UserPreferences`, the ones that turn hints on.
#[derive(Debug, Clone, Copy, Default)]
pub struct InlayHintOptions {
    /// `includeInlayParameterNameHints` is `"literals"`.
    pub parameter_names_of_literals: bool,
    /// `includeInlayParameterNameHints` is `"all"`.
    pub parameter_names_of_all: bool,
    pub parameter_names_when_argument_matches: bool,
    pub function_parameter_types: bool,
    pub variable_types: bool,
    /// Unset means shown: TypeScript hides them only when this is `false`.
    pub hide_variable_types_matching_name: bool,
    pub property_declaration_types: bool,
    pub function_return_types: bool,
    pub enum_member_values: bool,
    pub interactive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHint {
    pub text: Vec<u16>,
    pub position: u32,
    /// `"Type"`, `"Parameter"` or `"Enum"`.
    pub kind: &'static str,
}

struct Walk {
    start: usize,
    end: usize,
    options: InlayHintOptions,
    hints: Vec<InlayHint>,
}

impl<'p> Checker<'p> {
    pub fn inlay_hints(&mut self, file: usize, start: usize, length: usize, options: InlayHintOptions) -> Vec<InlayHint> {
        let mut walk = Walk { start, end: start + length, options, hints: Vec::new() };
        let root = Node { file: file as u32, id: self.program.files[file].tree.root };
        self.visit_for_hints(root, &mut walk);
        walk.hints
    }

    fn visit_for_hints(&mut self, node: Node, walk: &mut Walk) {
        let (pos, end) = (self.pos(node) as usize, self.end(node) as usize);
        if pos == end || !(pos <= walk.end && end >= walk.start) {
            return;
        }
        let kind = self.kind(node);
        if is_type_node_kind(kind) && kind != k::EXPRESSION_WITH_TYPE_ARGUMENTS {
            return;
        }
        let options = walk.options;
        if options.variable_types && kind == k::VARIABLE_DECLARATION
            || options.property_declaration_types && kind == k::PROPERTY_DECLARATION
        {
            self.variable_hint(node, walk);
        } else if options.enum_member_values && kind == k::ENUM_MEMBER {
            self.enum_member_hint(node, walk);
        } else if (options.parameter_names_of_literals || options.parameter_names_of_all)
            && matches!(kind, k::CALL_EXPRESSION | k::NEW_EXPRESSION)
        {
            self.parameter_name_hints(node, walk);
        } else {
            if options.function_parameter_types
                && u::is_function_like_declaration_kind(kind)
                && self.has_context_sensitive_parameters(node)
            {
                self.parameter_type_hints(node, walk);
            }
            if options.function_return_types
                && matches!(
                    kind,
                    k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR
                )
            {
                self.return_type_hint(node, walk);
            }
        }
        for child in self.children_of(node) {
            self.visit_for_hints(child, walk);
        }
    }

    fn add_type_hint(&mut self, text: Vec<u16>, position: u32, walk: &mut Walk) {
        let text = if walk.options.interactive {
            Vec::new()
        } else {
            let mut hint = utf16(": ");
            hint.extend(text);
            hint
        };
        walk.hints.push(InlayHint { text, position, kind: "Type" });
    }

    fn hint_type_text(&mut self, t: TypeId) -> Vec<u16> {
        self.type_to_node_string(t, tff::ALLOW_UNIQUE_ES_SYMBOL_TYPE | tff::USE_ALIAS_DEFINED_OUTSIDE_CURRENT_SCOPE)
    }

    fn is_module_reference_type(&self, t: TypeId) -> bool {
        let symbol = self.ty(t).symbol;
        symbol != 0 && self.symbol(symbol).flags & sf::MODULE != 0
    }

    fn is_hintable_literal(&self, node: Node) -> bool {
        let literal = |c: &Self, n: Node| {
            matches!(
                c.kind(n),
                k::NUMERIC_LITERAL
                    | k::BIG_INT_LITERAL
                    | k::STRING_LITERAL
                    | k::JSX_TEXT
                    | k::REGULAR_EXPRESSION_LITERAL
                    | k::NO_SUBSTITUTION_TEMPLATE_LITERAL
            )
        };
        let infinity_or_nan = |c: &Self, n: Node| {
            let text = c.text_u16(n);
            text == utf16("Infinity").as_slice() || text == utf16("NaN").as_slice()
        };
        match self.kind(node) {
            k::PREFIX_UNARY_EXPRESSION => {
                let operand = self.child(node, F::Operand);
                literal(self, operand) || self.kind(operand) == k::IDENTIFIER && infinity_or_nan(self, operand)
            }
            k::TRUE_KEYWORD | k::FALSE_KEYWORD | k::NULL_KEYWORD | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::TEMPLATE_EXPRESSION => {
                true
            }
            k::IDENTIFIER => self.text_u16(node) == utf16("undefined").as_slice() || infinity_or_nan(self, node),
            _ => literal(self, node),
        }
    }

    fn skip_parentheses_of(&self, node: Node) -> Node {
        self.at(node, u::skip_outer_expressions(self.tree(node), node.id, u::outer::PARENTHESES))
    }

    fn is_hintable_declaration(&mut self, node: Node) -> bool {
        let root = self.at(node, u::root_declaration(self.tree(node), node.id));
        let constant = self.kind(node) == k::VARIABLE_DECLARATION
            && self.combined_node_flags(node) & ferroedit_ts_syntax::ast::flags::BLOCK_SCOPED == ferroedit_ts_syntax::ast::flags::CONST;
        let initializer = self.initializer(node);
        if (self.kind(root) == k::PARAMETER || constant) && initializer.is_some() {
            let initializer = self.skip_parentheses_of(initializer);
            return !(self.is_hintable_literal(initializer)
                || matches!(
                    self.kind(initializer),
                    k::NEW_EXPRESSION | k::OBJECT_LITERAL_EXPRESSION | k::AS_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION
                ));
        }
        true
    }

    fn variable_hint(&mut self, declaration: Node, walk: &mut Walk) {
        let property = self.kind(declaration) == k::PROPERTY_DECLARATION;
        if self.initializer(declaration).is_none() {
            if !property {
                return;
            }
            let t = self.get_type_of_node(declaration);
            if self.flags(t) & crate::generated::flags::type_flags::ANY != 0 {
                return;
            }
        }
        let name = self.name(declaration);
        if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN)
            || self.kind(declaration) == k::VARIABLE_DECLARATION && !self.is_hintable_declaration(declaration)
        {
            return;
        }
        if self.get_effective_type_annotation_node(declaration).is_some() {
            return;
        }
        let t = self.get_type_of_node(declaration);
        if self.is_module_reference_type(t) {
            return;
        }
        let text = self.hint_type_text(t);
        if walk.options.hide_variable_types_matching_name {
            let start = u::token_pos_of_node(self.tree(name), self.source(name), name.id);
            let written = String::from_utf16_lossy(&self.source(name)[start..self.end(name) as usize]).to_lowercase();
            if written == String::from_utf16_lossy(&text).to_lowercase() {
                return;
            }
        }
        let position = self.end(name);
        self.add_type_hint(text, position, walk);
    }

    fn enum_member_hint(&mut self, member: Node, walk: &mut Walk) {
        if self.initializer(member).is_some() {
            return;
        }
        let text = match self.get_enum_member_value(member).value {
            Some(LiteralValue::Number(number)) => ferroedit_ts_syntax::scanner::number_to_string(number),
            Some(LiteralValue::String(atom)) => self.atoms.get(atom).to_vec(),
            _ => return,
        };
        let mut hint = utf16("= ");
        hint.extend(text);
        walk.hints.push(InlayHint { text: hint, position: self.end(member), kind: "Enum" });
    }

    fn parameter_name_hints(&mut self, call: Node, walk: &mut Walk) {
        let arguments = self.elements(call, F::Arguments);
        if arguments.is_empty() {
            return;
        }
        let signature = self.get_resolved_signature(call);
        let mut position = 0;
        for original in arguments {
            let argument = self.skip_parentheses_of(original);
            if walk.options.parameter_names_of_literals && !self.is_hintable_literal(argument) {
                position += 1;
                continue;
            }
            let mut spread = 0;
            if self.kind(argument) == k::SPREAD_ELEMENT {
                let expression = self.expression(argument);
                let t = self.get_type_of_node(expression);
                if self.is_tuple_type(t) {
                    let target = self.object(t).target;
                    let flags = self.object(target).element_flags.clone().unwrap_or_else(empty_list);
                    let fixed = self.object(target).fixed_length as usize;
                    if fixed == 0 {
                        continue;
                    }
                    let required = flags.iter().position(|&f| f & ef::REQUIRED == 0).unwrap_or(fixed);
                    spread = required;
                }
            }
            let found = self.parameter_identifier_at(signature, position);
            position += if spread > 0 { spread } else { 1 };
            let Some((name, rest)) = found else { continue };
            let matches = match self.kind(argument) {
                k::IDENTIFIER => self.text_u16(argument) == name.as_slice(),
                k::PROPERTY_ACCESS_EXPRESSION => self.text_u16(self.name(argument)) == name.as_slice(),
                _ => false,
            };
            if !walk.options.parameter_names_when_argument_matches && matches && !rest {
                continue;
            }
            let written: &[u16] = if name.starts_with(&[95, 95, 95]) { &name[1..] } else { &name };
            if self.comments_name_parameter(argument, written) {
                continue;
            }
            let text = if walk.options.interactive {
                Vec::new()
            } else {
                let mut text = if rest { utf16("...") } else { Vec::new() };
                text.extend_from_slice(written);
                text.push(u16::from(b':'));
                text
            };
            let start = u::token_pos_of_node(self.tree(original), self.source(original), original.id) as u32;
            walk.hints.push(InlayHint { text, position: start, kind: "Parameter" });
        }
    }

    /// `getParameterIdentifierInfoAtPosition`: the parameter's name, and whether it is a rest.
    fn parameter_identifier_at(&mut self, signature: SignatureId, position: usize) -> Option<(Vec<u16>, bool)> {
        let declaration = self.signatures[signature as usize].declaration;
        if declaration.is_some() && self.kind(declaration) == k::JS_DOC_SIGNATURE {
            return None;
        }
        let parameters = self.signatures[signature as usize].parameters.clone();
        let count = parameters.len() - usize::from(self.has_rest_parameter_flag(signature));
        if position < count {
            let parameter = parameters[position];
            self.parameter_declaration_identifier(parameter)?;
            return Some((self.atoms.get(self.symbol(parameter).name).to_vec(), false));
        }
        let rest = parameters.get(count).copied()?;
        self.parameter_declaration_identifier(rest)?;
        let t = self.get_type_of_symbol(rest);
        if self.is_tuple_type(t) {
            let target = self.object(t).target;
            let names = self.object(target).labeled_element_declarations.clone().unwrap_or_else(empty_list);
            let member = names.get(position - count).copied().filter(|n| n.is_some())?;
            let dots = self.child(member, F::DotDotDotToken).is_some();
            let name = self.name(member);
            return Some((self.text_u16(name).to_vec(), dots));
        }
        (position == count).then(|| (self.atoms.get(self.symbol(rest).name).to_vec(), true))
    }

    fn parameter_declaration_identifier(&self, parameter: SymbolId) -> Option<Node> {
        let declaration = self.symbol(parameter).value_declaration;
        if declaration.is_none() || self.kind(declaration) != k::PARAMETER {
            return None;
        }
        let name = self.name(declaration);
        (self.kind(name) == k::IDENTIFIER).then_some(name)
    }

    /// Whether a comment before an argument already names the parameter.
    fn comments_name_parameter(&self, argument: Node, name: &[u16]) -> bool {
        if !chars::is_identifier_text(name, self.program.options.emit_script_target()) {
            return false;
        }
        let text = self.source(argument);
        chars::leading_comment_ranges(text, self.pos(argument) as usize).into_iter().any(|range| {
            let comment = &text[range.pos as usize..range.end as usize];
            comment_names(comment, name)
        })
    }

    fn return_type_hint(&mut self, declaration: Node, walk: &mut Walk) {
        if self.kind(declaration) == k::ARROW_FUNCTION && self.parenthesis_end(declaration, k::OPEN_PAREN_TOKEN).is_none() {
            return;
        }
        if self.get_effective_return_type_node(declaration).is_some() || self.body(declaration).is_none() {
            return;
        }
        let signature = self.get_signature_from_declaration(declaration);
        let position = self
            .parenthesis_end(declaration, k::CLOSE_PAREN_TOKEN)
            .unwrap_or_else(|| self.elements(declaration, F::Parameters).last().map_or(self.pos(declaration), |&p| self.end(p)));
        if let Some(predicate) = self.get_type_predicate_of_signature(signature) {
            if predicate.type_.is_some() {
                let text = self.type_predicate_to_node_string(&predicate);
                self.add_type_hint(text, position, walk);
                return;
            }
        }
        let t = self.get_return_type_of_signature(signature);
        if self.is_module_reference_type(t) {
            return;
        }
        let text = self.hint_type_text(t);
        self.add_type_hint(text, position, walk);
    }

    /// Where a function's own parenthesis ends, where it has one.
    fn parenthesis_end(&mut self, declaration: Node, kind: u16) -> Option<u32> {
        let source = &self.program.files[declaration.file as usize];
        let mut tree = (*source.tree).clone();
        let mut cst = Cst::new(&mut tree, &source.text);
        let children = cst.children(declaration.id);
        children.iter().find(|&&c| cst.kind(c) == kind).map(|&c| cst.end(c) as u32)
    }

    fn parameter_type_hints(&mut self, declaration: Node, walk: &mut Walk) {
        let signature = self.get_signature_from_declaration(declaration);
        let mut position = 0;
        for parameter in self.elements(declaration, F::Parameters) {
            let name = self.name(parameter);
            let this = self.kind(name) == k::IDENTIFIER && self.text_u16(name) == utf16("this").as_slice();
            if self.is_hintable_declaration(parameter) {
                let symbol = if this {
                    self.signatures[signature as usize].this_parameter
                } else {
                    self.signatures[signature as usize].parameters.get(position).copied().unwrap_or(0)
                };
                self.parameter_type_hint(parameter, symbol, walk);
            }
            if !this {
                position += 1;
            }
        }
    }

    fn parameter_type_hint(&mut self, parameter: Node, symbol: SymbolId, walk: &mut Walk) {
        if self.get_effective_type_annotation_node(parameter).is_some() || symbol == 0 {
            return;
        }
        let declaration = self.symbol(symbol).value_declaration;
        if declaration.is_none() || self.kind(declaration) != k::PARAMETER {
            return;
        }
        let t = self.get_type_of_symbol(symbol);
        if self.is_module_reference_type(t) {
            return;
        }
        let text = self.hint_type_text(t);
        let question = self.child(parameter, F::QuestionToken);
        let position = if question.is_some() { self.end(question) } else { self.end(self.name(parameter)) };
        self.add_type_hint(text, position, walk);
    }
}

/// The pattern `^\s?/\*\*?\s?name\s?\*\/\s?$`.
fn comment_names(comment: &[u16], name: &[u16]) -> bool {
    let space = |c: u16| c == 0xfeff || char::from_u32(u32::from(c)).is_some_and(char::is_whitespace);
    let skip_space = |text: &mut &[u16]| {
        if text.first().is_some_and(|&c| space(c)) {
            *text = &text[1..];
        }
    };
    let mut rest = comment;
    skip_space(&mut rest);
    let Some(after) = rest.strip_prefix(&[u16::from(b'/'), u16::from(b'*')][..]) else { return false };
    rest = after.strip_prefix(&[u16::from(b'*')][..]).unwrap_or(after);
    skip_space(&mut rest);
    let Some(after) = rest.strip_prefix(name) else { return false };
    rest = after;
    skip_space(&mut rest);
    let Some(after) = rest.strip_prefix(&[u16::from(b'*'), u16::from(b'/')][..]) else { return false };
    rest = after;
    skip_space(&mut rest);
    rest.is_empty()
}
