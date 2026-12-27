//! Hover: `getQuickInfoAtPosition`, its symbol display parts as text, and the doc comments.

use ferroedit_ts_services::cst::Cst;
use ferroedit_ts_syntax::ast::{flags, Atom};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::scanner::number_to_string;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::Checker;
use crate::generated::flags::{
    check_flags as cf, modifier_flags as mf, object_flags as of, symbol_flags as sf, type_flags as tf, type_format_flags as tff,
};

/// What TypeScript's service says about a name under the pointer.
#[derive(Debug, Default)]
pub struct QuickInfo {
    pub kind: &'static str,
    pub kind_modifiers: String,
    pub start: u32,
    pub length: u32,
    pub display: Vec<u16>,
    pub documentation: Vec<u16>,
    pub tags: Vec<Tag>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Tag {
    pub name: Vec<u16>,
    /// The display parts of the tag's text, if it has any.
    pub text: Option<Vec<Vec<u16>>>,
}

pub(crate) mod meaning {
    pub const VALUE: u32 = 1;
    pub const TYPE: u32 = 2;
    pub const NAMESPACE: u32 = 4;
    pub const ALL: u32 = 7;
}

/// The name or keyword at a position: the node itself, or for a keyword the node it is part of.
pub(crate) struct Touched {
    pub node: Node,
    pub keyword: Option<u16>,
    pub start: u32,
    pub end: u32,
}

/// The display being built and what was learned on the way.
#[derive(Default)]
struct Display {
    parts: Vec<u16>,
    documentation: Vec<u16>,
    tags: Vec<Tag>,
    kind: &'static str,
    /// The file whose names the display is written for.
    file: u32,
}

impl Display {
    fn text(&mut self, text: &str) {
        self.parts.extend(utf16(text));
    }
}

impl<'p> Checker<'p> {
    /// `getTouchingPropertyName`: the name or keyword at a position.
    pub(crate) fn touched_name(&mut self, file: usize, position: usize) -> Option<Touched> {
        let source = &self.program.files[file];
        let mut tree = (*source.tree).clone();
        let written = source.tree.nodes.len();
        let mut cst = Cst::new(&mut tree, &source.text);
        let mut id = cst.touching_property_name(position);
        if id == cst.root() {
            return None;
        }
        let (start, end) = (cst.start(id) as u32, cst.end(id) as u32);
        // A keyword made for the lookup stands for the node around it.
        let mut keyword = None;
        if id as usize >= written {
            keyword = Some(cst.kind(id));
            while id as usize >= written {
                id = cst.parent(id);
            }
        }
        Some(Touched { node: Node { file: file as u32, id }, keyword, start, end })
    }

    pub fn quick_info_at(&mut self, file: usize, position: usize) -> Option<QuickInfo> {
        self.semantic_diagnostics(file);
        let Touched { node, keyword, start, end } = self.touched_name(file, position)?;
        let mut constructor = None;
        match keyword {
            None => {}
            Some(k::CONSTRUCTOR_KEYWORD) => constructor = Some((start, end - start)),
            // `this` written as a type.
            Some(k::THIS_KEYWORD) if self.kind(node) == k::THIS_TYPE => {
                let symbol = self.get_symbol_at_location(node);
                if symbol == 0 {
                    return None;
                }
                let kind_modifiers = self.symbol_modifiers(symbol);
                let display = utf16("this");
                let length = end - start;
                return Some(QuickInfo { kind: "primitive type", kind_modifiers, start, length, display, ..Default::default() });
            }
            // `new` stands for what it constructs.
            Some(k::NEW_KEYWORD) if self.kind(node) == k::NEW_EXPRESSION => {
                let callee = self.expression(node);
                return self.quick_info(callee, None, None);
            }
            Some(keyword) => {
                let symbol = self.symbol_at_keyword(node, keyword);
                if symbol == 0 {
                    return None;
                }
                return self.quick_info(node, Some((start, end - start)), Some(symbol));
            }
        }
        self.at_constructor_keyword = constructor.is_some();
        // The `constructor` keyword stands for its class.
        let class = constructor.map(|_| {
            let class = self.parent(node);
            self.get_symbol_of_declaration(class)
        });
        let info = self.quick_info(node, constructor, class);
        self.at_constructor_keyword = false;
        info
    }

    /// `keyword` is the span of a keyword that stands for `node`, and `found` what it names.
    fn quick_info(&mut self, node: Node, keyword: Option<(u32, u32)>, found: Option<SymbolId>) -> Option<QuickInfo> {
        let node = if keyword.is_some() { node } else { self.node_for_quick_info(node) };
        let start = u::token_pos_of_node(self.tree(node), self.source(node), node.id) as u32;
        let (start, length) = keyword.unwrap_or((start, self.end(node) - start));
        let enclosing = self.container_node(node);
        let symbol = match found {
            Some(symbol) => symbol,
            None => self.symbol_for_quick_info(node),
        };
        if symbol == 0 || symbol == self.unknown_symbol {
            if !self.should_get_type(node) {
                return None;
            }
            let t = self.get_type_of_node(node);
            let display = self.type_to_display(t, enclosing, 0);
            let type_symbol = self.ty(t).symbol;
            let (documentation, tags) = if type_symbol != 0 {
                (self.symbol_documentation(type_symbol), self.symbol_tags(type_symbol))
            } else {
                Default::default()
            };
            return Some(QuickInfo { kind: "", kind_modifiers: String::new(), start, length, display, documentation, tags });
        }
        let semantic = if keyword.is_some() { meaning::VALUE } else { self.meaning_from_location(node) };
        let mut display = self.symbol_display(symbol, enclosing, node, None, semantic, 0);
        let kind_modifiers = self.symbol_modifiers(symbol);
        Some(QuickInfo {
            kind: display.kind,
            kind_modifiers,
            start,
            length,
            display: std::mem::take(&mut display.parts),
            documentation: display.documentation,
            tags: display.tags,
        })
    }

    fn node_for_quick_info(&self, node: Node) -> Node {
        let parent = self.parent(node);
        match self.kind(parent) {
            k::NEW_EXPRESSION if self.pos(node) == self.pos(parent) => self.expression(parent),
            k::NAMED_TUPLE_MEMBER if self.pos(node) == self.pos(parent) => parent,
            k::META_PROPERTY
                if self.tree(parent).node(parent.id).aux == u32::from(k::IMPORT_KEYWORD)
                    && self.name(parent) == node
                    && self.atoms.get(self.text(node)) == utf16("meta").as_slice() =>
            {
                parent
            }
            k::JSX_NAMESPACED_NAME => parent,
            _ => node,
        }
    }

    /// `getContainerNode`
    pub(crate) fn container_node(&self, mut node: Node) -> Node {
        loop {
            node = self.parent(node);
            if node.is_none() {
                return Node::NONE;
            }
            if matches!(
                self.kind(node),
                k::SOURCE_FILE
                    | k::METHOD_DECLARATION
                    | k::METHOD_SIGNATURE
                    | k::FUNCTION_DECLARATION
                    | k::FUNCTION_EXPRESSION
                    | k::GET_ACCESSOR
                    | k::SET_ACCESSOR
                    | k::CLASS_DECLARATION
                    | k::INTERFACE_DECLARATION
                    | k::ENUM_DECLARATION
                    | k::MODULE_DECLARATION
            ) {
                return node;
            }
        }
    }

    fn should_get_type(&mut self, node: Node) -> bool {
        match self.kind(node) {
            k::IDENTIFIER => {
                let parent = self.parent(node);
                if self.node_flags(node) & flags::JSDOC != 0
                    && !self.is_in_js_file(node)
                    && ((self.kind(parent) == k::PROPERTY_DECLARATION && self.name(parent) == node)
                        || self.find_ancestor(node, |c, n| c.kind(n) == k::PARAMETER).is_some())
                {
                    return false;
                }
                let is_label = matches!(self.kind(parent), k::LABELED_STATEMENT | k::BREAK_STATEMENT | k::CONTINUE_STATEMENT)
                    && self.child(parent, F::Label) == node;
                let is_tag_name = (k::JS_DOC_TAG..=k::JS_DOC_IMPORT_TAG).contains(&self.kind(parent))
                    && self.child(parent, F::TagName) == node;
                !is_label && !is_tag_name && !self.is_const_type_reference(parent)
            }
            k::PROPERTY_ACCESS_EXPRESSION | k::QUALIFIED_NAME => true,
            k::THIS_KEYWORD | k::THIS_TYPE | k::SUPER_KEYWORD | k::NAMED_TUPLE_MEMBER => true,
            k::META_PROPERTY => self.tree(node).node(node.id).aux == u32::from(k::IMPORT_KEYWORD),
            _ => false,
        }
    }

    /// `getSymbolAtLocationForQuickInfo`: a property of an object literal is the contextual type's.
    fn symbol_for_quick_info(&mut self, node: Node) -> SymbolId {
        let element = self.containing_object_literal_element(node);
        if element.is_some() {
            let literal = self.parent(element);
            if let Some(contextual) = self.get_contextual_type(literal, 0) {
                let properties = self.property_symbols_from_contextual_type(element, contextual);
                if properties.len() == 1 {
                    return properties[0];
                }
            }
        }
        self.get_symbol_at_location(node)
    }

    pub(crate) fn containing_object_literal_element(&self, node: Node) -> Node {
        let parent = self.parent(node);
        let element = |c: &Self, n: Node| {
            matches!(
                c.kind(n),
                k::PROPERTY_ASSIGNMENT
                    | k::SHORTHAND_PROPERTY_ASSIGNMENT
                    | k::METHOD_DECLARATION
                    | k::GET_ACCESSOR
                    | k::SET_ACCESSOR
                    | k::JSX_ATTRIBUTE
            )
        };
        let in_literal = |c: &Self, n: Node| matches!(c.kind(c.parent(n)), k::OBJECT_LITERAL_EXPRESSION | k::JSX_ATTRIBUTES);
        match self.kind(node) {
            k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL if self.kind(parent) == k::COMPUTED_PROPERTY_NAME => {
                let outer = self.parent(parent);
                if element(self, outer) && in_literal(self, outer) {
                    return outer;
                }
                Node::NONE
            }
            k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::IDENTIFIER | k::JSX_NAMESPACED_NAME => {
                if element(self, parent) && in_literal(self, parent) && self.name(parent) == node {
                    parent
                } else {
                    Node::NONE
                }
            }
            _ => Node::NONE,
        }
    }

    pub(crate) fn property_symbols_from_contextual_type(&mut self, element: Node, contextual: TypeId) -> Vec<SymbolId> {
        self.property_symbols_from_contextual_type_ex(element, contextual, false)
    }

    /// With `union_symbol`, a property every member of a union has is the union's own.
    pub(crate) fn property_symbols_from_contextual_type_ex(&mut self, element: Node, contextual: TypeId, union_symbol: bool) -> Vec<SymbolId> {
        let name = self.name(element);
        let Some(name) = self.get_property_name_for_property_name_node(name) else { return Vec::new() };
        if self.ty(contextual).flags & tf::UNION == 0 {
            let property = self.get_property_of_type(contextual, name);
            return if property != 0 { vec![property] } else { Vec::new() };
        }
        let types = self.types_of(contextual);
        let literal = self.parent(element);
        let filtered = matches!(self.kind(literal), k::OBJECT_LITERAL_EXPRESSION | k::JSX_ATTRIBUTES);
        let mut kept = Vec::new();
        for &t in &types {
            if !filtered || !self.is_invalid_due_to_discriminant(t, literal) {
                kept.push(t);
            }
        }
        let mut found: Vec<SymbolId> = Vec::new();
        let mut members_with_it = 0;
        for &t in &kept {
            let property = self.get_property_of_type(t, name);
            if property != 0 {
                members_with_it += 1;
                if !found.contains(&property) {
                    found.push(property);
                }
            }
        }
        if union_symbol && (members_with_it == 0 || members_with_it == types.len()) {
            let property = self.get_property_of_type(contextual, name);
            if property != 0 {
                return vec![property];
            }
        }
        if kept.is_empty() && found.is_empty() {
            return types.into_iter().map(|t| self.get_property_of_type(t, name)).filter(|&p| p != 0).collect();
        }
        found
    }

    /// `isTypeInvalidDueToUnionDiscriminant`
    fn is_invalid_due_to_discriminant(&mut self, contextual: TypeId, literal: Node) -> bool {
        for property in self.elements(literal, F::Properties) {
            let name = self.name(property);
            if name.is_none() {
                continue;
            }
            let Some(name) = self.get_property_name_for_property_name_node(name) else { continue };
            let Some(expected) = self.get_type_of_property_of_type(contextual, name) else { continue };
            if !self.is_literal_type(expected) {
                continue;
            }
            let actual = self.get_type_of_node(property);
            if !self.is_type_assignable_to(actual, expected) {
                return true;
            }
        }
        false
    }

    /// `getMeaningFromLocation`
    pub(crate) fn meaning_from_location(&mut self, node: Node) -> u32 {
        let parent = self.parent(node);
        if matches!(self.kind(node), k::SOURCE_FILE) {
            return meaning::VALUE;
        }
        let parent_kind = self.kind(parent);
        if matches!(
            parent_kind,
            k::EXPORT_ASSIGNMENT | k::EXPORT_SPECIFIER | k::EXTERNAL_MODULE_REFERENCE | k::IMPORT_SPECIFIER | k::IMPORT_CLAUSE
        ) || (parent_kind == k::IMPORT_EQUALS_DECLARATION && self.name(parent) == node)
        {
            return meaning::ALL;
        }
        // The right side of `import a = b.c`.
        let mut outer = node;
        while self.kind(self.parent(outer)) == k::QUALIFIED_NAME {
            outer = self.parent(outer);
        }
        let above = self.parent(outer);
        if self.kind(above) == k::IMPORT_EQUALS_DECLARATION && self.child(above, F::ModuleReference) == outer {
            let name = if self.kind(node) == k::QUALIFIED_NAME {
                node
            } else if self.kind(parent) == k::QUALIFIED_NAME && self.child(parent, F::Right) == node {
                parent
            } else {
                Node::NONE
            };
            return if name.is_some() && self.kind(self.parent(name)) == k::IMPORT_EQUALS_DECLARATION {
                meaning::ALL
            } else {
                meaning::NAMESPACE
            };
        }
        if self.is_declaration_name_node(node) {
            return self.meaning_from_declaration(parent);
        }
        let in_js_doc_reference = matches!(self.kind(node), k::IDENTIFIER | k::QUALIFIED_NAME)
            && self
                .find_ancestor(node, |c, n| {
                    matches!(
                        c.kind(n),
                        k::JS_DOC_LINK | k::JS_DOC_LINK_CODE | k::JS_DOC_LINK_PLAIN | k::JS_DOC_NAME_REFERENCE | k::JS_DOC_MEMBER_NAME
                    )
                })
                .is_some();
        if in_js_doc_reference {
            return meaning::ALL;
        }
        let right_side = (parent_kind == k::QUALIFIED_NAME && self.child(parent, F::Right) == node)
            || (parent_kind == k::PROPERTY_ACCESS_EXPRESSION && self.name(parent) == node);
        let reference = if right_side { parent } else { node };
        let import = self.parent(reference);
        if (self.kind(import) == k::IMPORT_TYPE && self.tree(import).node(import.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_OF == 0)
            || self.kind(self.parent(reference)) == k::TYPE_REFERENCE
            || (self.kind(self.parent(reference)) == k::EXPRESSION_WITH_TYPE_ARGUMENTS && u::is_part_of_type_node(self.tree(node), self.parent(reference).id))
            || (self.kind(reference) == k::THIS_KEYWORD && !u::is_expression_node(self.tree(node), reference.id))
            || self.kind(reference) == k::THIS_TYPE
        {
            return meaning::TYPE;
        }
        // A namespace in a qualified name or property access that ends at a type.
        let mut root = node;
        let mut last = true;
        if self.kind(self.parent(root)) == k::QUALIFIED_NAME {
            while self.kind(self.parent(root)) == k::QUALIFIED_NAME {
                root = self.parent(root);
            }
            last = self.child(root, F::Right) == node;
            if self.kind(self.parent(root)) == k::TYPE_REFERENCE && !last {
                return meaning::NAMESPACE;
            }
        }
        if self.kind(self.parent(node)) == k::PROPERTY_ACCESS_EXPRESSION {
            let mut root = node;
            while self.kind(self.parent(root)) == k::PROPERTY_ACCESS_EXPRESSION {
                root = self.parent(root);
            }
            last = self.name(root) == node;
            let heritage = self.parent(root);
            if !last
                && self.kind(heritage) == k::EXPRESSION_WITH_TYPE_ARGUMENTS
                && self.kind(self.parent(heritage)) == k::HERITAGE_CLAUSE
            {
                let clause = self.parent(heritage);
                let declaration = self.kind(self.parent(clause));
                let token = self.tree(clause).node(clause.id).aux as u16;
                if (declaration == k::CLASS_DECLARATION && token == k::IMPLEMENTS_KEYWORD)
                    || (declaration == k::INTERFACE_DECLARATION && token == k::EXTENDS_KEYWORD)
                {
                    return meaning::NAMESPACE;
                }
            }
        }
        if self.kind(parent) == k::LITERAL_TYPE {
            return meaning::TYPE | meaning::VALUE;
        }
        meaning::VALUE
    }

    pub(crate) fn meaning_from_declaration(&mut self, node: Node) -> u32 {
        match self.kind(node) {
            k::VARIABLE_DECLARATION
                if self.is_in_js_file(node)
                    && u::js_doc_tags(self.tree(node), node.id).into_iter().any(|t| self.tree(node).kind(t) == k::JS_DOC_ENUM_TAG) =>
            {
                meaning::ALL
            }
            k::JS_DOC_TYPEDEF_TAG => {
                if self.name(node).is_none() {
                    meaning::VALUE | meaning::TYPE
                } else {
                    meaning::TYPE
                }
            }
            k::VARIABLE_DECLARATION
            | k::PARAMETER
            | k::BINDING_ELEMENT
            | k::PROPERTY_DECLARATION
            | k::PROPERTY_SIGNATURE
            | k::PROPERTY_ASSIGNMENT
            | k::SHORTHAND_PROPERTY_ASSIGNMENT
            | k::METHOD_DECLARATION
            | k::METHOD_SIGNATURE
            | k::CONSTRUCTOR
            | k::GET_ACCESSOR
            | k::SET_ACCESSOR
            | k::FUNCTION_DECLARATION
            | k::FUNCTION_EXPRESSION
            | k::ARROW_FUNCTION
            | k::CATCH_CLAUSE
            | k::JSX_ATTRIBUTE => meaning::VALUE,
            k::TYPE_PARAMETER | k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION | k::TYPE_LITERAL => meaning::TYPE,
            k::ENUM_MEMBER | k::CLASS_DECLARATION => meaning::VALUE | meaning::TYPE,
            k::MODULE_DECLARATION => {
                if self.is_ambient_module(node) || ferroedit_ts_binder::module_instance_state(self.tree(node), node.id) == 1 {
                    meaning::NAMESPACE | meaning::VALUE
                } else {
                    meaning::NAMESPACE
                }
            }
            k::SOURCE_FILE => meaning::NAMESPACE | meaning::VALUE,
            _ => meaning::ALL,
        }
    }

    pub(crate) fn combined_local_and_export_flags(&self, symbol: SymbolId) -> u32 {
        let data = self.symbol(symbol);
        let export = if data.export_symbol != 0 { self.symbol(data.export_symbol).flags } else { 0 };
        data.flags | export
    }

    fn is_this_expression_location(&self, node: Node) -> bool {
        (self.kind(node) == k::THIS_KEYWORD && u::is_in_expression_context(self.tree(node), node.id)) || self.is_this_in_type_query(node)
    }

    pub(crate) fn root_symbols(&mut self, symbol: SymbolId) -> Vec<SymbolId> {
        let data = self.symbol(symbol);
        let roots: Option<Vec<SymbolId>> = if data.check_flags & cf::SYNTHETIC != 0 {
            let name = data.name;
            let containing = self.links(symbol).containing_type;
            containing.map(|containing| {
                let types = self.types_of(containing);
                types.into_iter().map(|t| self.get_property_of_type(t, name)).filter(|&p| p != 0).collect()
            })
        } else if data.flags & sf::TRANSIENT != 0 {
            let (left, right, origin) = {
                let links = self.links(symbol);
                (links.left_spread, links.right_spread, links.synthetic_origin)
            };
            if left != 0 {
                Some(vec![left, right])
            } else if origin != 0 {
                Some(vec![origin])
            } else {
                let mut target = 0;
                let mut next = symbol;
                while self.links(next).target != 0 {
                    next = self.links(next).target;
                    target = next;
                }
                (target != 0).then(|| vec![target])
            }
        } else {
            None
        };
        match roots {
            Some(roots) => roots.into_iter().flat_map(|r| self.root_symbols(r)).collect(),
            None => vec![symbol],
        }
    }

    fn is_local_variable_or_function(&self, symbol: SymbolId) -> bool {
        if self.symbol(symbol).parent != 0 {
            return false;
        }
        for &declaration in &self.symbol(symbol).declarations {
            let kind = self.kind(declaration);
            if kind == k::FUNCTION_EXPRESSION {
                return true;
            }
            if kind != k::VARIABLE_DECLARATION && kind != k::FUNCTION_DECLARATION {
                continue;
            }
            let mut parent = self.parent(declaration);
            let mut local = true;
            while parent.is_some() && !(self.kind(parent) == k::BLOCK && u::is_function_like(self.tree(parent), self.parent(parent).id)) {
                if matches!(self.kind(parent), k::SOURCE_FILE | k::MODULE_BLOCK) {
                    local = false;
                    break;
                }
                parent = self.parent(parent);
            }
            if local {
                return true;
            }
        }
        false
    }

    fn is_first_declaration_a_parameter(&self, symbol: SymbolId) -> bool {
        let mut node = self.symbol(symbol).declarations.first().copied().unwrap_or(Node::NONE);
        while node.is_some() {
            match self.kind(node) {
                k::PARAMETER => return true,
                k::BINDING_ELEMENT | k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN => node = self.parent(node),
                _ => return false,
            }
        }
        false
    }

    fn kind_of_value_symbol(&mut self, symbol: SymbolId, location: Node) -> &'static str {
        let roots = self.root_symbols(symbol);
        if roots.len() == 1 && self.symbol(roots[0]).flags & sf::METHOD != 0 {
            let t = self.get_type_of_symbol_at_location(symbol, location);
            let t = self.get_non_nullable_type(t);
            if !self.get_signatures_of_type(t, false).is_empty() {
                return "method";
            }
        }
        if symbol == self.undefined_symbol {
            return "var";
        }
        if symbol == self.arguments_symbol {
            return "local var";
        }
        // The test goes by kind alone, so `this` written as a type counts too.
        if self.kind(location) == k::THIS_KEYWORD && u::is_expression(self.tree(location), location.id)
            || self.at_this_token
            || self.is_this_in_type_query(location)
        {
            return "parameter";
        }
        let flags = self.combined_local_and_export_flags(symbol);
        if flags & sf::VARIABLE != 0 {
            if self.is_first_declaration_a_parameter(symbol) {
                return "parameter";
            }
            let value = self.symbol(symbol).value_declaration;
            let block = if value.is_some() { self.combined_node_flags(value) & flags::BLOCK_SCOPED } else { 0 };
            if value.is_some() && block == flags::CONST {
                return "const";
            } else if value.is_some() && block == flags::USING {
                return "using";
            } else if value.is_some() && block == flags::CONST | flags::USING {
                return "await using";
            }
            let declarations = self.symbol(symbol).declarations.clone();
            if declarations.into_iter().any(|d| self.combined_node_flags(d) & flags::BLOCK_SCOPED == flags::LET) {
                return "let";
            }
            return if self.is_local_variable_or_function(symbol) { "local var" } else { "var" };
        }
        if flags & sf::FUNCTION != 0 {
            return if self.is_local_variable_or_function(symbol) { "local function" } else { "function" };
        }
        if flags & sf::GET_ACCESSOR != 0 {
            return "getter";
        }
        if flags & sf::SET_ACCESSOR != 0 {
            return "setter";
        }
        if flags & sf::METHOD != 0 {
            return "method";
        }
        if flags & sf::CONSTRUCTOR != 0 {
            return "constructor";
        }
        if flags & sf::SIGNATURE != 0 {
            return "index";
        }
        if flags & sf::PROPERTY != 0 {
            if flags & sf::TRANSIENT != 0 && self.symbol(symbol).check_flags & cf::SYNTHETIC != 0 {
                let roots = self.root_symbols(symbol);
                if roots.into_iter().any(|r| self.symbol(r).flags & (sf::PROPERTY | sf::ACCESSOR | sf::VARIABLE) != 0) {
                    return "property";
                }
                let t = self.get_type_of_symbol_at_location(symbol, location);
                return if !self.get_signatures_of_type(t, false).is_empty() { "method" } else { "property" };
            }
            return "property";
        }
        ""
    }

    pub(crate) fn symbol_kind(&mut self, symbol: SymbolId, location: Node) -> &'static str {
        let result = self.kind_of_value_symbol(symbol, location);
        if !result.is_empty() {
            return result;
        }
        let flags = self.combined_local_and_export_flags(symbol);
        if flags & sf::CLASS != 0 {
            return if self.get_declaration_of_kind(symbol, k::CLASS_EXPRESSION).is_some() { "local class" } else { "class" };
        }
        if flags & sf::ENUM != 0 {
            "enum"
        } else if flags & sf::TYPE_ALIAS != 0 {
            "type"
        } else if flags & sf::INTERFACE != 0 {
            "interface"
        } else if flags & sf::TYPE_PARAMETER != 0 {
            "type parameter"
        } else if flags & sf::ENUM_MEMBER != 0 {
            "enum member"
        } else if flags & sf::ALIAS != 0 {
            "alias"
        } else if flags & sf::MODULE != 0 {
            "module"
        } else {
            ""
        }
    }

    fn declaration_modifier_words(&mut self, symbol: SymbolId, words: &mut Vec<&'static str>) {
        let declarations = self.symbol(symbol).declarations.clone();
        let Some(&first) = declarations.first() else { return };
        let exclude = if declarations.len() > 1
            && self.is_deprecated_declaration(first)
            && declarations.iter().any(|&d| !self.is_deprecated_declaration(d))
        {
            mf::DEPRECATED
        } else {
            0
        };
        let mut combined = 0;
        if u::is_declaration(self.tree(first), first.id) {
            combined = u::combined_modifier_flags(self.tree(first), first.id);
            // A parameter's comment gives it no modifiers (`getRawJSDocModifierFlagsNoCache`).
            let mut root = first;
            while matches!(self.kind(root), k::BINDING_ELEMENT | k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
                root = self.parent(root);
            }
            if self.kind(root) != k::PARAMETER && self.is_deprecated_declaration(first) {
                combined |= mf::DEPRECATED;
            }
            combined &= !exclude;
        }
        let mut add = |word: &'static str| {
            if !words.contains(&word) {
                words.push(word);
            }
        };
        for (flag, word) in [(mf::PRIVATE, "private"), (mf::PROTECTED, "protected"), (mf::PUBLIC, "public")] {
            if combined & flag != 0 {
                add(word);
            }
        }
        if combined & mf::STATIC != 0 || self.kind(first) == k::CLASS_STATIC_BLOCK_DECLARATION {
            add("static");
        }
        for (flag, word) in [(mf::ABSTRACT, "abstract"), (mf::EXPORT, "export"), (mf::DEPRECATED, "deprecated")] {
            if combined & flag != 0 {
                add(word);
            }
        }
        if self.node_flags(first) & flags::AMBIENT != 0 {
            add("declare");
        }
        if self.kind(first) == k::EXPORT_ASSIGNMENT {
            add("export");
        }
    }

    pub(crate) fn symbol_modifiers(&mut self, symbol: SymbolId) -> String {
        let mut words = Vec::new();
        self.declaration_modifier_words(symbol, &mut words);
        if self.symbol(symbol).flags & sf::ALIAS != 0 {
            let resolved = self.resolve_alias(symbol);
            if resolved != symbol {
                self.declaration_modifier_words(resolved, &mut words);
            }
        }
        if self.symbol(symbol).flags & sf::OPTIONAL != 0 && !words.contains(&"optional") {
            words.push("optional");
        }
        words.join(",")
    }

    /// The display, documentation, tags and kind of a symbol offered at `location`, as the details
    /// of a completion show them.
    pub(crate) fn completion_display(&mut self, symbol: SymbolId, enclosing: Node, location: Node) -> (Vec<u16>, Vec<u16>, Vec<Tag>, &'static str) {
        // Completion details are cut off where errors are, not where hovers are.
        let limit = std::mem::replace(&mut self.display_limit, super::print::MAXIMUM_TRUNCATION_LENGTH);
        let mut display = self.symbol_display(symbol, enclosing, location, None, meaning::ALL, 0);
        self.display_limit = limit;
        (std::mem::take(&mut display.parts), display.documentation, display.tags, display.kind)
    }

    fn keyword_or_parenthesized_kind(&self, display: &mut Display, kind: &'static str) {
        match kind {
            "var" | "function" | "let" | "const" | "constructor" | "using" | "await using" => display.text(kind),
            _ => {
                display.text("(");
                display.text(kind);
                display.text(")");
            }
        }
    }

    fn is_call_like_target(&self, location: Node) -> bool {
        let parent = self.parent(location);
        let target = if self.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION && self.name(parent) == location { parent } else { location };
        let outer = self.parent(target);
        matches!(self.kind(outer), k::CALL_EXPRESSION | k::NEW_EXPRESSION) && self.expression(outer) == target
    }

    #[allow(clippy::too_many_arguments)]
    fn symbol_display(
        &mut self,
        symbol: SymbolId,
        enclosing: Node,
        location: Node,
        t: Option<TypeId>,
        semantic: u32,
        alias: SymbolId,
    ) -> Display {
        let mut display = Display { file: location.file, ..Display::default() };
        let symbol_flags = self.combined_local_and_export_flags(symbol);
        display.kind = if semantic & meaning::VALUE != 0 { self.kind_of_value_symbol(symbol, location) } else { "" };
        let mut added = false;
        let is_this = self.is_this_expression_location(location);
        let mut documentation_from_alias = Vec::new();
        let mut tags_from_alias = Vec::new();
        let mut multiple_signatures = false;
        let mut t = t;
        let mut location = location;
        if self.kind(location) == k::THIS_KEYWORD && !is_this {
            display.text("this");
            display.kind = "primitive type";
            return display;
        }
        if !display.kind.is_empty() || symbol_flags & sf::CLASS != 0 || symbol_flags & sf::ALIAS != 0 {
            if matches!(display.kind, "getter" | "setter") {
                let found = self.symbol(symbol).declarations.iter().copied().find(|&d| {
                    self.name(d) == location && self.kind(d) != k::PROPERTY_ACCESS_EXPRESSION
                });
                display.kind = match found.map(|d| self.kind(d)) {
                    Some(k::GET_ACCESSOR) => "getter",
                    Some(k::SET_ACCESSOR) => "setter",
                    Some(k::PROPERTY_DECLARATION) => "accessor",
                    _ => "property",
                };
            }
            if t.is_none() {
                t = Some(if is_this { self.get_type_of_node(location) } else { self.get_type_of_symbol_at_location(symbol, location) });
            }
            let value_type = t.unwrap_or(0);
            let parent = self.parent(location);
            if self.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION {
                let right = self.name(parent);
                if right == location || (right.is_some() && self.pos(right) == self.end(right)) {
                    location = parent;
                }
            }
            let parent = self.parent(location);
            let call = if matches!(self.kind(location), k::CALL_EXPRESSION | k::NEW_EXPRESSION) {
                location
            } else if self.is_call_like_target(location) {
                parent
            } else if parent.is_some()
                && (self.is_jsx_opening_like(parent) || self.kind(parent) == k::TAGGED_TEMPLATE_EXPRESSION)
                && {
                    let value = self.symbol(symbol).value_declaration;
                    value.is_some() && u::is_function_like(self.tree(value), value.id)
                }
            {
                parent
            } else {
                Node::NONE
            };
            if call.is_some() {
                let mut signature = self.get_resolved_signature(call);
                let construct = self.kind(call) == k::NEW_EXPRESSION
                    || (self.kind(call) == k::CALL_EXPRESSION && self.kind(self.expression(call)) == k::SUPER_KEYWORD);
                let all = self.get_signatures_of_type(value_type, construct);
                if signature != 0 && !all.contains(&self.signatures[signature as usize].target) && !all.contains(&signature) {
                    signature = all.first().copied().unwrap_or(0);
                }
                if signature != 0 {
                    if construct && symbol_flags & sf::CLASS != 0 {
                        display.kind = "constructor";
                        let type_symbol = self.ty(value_type).symbol;
                        self.prefix(&mut display, type_symbol, symbol, alias);
                    } else if symbol_flags & sf::ALIAS != 0 {
                        display.kind = "alias";
                        self.keyword_or_parenthesized_kind(&mut display, "alias");
                        display.text(" ");
                        if construct {
                            if self.signatures[signature as usize].flags & 4 != 0 {
                                display.text("abstract ");
                            }
                            display.text("new ");
                        }
                        self.full_symbol_name(&mut display, symbol, symbol, alias, Node::NONE);
                    } else {
                        self.prefix(&mut display, symbol, symbol, alias);
                    }
                    match display.kind {
                        "JSX attribute" | "property" | "var" | "const" | "let" | "parameter" | "local var" => {
                            display.text(": ");
                            let type_symbol = self.ty(value_type).symbol;
                            if self.object_flags(value_type) & of::ANONYMOUS == 0 && type_symbol != 0 {
                                let name = self.symbol_to_display(type_symbol, enclosing, 0);
                                display.parts.extend(name);
                                let parameters = self.get_local_type_parameters_of_class_or_interface_or_type_alias(type_symbol);
                                if let Some(parameters) = parameters {
                                    let text = self.type_parameters_to_display(&parameters, enclosing);
                                    display.parts.extend(text);
                                }
                                display.text("\n");
                            }
                            if construct {
                                if self.signatures[signature as usize].flags & 4 != 0 {
                                    display.text("abstract ");
                                }
                                display.text("new ");
                            }
                            self.signature_parts(&mut display, signature, &all, enclosing, true);
                        }
                        _ => self.signature_parts(&mut display, signature, &all, enclosing, false),
                    }
                    added = true;
                    multiple_signatures = all.len() > 1;
                }
            } else if (self.is_name_of_function_like(location) && symbol_flags & sf::ACCESSOR == 0)
                || self.kind(location) == k::CONSTRUCTOR_KEYWORD
                || self.kind(location) == k::CONSTRUCTOR && self.at_constructor_keyword
            {
                let declaration = if self.kind(location) == k::CONSTRUCTOR { location } else { self.parent(location) };
                let wanted = if self.kind(location) == k::CONSTRUCTOR { self.parent(declaration) } else { declaration };
                let is_declared_here = self.symbol(symbol).declarations.iter().any(|&d| d == wanted || d == declaration);
                if is_declared_here {
                    let non_null = self.get_non_nullable_type(value_type);
                    let constructor = self.kind(declaration) == k::CONSTRUCTOR;
                    let all = self.get_signatures_of_type(non_null, constructor);
                    let signature = if !self.is_implementation_of_overload(declaration) {
                        self.get_signature_from_declaration(declaration)
                    } else {
                        all.first().copied().unwrap_or(0)
                    };
                    let type_symbol = self.ty(value_type).symbol;
                    if constructor {
                        display.kind = "constructor";
                        self.prefix(&mut display, type_symbol, symbol, alias);
                    } else {
                        let shown = if self.kind(declaration) == k::CALL_SIGNATURE
                            && type_symbol != 0
                            && self.symbol(type_symbol).flags & (sf::TYPE_LITERAL | sf::OBJECT_LITERAL) == 0
                        {
                            type_symbol
                        } else {
                            symbol
                        };
                        self.prefix(&mut display, shown, symbol, alias);
                    }
                    if signature != 0 {
                        self.signature_parts(&mut display, signature, &all, enclosing, false);
                    }
                    added = true;
                    multiple_signatures = all.len() > 1;
                }
            }
        }
        if symbol_flags & sf::CLASS != 0 && !added && !is_this {
            self.alias_prefix(&mut display, alias);
            let expression = self.get_declaration_of_kind(symbol, k::CLASS_EXPRESSION).is_some();
            if expression {
                self.keyword_or_parenthesized_kind(&mut display, "local class");
                display.text(" ");
            } else {
                display.text("class ");
            }
            self.full_symbol_name(&mut display, symbol, symbol, alias, Node::NONE);
            self.type_parameters_of_symbol(&mut display, symbol, enclosing);
        }
        if symbol_flags & sf::INTERFACE != 0 && semantic & meaning::TYPE != 0 {
            self.next_meaning(&mut display, alias);
            display.text("interface ");
            self.full_symbol_name(&mut display, symbol, symbol, alias, Node::NONE);
            self.type_parameters_of_symbol(&mut display, symbol, enclosing);
        }
        if symbol_flags & sf::TYPE_ALIAS != 0 && semantic & meaning::TYPE != 0 {
            self.next_meaning(&mut display, alias);
            display.text("type ");
            self.full_symbol_name(&mut display, symbol, symbol, alias, Node::NONE);
            self.type_parameters_of_symbol(&mut display, symbol, enclosing);
            display.text(" = ");
            let parent = self.parent(location);
            let declared = if parent.is_some() && self.is_const_type_reference(parent) {
                self.get_type_of_node(parent)
            } else {
                self.get_declared_type_of_symbol(symbol)
            };
            let text = self.type_to_display(declared, enclosing, tff::IN_TYPE_ALIAS);
            display.parts.extend(text);
        }
        if symbol_flags & sf::ENUM != 0 {
            self.next_meaning(&mut display, alias);
            let declarations = self.symbol(symbol).declarations.clone();
            if declarations
                .into_iter()
                .any(|d| self.kind(d) == k::ENUM_DECLARATION && u::has_syntactic_modifier(self.tree(d), d.id, mf::CONST))
            {
                display.text("const ");
            }
            display.text("enum ");
            self.full_symbol_name(&mut display, symbol, symbol, alias, Node::NONE);
        }
        if symbol_flags & sf::MODULE != 0 && !is_this {
            self.next_meaning(&mut display, alias);
            let declaration = self.get_declaration_of_kind(symbol, k::MODULE_DECLARATION);
            let namespace = declaration.is_some() && self.kind(self.name(declaration)) == k::IDENTIFIER;
            display.text(if namespace { "namespace " } else { "module " });
            self.full_symbol_name(&mut display, symbol, symbol, alias, Node::NONE);
        }
        if symbol_flags & sf::TYPE_PARAMETER != 0 && semantic & meaning::TYPE != 0 {
            self.next_meaning(&mut display, alias);
            display.text("(type parameter) ");
            self.full_symbol_name(&mut display, symbol, symbol, alias, Node::NONE);
            let parent = self.symbol(symbol).parent;
            if parent != 0 {
                display.text(" in ");
                self.full_symbol_name(&mut display, parent, symbol, alias, enclosing);
                self.type_parameters_of_symbol(&mut display, parent, enclosing);
            } else {
                let parameter = self.get_declaration_of_kind(symbol, k::TYPE_PARAMETER);
                let declaration = self.parent(parameter);
                if declaration.is_some() {
                    if u::is_function_like(self.tree(declaration), declaration.id) {
                        display.text(" in ");
                        let signature = self.get_signature_from_declaration(declaration);
                        let kind = self.kind(declaration);
                        if kind == k::CONSTRUCT_SIGNATURE {
                            display.text("new ");
                        } else if kind != k::CALL_SIGNATURE && self.name(declaration).is_some() {
                            let declared = self.get_symbol_of_declaration(declaration);
                            self.full_symbol_name(&mut display, declared, symbol, alias, Node::NONE);
                        }
                        let source_file = self.source_file_node(location.file);
                        let text = self.signature_to_display(signature, source_file, false);
                        display.parts.extend(text);
                    } else if self.kind(declaration) == k::TYPE_ALIAS_DECLARATION {
                        display.text(" in type ");
                        let declared = self.get_symbol_of_declaration(declaration);
                        self.full_symbol_name(&mut display, declared, symbol, alias, Node::NONE);
                        self.type_parameters_of_symbol(&mut display, declared, enclosing);
                    }
                }
            }
        }
        if symbol_flags & sf::ENUM_MEMBER != 0 {
            display.kind = "enum member";
            self.prefix(&mut display, symbol, symbol, alias);
            let declaration = self.symbol(symbol).declarations.first().copied().unwrap_or(Node::NONE);
            if self.kind(declaration) == k::ENUM_MEMBER {
                let evaluation = self.get_enum_member_value(declaration);
                match evaluation.value {
                    Some(LiteralValue::Number(n)) => {
                        display.text(" = ");
                        display.parts.extend(number_to_string(n));
                    }
                    Some(LiteralValue::String(s)) => {
                        display.text(" = ");
                        let text = super::print::quoted(self.atoms.get(s), 34);
                        display.parts.extend(text);
                    }
                    _ => {}
                }
            }
        }
        if self.symbol(symbol).flags & sf::ALIAS != 0 {
            self.next_meaning(&mut display, alias);
            if !added || (display.documentation.is_empty() && display.tags.is_empty()) {
                let resolved = self.resolve_alias(symbol);
                if resolved != symbol && !self.symbol(resolved).declarations.is_empty() {
                    let resolved_node = self.symbol(resolved).declarations[0];
                    let name = self.name_of_declaration(resolved_node);
                    if name.is_some() && !added {
                        let external = self.kind(resolved_node) == k::MODULE_DECLARATION
                            && self.kind(self.name(resolved_node)) == k::STRING_LITERAL
                            && u::has_syntactic_modifier(self.tree(resolved_node), resolved_node.id, mf::AMBIENT);
                        let use_alias = self.symbol(symbol).name != self.names.default && !external;
                        let info = self.symbol_display(resolved, enclosing, name, t, semantic, if use_alias { symbol } else { resolved });
                        display.parts.extend(info.parts);
                        display.text("\n");
                        documentation_from_alias = info.documentation;
                        tags_from_alias = info.tags;
                    } else {
                        documentation_from_alias = self.symbol_documentation(resolved);
                        tags_from_alias = self.symbol_tags(resolved);
                    }
                }
            }
            if let Some(&first) = self.symbol(symbol).declarations.first() {
                display.text(match self.kind(first) {
                    k::NAMESPACE_EXPORT_DECLARATION => "export namespace",
                    k::EXPORT_ASSIGNMENT => {
                        if self.tree(first).node(first.id).bits & ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS != 0 {
                            "export ="
                        } else {
                            "export default"
                        }
                    }
                    k::EXPORT_SPECIFIER => "export",
                    _ => "import",
                });
            }
            display.text(" ");
            self.full_symbol_name(&mut display, symbol, symbol, alias, Node::NONE);
            for declaration in self.symbol(symbol).declarations.clone() {
                if self.kind(declaration) != k::IMPORT_EQUALS_DECLARATION {
                    continue;
                }
                let reference = self.child(declaration, F::ModuleReference);
                if self.kind(reference) == k::EXTERNAL_MODULE_REFERENCE {
                    display.text(" = require(");
                    let expression = self.expression(reference);
                    let text = self.text_of_node(expression);
                    display.parts.extend(text);
                    display.text(")");
                } else {
                    let internal = self.get_symbol_at_location(reference);
                    if internal != 0 {
                        display.text(" = ");
                        self.full_symbol_name(&mut display, internal, symbol, alias, enclosing);
                    }
                }
                break;
            }
        }
        if !added {
            if !display.kind.is_empty() {
                if let Some(value_type) = t {
                    if is_this {
                        self.next_meaning(&mut display, alias);
                        display.text("this");
                    } else {
                        self.prefix(&mut display, symbol, symbol, alias);
                    }
                    let kind = display.kind;
                    if matches!(kind, "property" | "accessor" | "getter" | "setter" | "JSX attribute" | "local var" | "index" | "using" | "await using")
                        || symbol_flags & sf::VARIABLE != 0
                        || is_this
                    {
                        display.text(": ");
                        let type_symbol = self.ty(value_type).symbol;
                        if type_symbol != 0 && self.symbol(type_symbol).flags & sf::TYPE_PARAMETER != 0 && kind != "index" {
                            let text = self.type_parameter_to_display(value_type, enclosing);
                            display.parts.extend(text);
                        } else {
                            let text = self.type_to_display(value_type, enclosing, 0);
                            display.parts.extend(text);
                        }
                        if self.symbol(symbol).flags & sf::TRANSIENT != 0 {
                            let target = self.links(symbol).target;
                            if target != 0 && self.symbol(target).flags & sf::TRANSIENT != 0 {
                                let label = self.links(target).tuple_label_declaration;
                                if label.is_some() {
                                    let name = self.name(label);
                                    let text = self.text_of_node(name);
                                    display.text(" (");
                                    display.parts.extend(text);
                                    display.text(")");
                                }
                            }
                        }
                    } else if symbol_flags & (sf::FUNCTION | sf::METHOD | sf::CONSTRUCTOR | sf::SIGNATURE | sf::ACCESSOR) != 0 || kind == "method" {
                        let non_null = self.get_non_nullable_type(value_type);
                        let all = self.get_signatures_of_type(non_null, false);
                        if let Some(&first) = all.first() {
                            self.signature_parts(&mut display, first, &all, enclosing, false);
                            multiple_signatures = all.len() > 1;
                        }
                    }
                }
            } else {
                display.kind = self.symbol_kind(symbol, location);
            }
        }
        if display.documentation.is_empty() && !multiple_signatures {
            display.documentation = self.contextual_documentation(symbol, enclosing);
        }
        if display.documentation.is_empty() && symbol_flags & sf::PROPERTY != 0 {
            let parent = self.symbol(symbol).parent;
            if parent != 0 && self.symbol(parent).declarations.iter().any(|&d| self.kind(d) == k::SOURCE_FILE) {
                for declaration in self.symbol(symbol).declarations.clone() {
                    let binary = self.parent(declaration);
                    if binary.is_none() || self.kind(binary) != k::BINARY_EXPRESSION {
                        continue;
                    }
                    let right = self.child(binary, F::Right);
                    let other = self.get_symbol_at_location(right);
                    if other == 0 {
                        continue;
                    }
                    display.documentation = self.symbol_documentation(other);
                    display.tags = self.symbol_tags(other);
                    if !display.documentation.is_empty() {
                        break;
                    }
                }
            }
        }
        if display.documentation.is_empty() && self.kind(location) == k::IDENTIFIER {
            let value = self.symbol(symbol).value_declaration;
            if value.is_some() && self.kind(value) == k::BINDING_ELEMENT {
                let pattern = self.parent(value);
                let property = self.child(value, F::PropertyName);
                let name = if property.is_some() { property } else { self.name(value) };
                if self.kind(name) == k::IDENTIFIER && self.kind(pattern) == k::OBJECT_BINDING_PATTERN {
                    let name = self.text(name);
                    let object = self.get_type_of_node(pattern);
                    let types = if self.ty(object).flags & tf::UNION != 0 { self.types_of(object) } else { vec![object] };
                    for t in types {
                        let property = self.get_property_of_type(t, name);
                        if property != 0 {
                            display.documentation = self.symbol_documentation(property);
                            break;
                        }
                    }
                }
            }
        }
        let in_doc = self.tree(location).flags(location.id) & flags::JSDOC != 0;
        if display.tags.is_empty() && !multiple_signatures && !in_doc {
            display.tags = self.contextual_tags(symbol, enclosing);
        }
        if display.documentation.is_empty() {
            display.documentation = documentation_from_alias;
        }
        if display.tags.is_empty() {
            display.tags = tags_from_alias;
        }
        display
    }

    fn is_implementation_of_overload(&mut self, declaration: Node) -> bool {
        let body = self.body(declaration);
        if body.is_none() || self.pos(body) == self.end(body) {
            return false;
        }
        if matches!(self.kind(declaration), k::GET_ACCESSOR | k::SET_ACCESSOR) {
            return false;
        }
        let symbol = self.get_symbol_of_declaration(declaration);
        let signatures = self.get_signatures_of_symbol(symbol);
        signatures.len() > 1 || (signatures.len() == 1 && self.signatures[signatures[0] as usize].declaration != declaration)
    }

    fn is_name_of_function_like(&self, node: Node) -> bool {
        let parent = self.parent(node);
        self.kind(node) == k::IDENTIFIER
            && parent.is_some()
            && u::is_function_like(self.tree(parent), parent.id)
            && self.name(parent) == node
    }

    fn next_meaning(&mut self, display: &mut Display, alias: SymbolId) {
        if !display.parts.is_empty() {
            display.text("\n");
        }
        self.alias_prefix(display, alias);
    }

    fn alias_prefix(&mut self, display: &mut Display, alias: SymbolId) {
        if alias != 0 {
            self.keyword_or_parenthesized_kind(display, "alias");
            display.text(" ");
        }
    }

    /// `addPrefixForAnyFunctionOrVar`
    fn prefix(&mut self, display: &mut Display, shown: SymbolId, symbol: SymbolId, alias: SymbolId) {
        self.next_meaning(display, alias);
        if display.kind.is_empty() {
            return;
        }
        self.keyword_or_parenthesized_kind(display, display.kind);
        let anonymous = shown == 0
            || self.symbol(shown).declarations.iter().any(|&d| {
                self.kind(d) == k::ARROW_FUNCTION
                    || (matches!(self.kind(d), k::FUNCTION_EXPRESSION | k::CLASS_EXPRESSION) && self.name(d).is_none())
            });
        if !anonymous {
            display.text(" ");
            self.full_symbol_name(display, shown, symbol, alias, Node::NONE);
        }
    }

    /// `addFullSymbolName`
    fn full_symbol_name(&mut self, display: &mut Display, mut shown: SymbolId, symbol: SymbolId, alias: SymbolId, enclosing: Node) {
        if alias != 0 && shown == symbol {
            shown = alias;
        }
        let index_infos = if display.kind == "index" { Some(self.infos_of_index_symbol(shown)) } else { None };
        if self.symbol(shown).flags & sf::SIGNATURE != 0 && index_infos.is_some() {
            let parent = self.symbol(shown).parent;
            if parent != 0 {
                let name = self.symbol_to_display(parent, Node::NONE, 0);
                display.parts.extend(name);
            }
            display.text("[");
            let infos = index_infos.unwrap_or_default();
            for (i, info) in infos.iter().enumerate() {
                let key = self.index_infos[*info as usize].key_type;
                let text = self.type_to_display(key, Node::NONE, 0);
                display.parts.extend(text);
                if i + 1 != infos.len() {
                    display.text(" | ");
                }
            }
            display.text("]");
        } else {
            let enclosing = if enclosing.is_some() {
                enclosing
            } else {
                self.source_file_node(display.file)
            };
            let name = self.symbol_to_display(shown, enclosing, 0);
            display.parts.extend(name);
        }
        if self.symbol(symbol).flags & sf::OPTIONAL != 0 {
            display.text("?");
        }
    }

    fn infos_of_index_symbol(&mut self, symbol: SymbolId) -> Vec<IndexInfoId> {
        let parent = self.symbol(symbol).parent;
        let siblings = if parent != 0 {
            let members = self.get_members_of_symbol(parent);
            self.table_entries(members).into_iter().map(|(_, s)| s).collect()
        } else {
            Vec::new()
        };
        self.get_index_infos_of_index_symbol(symbol, &siblings)
    }

    fn type_parameters_of_symbol(&mut self, display: &mut Display, symbol: SymbolId, enclosing: Node) {
        let flags = self.symbol(symbol).flags;
        if flags & (sf::CLASS | sf::INTERFACE | sf::TYPE_ALIAS) == 0 {
            return;
        }
        if let Some(parameters) = self.get_local_type_parameters_of_class_or_interface_or_type_alias(symbol) {
            let text = self.type_parameters_to_display(&parameters, enclosing);
            display.parts.extend(text);
        }
    }

    /// `addSignatureDisplayParts`
    fn signature_parts(&mut self, display: &mut Display, signature: SignatureId, all: &[SignatureId], enclosing: Node, arrow: bool) {
        let text = self.signature_to_display(signature, enclosing, arrow);
        display.parts.extend(text);
        if all.len() > 1 {
            display.text(&format!(" (+{} {})", all.len() - 1, if all.len() == 2 { "overload" } else { "overloads" }));
        }
        display.documentation = self.signature_documentation(signature);
        display.tags = self.signature_tags(signature);
        if all.len() > 1 && display.documentation.is_empty() && display.tags.is_empty() {
            display.documentation = self.signature_documentation(all[0]);
            let deprecated = utf16("deprecated");
            display.tags = self.signature_tags(all[0]).into_iter().filter(|t| t.name != deprecated).collect();
        }
    }
}
