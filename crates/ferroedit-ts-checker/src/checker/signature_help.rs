//! `getSignatureHelpItems`: which call or type argument list the position is in, and the signatures
//! it could be calling.

use ferroedit_ts_services::cst::Cst;
use ferroedit_ts_syntax::ast::{bits, NodeId, Tree};
use ferroedit_ts_syntax::chars;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::Checker;
use crate::generated::flags::modifier_flags as mf;
use crate::generated::flags::element_flags as ef;

/// What opened the popup.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trigger {
    Invoked,
    CharacterTyped,
    Retrigger,
}

/// The parts of TypeScript's answer that Monaco reads, with display parts as text.
#[derive(Debug, Default)]
pub struct SignatureHelp {
    pub selected: usize,
    pub argument_index: isize,
    pub items: Vec<Item>,
}

#[derive(Debug, Default)]
pub struct Item {
    pub prefix: Vec<u16>,
    pub suffix: Vec<u16>,
    pub documentation: Vec<u16>,
    pub parameters: Vec<ParameterHelp>,
    variadic: bool,
    rest: Vec<bool>,
}

#[derive(Debug, Default)]
pub struct ParameterHelp {
    pub label: Vec<u16>,
    pub documentation: Vec<u16>,
}

pub(crate) enum Invocation {
    Call(Node),
    TypeArguments(Node),
    Contextual { signature: SignatureId, enclosing: Node, symbol: SymbolId },
}

pub(crate) struct ArgumentInfo {
    pub(crate) invocation: Invocation,
    pub(crate) type_parameter_list: bool,
    pub(crate) argument_index: usize,
    pub(crate) argument_count: usize,
}

/// The file's tokens, and which of them are nodes of the tree.
pub(crate) struct Finder<'c> {
    pub(crate) cst: Cst<'c>,
    pub(crate) file: u32,
    pub(crate) written: usize,
    pub(crate) text: &'c [u16],
    /// The file's tree as parsed.
    pub(crate) tree: &'c Tree,
}

impl Finder<'_> {
    pub(crate) fn node(&self, id: NodeId) -> Node {
        Node { file: self.file, id }
    }

    /// The node itself, or for a token made for the lookup the node around it.
    pub(crate) fn written_node(&self, mut id: NodeId) -> Node {
        while id as usize >= self.written {
            id = self.cst.parent(id);
        }
        self.node(id)
    }

    pub(crate) fn unterminated(&self, id: NodeId) -> bool {
        (id as usize) < self.written && self.tree.node(id).bits & bits::UNTERMINATED != 0
    }

    fn is_inside_template_literal(&self, id: NodeId, position: usize) -> bool {
        is_template_literal_kind(self.cst.kind(id)) && self.cst.start(id) < position && position < self.cst.end(id)
            || self.unterminated(id) && position == self.cst.end(id)
    }

    pub(crate) fn is_in_string(&self, position: usize, token: NodeId) -> bool {
        let kind = self.cst.kind(token);
        if kind != k::STRING_LITERAL && !is_template_literal_kind(kind) {
            return false;
        }
        let (start, end) = (self.cst.start(token), self.cst.end(token));
        start < position && position < end || position == end && self.unterminated(token)
    }

    pub(crate) fn is_in_comment(&mut self, position: usize) -> bool {
        let mut token = self.cst.token_at(position);
        let mut current = token;
        while current != 0 {
            if self.cst.kind(current) == k::JS_DOC {
                token = self.cst.parent(current);
                break;
            }
            current = self.cst.parent(current);
        }
        if self.cst.start(token) <= position && position < self.cst.end(token) {
            return false;
        }
        let preceding = self.cst.preceding_token(position, None, false);
        let mut ranges = match preceding {
            Some(preceding) => chars::trailing_comment_ranges(self.text, self.cst.end(preceding)),
            None => Vec::new(),
        };
        if self.cst.kind(token) != k::JSX_TEXT {
            ranges.extend(chars::leading_comment_ranges(self.text, self.cst.pos(token)));
        }
        ranges.iter().any(|range| {
            range.pos < position && position < range.end
                || position == range.end && (range.kind == k::SINGLE_LINE_COMMENT_TRIVIA || position == self.text.len())
        })
    }

    /// `findPrecedingToken` of where a token's trivia begins.
    pub(crate) fn before(&mut self, token: NodeId) -> Option<NodeId> {
        let position = self.cst.pos(token);
        self.cst.preceding_token(position, None, false)
    }

    pub(crate) fn contains_preceding_token(&mut self, start: NodeId, container: NodeId) -> bool {
        let position = self.cst.pos(start);
        let mut current = self.cst.parent(start);
        while current != 0 || self.cst.kind(current) == k::SOURCE_FILE {
            if let Some(preceding) = self.cst.preceding_token(position, Some(current), true) {
                return self.cst.pos(container) <= self.cst.pos(preceding) && self.cst.end(preceding) <= self.cst.end(container);
            }
            if self.cst.kind(current) == k::SOURCE_FILE {
                break;
            }
            current = self.cst.parent(current);
        }
        false
    }

    fn matching_token_before(&mut self, token: NodeId, matching: u16) -> Option<NodeId> {
        let kind = self.cst.kind(token);
        let mut current = token;
        let mut remaining = 0;
        loop {
            current = self.before(current)?;
            let found = self.cst.kind(current);
            if found == matching {
                if remaining == 0 {
                    return Some(current);
                }
                remaining -= 1;
            } else if found == kind {
                remaining += 1;
            }
        }
    }

    /// `getPossibleTypeArgumentsInfo`: the name before a `<` the token could be inside of, and the
    /// number of commas passed.
    pub(crate) fn possible_type_arguments(&mut self, token: NodeId) -> Option<(NodeId, usize)> {
        let limit = self.cst.pos(token);
        if !self.text.iter().take(limit + 1).any(|&c| c == u16::from(b'<')) {
            return None;
        }
        let mut current = Some(token);
        let mut remaining = 0usize;
        let mut arguments = 0;
        while let Some(mut token) = current {
            match self.cst.kind(token) {
                k::LESS_THAN_TOKEN => {
                    let mut before = self.before(token);
                    if before.is_some_and(|t| self.cst.kind(t) == k::QUESTION_DOT_TOKEN) {
                        before = before.and_then(|t| self.before(t));
                    }
                    token = before.filter(|&t| self.cst.kind(t) == k::IDENTIFIER)?;
                    if remaining == 0 {
                        return Some((token, arguments));
                    }
                    remaining -= 1;
                }
                k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN => remaining = 3,
                k::GREATER_THAN_GREATER_THAN_TOKEN => remaining = 2,
                k::GREATER_THAN_TOKEN => remaining += 1,
                k::CLOSE_BRACE_TOKEN => token = self.matching_token_before(token, k::OPEN_BRACE_TOKEN)?,
                k::CLOSE_PAREN_TOKEN => token = self.matching_token_before(token, k::OPEN_PAREN_TOKEN)?,
                k::CLOSE_BRACKET_TOKEN => token = self.matching_token_before(token, k::OPEN_BRACKET_TOKEN)?,
                k::COMMA_TOKEN => arguments += 1,
                k::EQUALS_GREATER_THAN_TOKEN
                | k::IDENTIFIER
                | k::STRING_LITERAL
                | k::NUMERIC_LITERAL
                | k::BIG_INT_LITERAL
                | k::TRUE_KEYWORD
                | k::FALSE_KEYWORD
                | k::TYPE_OF_KEYWORD
                | k::EXTENDS_KEYWORD
                | k::KEY_OF_KEYWORD
                | k::DOT_TOKEN
                | k::BAR_TOKEN
                | k::QUESTION_TOKEN
                | k::COLON_TOKEN => {}
                kind => {
                    if !is_type_node_kind(kind) {
                        return None;
                    }
                }
            }
            current = self.before(token);
        }
        None
    }
}

fn is_template_literal_kind(kind: u16) -> bool {
    matches!(kind, k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::TEMPLATE_HEAD | k::TEMPLATE_MIDDLE | k::TEMPLATE_TAIL)
}

pub(crate) fn is_type_node_kind(kind: u16) -> bool {
    (k::TYPE_PREDICATE..=k::IMPORT_TYPE).contains(&kind)
        || matches!(
            kind,
            k::ANY_KEYWORD
                | k::UNKNOWN_KEYWORD
                | k::NUMBER_KEYWORD
                | k::BIG_INT_KEYWORD
                | k::OBJECT_KEYWORD
                | k::BOOLEAN_KEYWORD
                | k::STRING_KEYWORD
                | k::SYMBOL_KEYWORD
                | k::VOID_KEYWORD
                | k::UNDEFINED_KEYWORD
                | k::NEVER_KEYWORD
                | k::INTRINSIC_KEYWORD
                | k::EXPRESSION_WITH_TYPE_ARGUMENTS
        )
}

impl<'p> Checker<'p> {
    pub fn signature_help_at(&mut self, file: usize, position: usize, trigger: Trigger) -> Option<SignatureHelp> {
        self.semantic_diagnostics(file);
        let program = self.program;
        let source = &program.files[file];
        let mut tree = (*source.tree).clone();
        let written = source.tree.nodes.len();
        let mut finder = Finder { cst: Cst::new(&mut tree, &source.text), file: file as u32, written, text: &source.text, tree: &source.tree };
        let start = finder.cst.preceding_token(position, None, false)?;
        let syntactic = trigger == Trigger::CharacterTyped;
        if syntactic && (finder.is_in_string(position, start) || finder.is_in_comment(position)) {
            return None;
        }
        let mut current = start;
        let info = loop {
            let kind = finder.cst.kind(current);
            if kind == k::SOURCE_FILE || trigger != Trigger::Invoked && kind == k::BLOCK {
                return None;
            }
            if let Some(info) = self.contextual_argument_info(&mut finder, current) {
                break info;
            }
            if let Some(info) = self.immediate_argument_info(&mut finder, current, position) {
                break info;
            }
            current = finder.cst.parent(current);
        };

        // The signatures or the generic symbol to show.
        let (candidates, resolved) = match info.invocation {
            Invocation::Call(node) => {
                if syntactic && !self.is_syntactic_owner(&mut finder, start, node) {
                    return self.js_signature_help(file, &info);
                }
                let (resolved, candidates) = self.get_resolved_signature_for_signature_help(node, info.argument_count);
                if candidates.is_empty() {
                    return self.js_signature_help(file, &info);
                }
                (candidates, resolved)
            }
            Invocation::TypeArguments(called) => {
                if syntactic {
                    let identifier = self.kind(called) == k::IDENTIFIER;
                    let container = if identifier { self.parent(called) } else { called };
                    if !finder.contains_preceding_token(start, container.id) {
                        return self.js_signature_help(file, &info);
                    }
                }
                let candidates = self.possible_generic_signatures(called, info.argument_count);
                match candidates.first() {
                    Some(&first) => (candidates, first),
                    None => {
                        let symbol = self.get_symbol_at_location(called);
                        if symbol == 0 {
                            return self.js_signature_help(file, &info);
                        }
                        return self.type_help(symbol, &info, called);
                    }
                }
            }
            Invocation::Contextual { signature, .. } => (vec![signature], signature),
        };

        let (enclosing, symbol) = match info.invocation {
            Invocation::Call(node) => {
                let expression = self.invoked_expression(node);
                (node, self.get_symbol_at_location(expression))
            }
            Invocation::TypeArguments(called) => (called, self.get_symbol_at_location(called)),
            Invocation::Contextual { enclosing, symbol, .. } => (enclosing, symbol),
        };
        let target = if symbol == 0 { Vec::new() } else { self.symbol_to_display_without_arguments(symbol, Node::NONE, 0) };
        Some(self.signature_help_of(&info, candidates, resolved, &target, enclosing))
    }

    fn signature_help_of(
        &mut self,
        info: &ArgumentInfo,
        candidates: Vec<SignatureId>,
        resolved: SignatureId,
        target: &[u16],
        enclosing: Node,
    ) -> SignatureHelp {
        let mut items = Vec::new();
        let mut selected = 0;
        for candidate in candidates {
            let new = self.signature_help_items(candidate, target, info.type_parameter_list, enclosing);
            if candidate == resolved {
                selected = items.len();
                if new.len() > 1 {
                    if let Some(found) = new.iter().position(|i| i.variadic || i.parameters.len() >= info.argument_count) {
                        selected += found;
                    }
                }
            }
            items.extend(new);
        }
        let mut argument_index = info.argument_index as isize;
        if let Some(item) = items.get(selected) {
            if item.variadic {
                let count = item.parameters.len() as isize;
                match item.rest.iter().position(|&rest| rest) {
                    Some(first) if (first as isize) < count - 1 => argument_index = count,
                    _ => argument_index = argument_index.min(count - 1),
                }
            }
        }
        SignatureHelp { selected, argument_index, items }
    }

    /// `createJSSignatureHelpItems`: in JavaScript, any function of the called property's name.
    fn js_signature_help(&mut self, file: usize, info: &ArgumentInfo) -> Option<SignatureHelp> {
        let script_kind = self.program.files[file].tree.script_kind;
        if script_kind != 1 && script_kind != 2 {
            return None;
        }
        let (expression, enclosing) = match info.invocation {
            Invocation::Call(node) => (self.invoked_expression(node), node),
            Invocation::TypeArguments(called) => (called, called),
            Invocation::Contextual { .. } => return None,
        };
        if self.kind(expression) != k::PROPERTY_ACCESS_EXPRESSION {
            return None;
        }
        let name = self.name(expression);
        let wanted = self.text_u16(name).to_vec();
        for other in 0..self.program.files.len() {
            for declaration in self.declarations_named(other as u32, &wanted) {
                let symbol = self.node_symbol(declaration);
                if symbol == 0 {
                    continue;
                }
                let t = self.get_type_of_symbol_at_location(symbol, declaration);
                let signatures = self.get_signatures_of_type(t, false);
                if let Some(&first) = signatures.first() {
                    let mut target_symbol = self.get_symbol_at_location(expression);
                    if target_symbol == 0 {
                        let written = self.signatures[first as usize].declaration;
                        if written.is_some() {
                            target_symbol = self.node_symbol(written);
                        }
                    }
                    let source_file = self.source_file_node(other as u32);
                    let target = if target_symbol == 0 {
                        Vec::new()
                    } else {
                        self.symbol_to_display_without_arguments(target_symbol, source_file, 0)
                    };
                    return Some(self.signature_help_of(info, signatures.to_vec(), first, &target, enclosing));
                }
            }
        }
        None
    }

    /// The declarations `getNamedDeclarations` lists for a name, in its order.
    fn declarations_named(&mut self, file: u32, wanted: &[u16]) -> Vec<Node> {
        let mut found = Vec::new();
        let root = self.source_file_node(file);
        self.collect_named(root, wanted, &mut found);
        found
    }

    fn collect_named(&mut self, node: Node, wanted: &[u16], out: &mut Vec<Node>) {
        let named = |c: &Self, declaration: Node| -> bool {
            let name = if c.kind(declaration) == k::BINARY_EXPRESSION {
                let left = c.child(declaration, F::Left);
                return u::element_or_property_access_name(c.tree(left), left.id).is_some_and(|n| n == wanted);
            } else {
                c.name(declaration)
            };
            let name = if name.is_some() && c.kind(name) == k::COMPUTED_PROPERTY_NAME {
                let expression = c.expression(name);
                if c.kind(expression) == k::PROPERTY_ACCESS_EXPRESSION { c.name(expression) } else { expression }
            } else {
                name
            };
            name.is_some()
                && matches!(
                    c.kind(name),
                    k::IDENTIFIER | k::PRIVATE_IDENTIFIER | k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL
                )
                && c.text_u16(name) == wanted
        };
        match self.kind(node) {
            k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::METHOD_DECLARATION | k::METHOD_SIGNATURE => {
                if named(self, node) {
                    let previous = out.last().copied();
                    match previous {
                        Some(last) if self.parent(node) == self.parent(last) && self.node_symbol(node) == self.node_symbol(last) => {
                            if self.body(node).is_some() && self.body(last).is_none() {
                                *out.last_mut().expect("a declaration") = node;
                            }
                        }
                        _ => out.push(node),
                    }
                }
            }
            k::CLASS_DECLARATION
            | k::CLASS_EXPRESSION
            | k::INTERFACE_DECLARATION
            | k::TYPE_ALIAS_DECLARATION
            | k::ENUM_DECLARATION
            | k::MODULE_DECLARATION
            | k::IMPORT_EQUALS_DECLARATION
            | k::EXPORT_SPECIFIER
            | k::IMPORT_SPECIFIER
            | k::IMPORT_CLAUSE
            | k::NAMESPACE_IMPORT
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::TYPE_LITERAL => {
                if named(self, node) {
                    out.push(node);
                }
            }
            k::PARAMETER if !self.has_modifier(node, mf::PARAMETER_PROPERTY_MODIFIER) => return,
            k::PARAMETER | k::VARIABLE_DECLARATION | k::BINDING_ELEMENT => {
                let name = self.name(node);
                if name.is_some() && matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
                    for child in self.children(name) {
                        self.collect_named(child, wanted, out);
                    }
                    return;
                }
                let initializer = self.initializer(node);
                if initializer.is_some() {
                    self.collect_named(initializer, wanted, out);
                }
                if named(self, node) {
                    out.push(node);
                }
                return;
            }
            k::ENUM_MEMBER | k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE => {
                if named(self, node) {
                    out.push(node);
                }
                return;
            }
            k::BINARY_EXPRESSION => {
                if u::assignment_declaration_kind(self.tree(node), node.id) != u::assignment::NONE && named(self, node) {
                    out.push(node);
                }
            }
            _ => {}
        }
        for child in self.children(node) {
            self.collect_named(child, wanted, out);
        }
    }

    fn signature_help_items(&mut self, signature: SignatureId, target: &[u16], type_arguments: bool, enclosing: Node) -> Vec<Item> {
        let returned = self.help_return_type(signature, enclosing);
        let documentation = self.signature_documentation(signature);
        let mut items = Vec::new();
        if type_arguments {
            let generic = match self.signatures[signature as usize].target {
                0 => signature,
                target => target,
            };
            let parameters = self.signatures[generic as usize].type_parameters.clone().unwrap_or_else(empty_list);
            let parameters: Vec<ParameterHelp> = parameters.iter().map(|&p| self.type_parameter_help(p, enclosing)).collect();
            let this_parameter = self.help_this_parameter(signature, enclosing).map(|p| p.label);
            for list in self.help_parameter_lists(signature, enclosing) {
                let labels: Vec<Vec<u16>> = this_parameter.iter().cloned().chain(list.into_iter().map(|p| p.label)).collect();
                let mut prefix = target.to_vec();
                prefix.push(u16::from(b'<'));
                let mut suffix = utf16(">(");
                for (i, label) in labels.iter().enumerate() {
                    if i > 0 {
                        suffix.extend(utf16(", "));
                    }
                    suffix.extend_from_slice(label);
                }
                suffix.push(u16::from(b')'));
                suffix.extend_from_slice(&returned);
                items.push(Item {
                    prefix,
                    suffix,
                    documentation: documentation.clone(),
                    rest: vec![false; parameters.len()],
                    parameters: parameters
                        .iter()
                        .map(|p| ParameterHelp { label: p.label.clone(), documentation: p.documentation.clone() })
                        .collect(),
                    variadic: false,
                });
            }
            return items;
        }
        let mut head = target.to_vec();
        let type_parameters = self.signatures[signature as usize].type_parameters.clone().unwrap_or_else(empty_list);
        if !type_parameters.is_empty() {
            head.push(u16::from(b'<'));
            for (i, &parameter) in type_parameters.iter().enumerate() {
                if i > 0 {
                    head.extend(utf16(", "));
                }
                head.extend(self.help_type_parameter(parameter, enclosing));
            }
            head.push(u16::from(b'>'));
        }
        head.push(u16::from(b'('));
        let lists = self.help_parameter_lists(signature, enclosing);
        let has_rest = self.has_effective_rest_parameter(signature);
        let single = lists.len() == 1;
        for list in lists {
            let variadic = has_rest && (single || list.last().is_some_and(|p| p.rest));
            let rest = list.iter().map(|p| p.rest).collect();
            let parameters = list
                .into_iter()
                .map(|p| {
                    let documentation = if p.symbol != 0 { self.symbol_documentation(p.symbol) } else { Vec::new() };
                    ParameterHelp { label: p.label, documentation }
                })
                .collect();
            let mut suffix = utf16(")");
            suffix.extend_from_slice(&returned);
            items.push(Item { prefix: head.clone(), suffix, documentation: documentation.clone(), parameters, variadic, rest });
        }
        items
    }

    fn type_parameter_help(&mut self, parameter: TypeId, enclosing: Node) -> ParameterHelp {
        let label = self.help_type_parameter(parameter, enclosing);
        let symbol = self.ty(parameter).symbol;
        let documentation = if symbol != 0 { self.symbol_documentation(symbol) } else { Vec::new() };
        ParameterHelp { label, documentation }
    }

    /// The help for the type arguments of a generic class, interface or type alias.
    fn type_help(&mut self, symbol: SymbolId, info: &ArgumentInfo, enclosing: Node) -> Option<SignatureHelp> {
        let type_parameters = self.get_local_type_parameters_of_class_or_interface_or_type_alias(symbol)?;
        let mut prefix = self.symbol_to_display(symbol, Node::NONE, 0);
        prefix.push(u16::from(b'<'));
        let parameters: Vec<ParameterHelp> = type_parameters.iter().map(|&p| self.type_parameter_help(p, enclosing)).collect();
        let documentation = self.symbol_documentation(symbol);
        let rest = vec![false; parameters.len()];
        let item = Item { prefix, suffix: utf16(">"), documentation, parameters, variadic: false, rest };
        Some(SignatureHelp { selected: 0, argument_index: info.argument_index as isize, items: vec![item] })
    }

    pub(crate) fn possible_generic_signatures(&mut self, called: Node, count: usize) -> Vec<SignatureId> {
        let mut t = self.get_type_of_node(called);
        let parent = self.parent(called);
        if u::is_optional_chain(self.tree(parent), parent.id) {
            t = if u::is_optional_chain_root(self.tree(parent), parent.id) {
                self.get_non_nullable_type(t)
            } else {
                self.remove_optional_type_marker(t)
            };
        }
        let construct = self.kind(parent) == k::NEW_EXPRESSION;
        let apparent = self.get_apparent_type(t);
        let signatures = self.get_signatures_of_type(apparent, construct).to_vec();
        signatures
            .into_iter()
            .filter(|&s| self.signatures[s as usize].type_parameters.as_ref().is_some_and(|p| !p.is_empty() && p.len() >= count))
            .collect()
    }

    fn is_syntactic_owner(&mut self, finder: &mut Finder, start: NodeId, node: Node) -> bool {
        if !matches!(self.kind(node), k::CALL_EXPRESSION | k::NEW_EXPRESSION) {
            return false;
        }
        match finder.cst.kind(start) {
            k::OPEN_PAREN_TOKEN => finder.cst.children(node.id).contains(&start),
            k::COMMA_TOKEN => finder.cst.containing_list(start).is_some_and(|list| finder.cst.children(node.id).contains(&list)),
            k::LESS_THAN_TOKEN => {
                let expression = self.expression(node);
                finder.contains_preceding_token(start, expression.id)
            }
            _ => false,
        }
    }

    /// The list the node is in or opens, and which argument the node is.
    fn argument_list(&mut self, finder: &mut Finder, node: NodeId) -> Option<(NodeId, usize)> {
        if matches!(finder.cst.kind(node), k::LESS_THAN_TOKEN | k::OPEN_PAREN_TOKEN) {
            let parent = finder.cst.parent(node);
            let children = finder.cst.children(parent);
            let index = children.iter().position(|&c| c == node)?;
            return children.get(index + 1).map(|&list| (list, 0));
        }
        let list = finder.cst.containing_list(node)?;
        let index = self.argument_index_or_count(finder, list, Some(node));
        Some((list, index))
    }

    fn argument_index_or_count(&mut self, finder: &mut Finder, list: NodeId, node: Option<NodeId>) -> usize {
        let children = finder.cst.children(list);
        let mut index = 0;
        let mut skip_comma = false;
        for &child in children.iter() {
            let kind = finder.cst.kind(child);
            if Some(child) == node {
                if !skip_comma && kind == k::COMMA_TOKEN {
                    index += 1;
                }
                return index;
            }
            if kind == k::SPREAD_ELEMENT {
                let spread = finder.node(child);
                index += self.spread_element_count(spread);
                skip_comma = true;
                continue;
            }
            if kind != k::COMMA_TOKEN {
                index += 1;
                skip_comma = true;
                continue;
            }
            if skip_comma {
                skip_comma = false;
                continue;
            }
            index += 1;
        }
        if node.is_some() {
            return index;
        }
        let trailing = children.last().is_some_and(|&c| finder.cst.kind(c) == k::COMMA_TOKEN);
        index + usize::from(trailing)
    }

    fn spread_element_count(&mut self, node: Node) -> usize {
        let expression = self.expression(node);
        let t = self.get_type_of_node(expression);
        if !self.is_tuple_type(t) {
            return 0;
        }
        let flags = self.tuple_element_flags(t);
        let fixed = flags.iter().take_while(|&&f| f & ef::VARIABLE == 0).count();
        if fixed == 0 {
            return 0;
        }
        flags.iter().position(|&f| f & ef::REQUIRED == 0).unwrap_or(fixed)
    }

    pub(crate) fn immediate_argument_info(&mut self, finder: &mut Finder, node: NodeId, position: usize) -> Option<ArgumentInfo> {
        let parent = finder.cst.parent(node);
        let parent_kind = finder.cst.kind(parent);
        let kind = finder.cst.kind(node);
        let grandparent = finder.cst.parent(parent);
        if matches!(parent_kind, k::CALL_EXPRESSION | k::NEW_EXPRESSION) {
            let (list, argument_index) = self.argument_list(finder, node)?;
            let argument_count = self.argument_index_or_count(finder, list, None);
            let call = finder.node(parent);
            let type_parameter_list =
                self.list_info(call, F::TypeArguments).is_some_and(|(pos, _, _)| pos == finder.cst.pos(list));
            Some(ArgumentInfo { invocation: Invocation::Call(call), type_parameter_list, argument_index, argument_count })
        } else if kind == k::NO_SUBSTITUTION_TEMPLATE_LITERAL && parent_kind == k::TAGGED_TEMPLATE_EXPRESSION {
            if !finder.is_inside_template_literal(node, position) {
                return None;
            }
            Some(self.template_argument_info(finder.node(parent), 0))
        } else if kind == k::TEMPLATE_HEAD && finder.cst.kind(grandparent) == k::TAGGED_TEMPLATE_EXPRESSION {
            let index = if finder.is_inside_template_literal(node, position) { 0 } else { 1 };
            Some(self.template_argument_info(finder.node(grandparent), index))
        } else if parent_kind == k::TEMPLATE_SPAN && finder.cst.kind(finder.cst.parent(grandparent)) == k::TAGGED_TEMPLATE_EXPRESSION {
            let inside = finder.is_inside_template_literal(node, position);
            if kind == k::TEMPLATE_TAIL && !inside {
                return None;
            }
            let tagged = finder.node(finder.cst.parent(grandparent));
            let template = finder.node(grandparent);
            let span = self.elements(template, F::TemplateSpans).iter().position(|&s| s.id == parent)?;
            let index = if is_template_literal_kind(kind) {
                if inside {
                    0
                } else {
                    span + 2
                }
            } else {
                span + 1
            };
            Some(self.template_argument_info(tagged, index))
        } else if matches!(parent_kind, k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT) {
            let invocation = Invocation::Call(finder.node(parent));
            Some(ArgumentInfo { invocation, type_parameter_list: false, argument_index: 0, argument_count: 1 })
        } else {
            let (called, arguments) = finder.possible_type_arguments(node)?;
            let called = finder.written_node(called);
            // The type parameter list of a declaration.
            if self.is_declaration_name_node(called) {
                return None;
            }
            let invocation = Invocation::TypeArguments(called);
            Some(ArgumentInfo { invocation, type_parameter_list: true, argument_index: arguments, argument_count: arguments + 1 })
        }
    }

    fn template_argument_info(&mut self, tagged: Node, argument_index: usize) -> ArgumentInfo {
        let template = self.child(tagged, F::Template);
        let argument_count = if self.kind(template) == k::TEMPLATE_EXPRESSION {
            self.elements(template, F::TemplateSpans).len() + 1
        } else {
            1
        };
        ArgumentInfo { invocation: Invocation::Call(tagged), type_parameter_list: false, argument_index, argument_count }
    }

    /// Inside the parameters of a function written where a signature is expected.
    fn contextual_argument_info(&mut self, finder: &mut Finder, start: NodeId) -> Option<ArgumentInfo> {
        let node = match finder.cst.kind(start) {
            k::OPEN_PAREN_TOKEN | k::COMMA_TOKEN => start,
            _ => {
                let mut current = finder.cst.parent(start);
                loop {
                    match finder.cst.kind(current) {
                        k::PARAMETER => break current,
                        k::BINDING_ELEMENT | k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN => {
                            current = finder.cst.parent(current);
                        }
                        _ => return None,
                    }
                }
            }
        };
        let parent = finder.cst.parent(node);
        let (contextual, argument_index, argument_count) = match finder.cst.kind(parent) {
            k::PARENTHESIZED_EXPRESSION | k::METHOD_DECLARATION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION => {
                let (list, argument_index) = self.argument_list(finder, node)?;
                let argument_count = self.argument_index_or_count(finder, list, None);
                let parent = finder.node(parent);
                let contextual = if self.kind(parent) == k::METHOD_DECLARATION {
                    let object = self.parent(parent);
                    if self.kind(object) != k::OBJECT_LITERAL_EXPRESSION {
                        return None;
                    }
                    self.get_contextual_type_for_object_literal_element(parent, 0)
                } else {
                    self.get_contextual_type(parent, 0)
                };
                (contextual?, argument_index, argument_count)
            }
            k::BINARY_EXPRESSION => {
                let binary = finder.node(parent);
                let mut highest = binary;
                while self.kind(self.parent(highest)) == k::BINARY_EXPRESSION {
                    highest = self.parent(highest);
                }
                let contextual = self.get_contextual_type(highest, 0)?;
                let argument_index =
                    if finder.cst.kind(node) == k::OPEN_PAREN_TOKEN { 0 } else { self.binary_parameter_count(binary) - 1 };
                (contextual, argument_index, self.binary_parameter_count(highest))
            }
            _ => return None,
        };
        let non_nullable = self.get_non_nullable_type(contextual);
        let symbol = self.ty(non_nullable).symbol;
        if symbol == 0 {
            return None;
        }
        let apparent = self.get_apparent_type(non_nullable);
        let signature = self.get_signatures_of_type(apparent, false).last().copied()?;
        let symbol = self.better_symbol(symbol);
        let invocation = Invocation::Contextual { signature, enclosing: finder.written_node(start), symbol };
        Some(ArgumentInfo { invocation, type_parameter_list: false, argument_index, argument_count })
    }

    fn binary_parameter_count(&self, binary: Node) -> usize {
        let left = self.child(binary, F::Left);
        if self.kind(left) == k::BINARY_EXPRESSION {
            self.binary_parameter_count(left) + 1
        } else {
            2
        }
    }

    /// The type alias a function type was written under, for a name better than `__type`.
    fn better_symbol(&mut self, symbol: SymbolId) -> SymbolId {
        if self.atoms.get(self.symbol(symbol).name) != utf16("__type").as_slice() {
            return symbol;
        }
        let declarations = self.symbol(symbol).declarations.to_vec();
        for declaration in declarations {
            if self.kind(declaration) == k::FUNCTION_TYPE {
                let parent = self.parent(declaration);
                let found = self.node_symbol(parent);
                if found != 0 {
                    return found;
                }
            }
        }
        symbol
    }
}
