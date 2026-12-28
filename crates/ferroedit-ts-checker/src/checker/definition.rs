//! `getDefinitionAtPosition`: the files and spans an editor goes to from a name.

use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::quick_info::Touched;
use super::Checker;
use crate::generated::flags::{symbol_flags as sf, type_flags as tf};

/// A place in a file of the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinitionSpan {
    pub file_name: String,
    pub start: u32,
    pub length: u32,
}

impl<'p> Checker<'p> {
    pub fn definition_at(&mut self, file: usize, position: usize) -> Vec<DefinitionSpan> {
        self.semantic_diagnostics(file);
        let mut found = Vec::new();
        if let Some(file_name) = self.referenced_file_at(file, position) {
            // A file that is there is all there is to show; one that is not comes before what
            // else the name leads to, such as a pattern's ambient module.
            let there = self.program.file_index(&file_name).is_some();
            found.push(DefinitionSpan { file_name, start: 0, length: 0 });
            if there {
                return found;
            }
        }
        let Some(touched) = self.touched_name(file, position) else { return found };
        found.extend(self.definitions_of(touched));
        found
    }

    /// The file a `/// <reference>` comment or a relative module name points at, there or not.
    fn referenced_file_at(&mut self, file: usize, position: usize) -> Option<String> {
        let source = &self.program.files[file];
        let inside = |pos: u32, end: u32| pos as usize <= position && position <= end as usize;
        if let Some(i) = source.tree.referenced_files.iter().position(|r| inside(r.pos, r.end)) {
            return source.checker_reference_files.get(i).filter(|name| self.program.file_index(name).is_some()).cloned();
        }
        if let Some(reference) = source.tree.lib_reference_directives.iter().find(|r| inside(r.pos, r.end)) {
            let name = String::from_utf16_lossy(&reference.file_name).to_ascii_lowercase();
            let lib = crate::program::lib_file_of(&name)?;
            return self.program.files.iter().find(|f| f.file_name.ends_with(lib)).map(|f| f.file_name.clone());
        }
        let touched = self.touched_name(file, position)?;
        let node = touched.node;
        if !self.is_module_specifier_like(node) || source.imports.is_empty() && source.module_augmentations.is_empty() {
            return None;
        }
        let name = self.string_of(node);
        if !(name.starts_with('.') || name.starts_with('/')) {
            return None;
        }
        Some(match source.resolved_imports.get(&name) {
            Some(&target) => self.program.files[target].file_name.clone(),
            None => {
                let directory = crate::program::directory_path(&source.file_name);
                crate::program::normalize_path(&crate::program::combine_paths(directory, &name))
            }
        })
    }

    fn is_module_specifier_like(&self, node: Node) -> bool {
        if !matches!(self.kind(node), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL) {
            return false;
        }
        let parent = self.parent(node);
        match self.kind(parent) {
            k::EXTERNAL_MODULE_REFERENCE | k::IMPORT_DECLARATION | k::JS_DOC_IMPORT_TAG => true,
            k::CALL_EXPRESSION => {
                let callee = self.expression(parent);
                let called = self.kind(callee) == k::IMPORT_KEYWORD
                    || (self.kind(callee) == k::IDENTIFIER
                        && self.atoms.get(self.text(callee)) == super::declared::utf16("require").as_slice()
                        && self.elements(parent, F::Arguments).len() == 1);
                called && self.elements(parent, F::Arguments).first() == Some(&node)
            }
            _ => false,
        }
    }

    fn definition_of_node(&mut self, declaration: Node) -> DefinitionSpan {
        let name = self.name_of_declaration(declaration);
        let node = if name.is_some() { name } else { declaration };
        let start = u::token_pos_of_node(self.tree(node), self.source(node), node.id) as u32;
        let file_name = self.program.files[node.file as usize].file_name.clone();
        DefinitionSpan { file_name, start, length: self.end(node) - start }
    }

    fn definitions_of(&mut self, touched: Touched) -> Vec<DefinitionSpan> {
        let node = touched.node;
        let parent = self.parent(node);
        if let Some(keyword) = touched.keyword {
            match keyword {
                k::RETURN_KEYWORD | k::AWAIT_KEYWORD | k::YIELD_KEYWORD => {
                    let function = self.find_ancestor(node, |c, n| {
                        u::is_function_like(c.tree(n), n.id) && c.body(n).is_some()
                    });
                    return if function.is_some() { vec![self.definition_of_node(function)] } else { Vec::new() };
                }
                k::CASE_KEYWORD | k::DEFAULT_KEYWORD => {
                    if keyword == k::CASE_KEYWORD || self.kind(node) == k::DEFAULT_CLAUSE {
                        let switch = self.find_ancestor(node, |c, n| c.kind(n) == k::SWITCH_STATEMENT);
                        if switch.is_some() {
                            let start = u::token_pos_of_node(self.tree(switch), self.source(switch), switch.id) as u32;
                            let file_name = self.program.files[switch.file as usize].file_name.clone();
                            return vec![DefinitionSpan { file_name, start, length: 6 }];
                        }
                    }
                }
                _ => {}
            }
        }
        // A label of `break` or `continue`.
        if matches!(self.kind(parent), k::BREAK_STATEMENT | k::CONTINUE_STATEMENT) && self.child(parent, F::Label) == node {
            let text = self.text(node);
            let mut statement = parent;
            while statement.is_some() {
                if self.kind(statement) == k::LABELED_STATEMENT {
                    let label = self.child(statement, F::Label);
                    if self.text(label) == text {
                        return vec![self.definition_of_node(label)];
                    }
                }
                statement = self.parent(statement);
            }
            return Vec::new();
        }
        // `this` written as a type is looked up as the type it is.
        let is_keyword_token = touched.keyword.is_some_and(|kw| kw != k::CONSTRUCTOR_KEYWORD)
            && !(touched.keyword == Some(k::THIS_KEYWORD) && self.kind(node) == k::THIS_TYPE);
        let mut symbol = if touched.keyword == Some(k::CONSTRUCTOR_KEYWORD) {
            let class = self.parent(node);
            self.get_symbol_of_declaration(class)
        } else if let Some(keyword) = touched.keyword.filter(|_| is_keyword_token) {
            self.symbol_at_keyword(node, keyword)
        } else {
            self.get_symbol_at_location(node)
        };
        symbol = self.skip_definition_alias(node, symbol);
        // A modifier stands for the declaration it modifies.
        let modifier = match touched.keyword {
            Some(keyword) => super::references::is_modifier_kind(keyword).then_some(node),
            None => super::references::is_modifier_kind(self.kind(node)).then_some(parent),
        };
        if let Some(declaration) = modifier {
            if u::is_class_element_kind(self.kind(declaration)) || self.name(declaration).is_some() {
                symbol = self.node_symbol(declaration);
            }
        }
        if symbol == 0 && self.is_module_specifier_like(node) {
            let specifier = self.string_of(node);
            if let Some(&target) = self.program.files[node.file as usize].resolved_imports.get(&specifier) {
                let file_name = self.program.files[target].file_name.clone();
                return vec![DefinitionSpan { file_name, start: 0, length: 0 }];
            }
        }
        if symbol == 0 {
            return self.index_signature_definitions(node);
        }
        // The signature a call resolves to.
        let called = self.called_declaration(node);
        if called.is_some() && !(self.is_jsx_opening_like(parent) && self.is_jsx_constructor_like(called)) {
            let signature = self.definition_of_node(called);
            let roots = self.root_symbols(symbol);
            let called_symbol = self.node_symbol(called);
            let matches = roots.into_iter().any(|s| self.symbol_matches_signature(s, called, called_symbol));
            let constructor = self.kind(called) == k::CONSTRUCTOR;
            if matches && !constructor {
                return vec![signature];
            }
            let declarations: Vec<Node> = self
                .symbol(symbol)
                .declarations
                .iter()
                .copied()
                .filter(|&d| {
                    d != called
                        && (!(matches && constructor) || matches!(self.kind(d), k::CLASS_DECLARATION | k::CLASS_EXPRESSION))
                })
                .collect();
            let declarations = self.without_expandos(&declarations);
            let mut definitions: Vec<DefinitionSpan> = declarations.into_iter().map(|d| self.definition_of_node(d)).collect();
            if self.kind(node) == k::SUPER_KEYWORD {
                definitions.insert(0, signature);
            } else {
                definitions.push(signature);
            }
            return definitions;
        }
        if self.kind(parent) == k::SHORTHAND_PROPERTY_ASSIGNMENT {
            let value = self.symbol(symbol).value_declaration;
            let mut definitions = Vec::new();
            if value.is_some() && self.kind(value) == k::SHORTHAND_PROPERTY_ASSIGNMENT {
                let name = self.name(value);
                let shorthand = self.resolve_entity_name(name, sf::VALUE | sf::ALIAS, true, false, Node::NONE);
                if shorthand != 0 {
                    for declaration in self.symbol(shorthand).declarations.clone() {
                        definitions.push(self.definition_of_node(declaration));
                    }
                }
            }
            definitions.extend(self.object_literal_element_definitions(node));
            return definitions;
        }
        // `{ a: b }` of a binding pattern: the property being read.
        if self.is_binding_property_name(node)
            && self.kind(parent) == k::BINDING_ELEMENT
            && self.kind(self.parent(parent)) == k::OBJECT_BINDING_PATTERN
            && {
                let property = self.child(parent, F::PropertyName);
                node == if property.is_some() { property } else { self.name(parent) }
            }
        {
            let Some(name) = self.get_property_name_for_property_name_node(node) else { return Vec::new() };
            let t = self.get_type_of_node(self.parent(parent));
            let types = if self.ty(t).flags & tf::UNION != 0 { self.types_of(t) } else { vec![t] };
            let mut definitions = Vec::new();
            for t in types {
                let property = self.get_property_of_type(t, name);
                if property != 0 {
                    definitions.extend(self.symbol_definitions(property, node));
                }
            }
            return definitions;
        }
        let from_literal = self.object_literal_element_definitions(node);
        if !from_literal.is_empty() {
            return from_literal;
        }
        self.symbol_definitions(symbol, node)
    }

    pub(crate) fn string_of(&self, node: Node) -> String {
        String::from_utf16_lossy(self.atoms.get(self.text(node)))
    }

    fn is_binding_property_name(&self, node: Node) -> bool {
        matches!(
            self.kind(node),
            k::IDENTIFIER | k::PRIVATE_IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL | k::COMPUTED_PROPERTY_NAME
        )
    }

    /// An import goes on to what it imports, unless the name is the import's own.
    fn skip_definition_alias(&mut self, node: Node, symbol: SymbolId) -> SymbolId {
        if symbol == 0 || self.symbol(symbol).flags & sf::ALIAS == 0 || self.symbol(symbol).declarations.is_empty() {
            return symbol;
        }
        let declaration = self.symbol(symbol).declarations[0];
        let parent = self.parent(node);
        let named = self.kind(node) == k::IDENTIFIER
            || (self.kind(node) == k::STRING_LITERAL && matches!(self.kind(parent), k::IMPORT_SPECIFIER | k::EXPORT_SPECIFIER));
        if !named || (parent != declaration && self.kind(declaration) == k::NAMESPACE_IMPORT) {
            return symbol;
        }
        let aliased = self.resolve_alias(symbol);
        if aliased != 0 && !self.symbol(aliased).declarations.is_empty() {
            aliased
        } else {
            symbol
        }
    }

    fn index_signature_definitions(&mut self, node: Node) -> Vec<DefinitionSpan> {
        let parent = self.parent(node);
        if self.kind(node) != k::IDENTIFIER || self.kind(parent) != k::PROPERTY_ACCESS_EXPRESSION || self.name(parent) != node {
            return Vec::new();
        }
        let key = self.get_literal_type_from_property_name(node);
        let object = self.expression(parent);
        let t = self.get_type_of_expression(object);
        let types = if self.ty(t).flags & tf::UNION != 0 { self.types_of(t) } else { vec![t] };
        let mut definitions = Vec::new();
        for t in types {
            for &info in self.get_index_infos_of_type(t).iter() {
                let (key_type, declaration) = {
                    let info = &self.index_infos[info as usize];
                    (info.key_type, info.declaration)
                };
                if self.is_applicable_index_type(key, key_type) && declaration.is_some() {
                    definitions.push(self.definition_of_node(declaration));
                }
            }
        }
        definitions
    }

    /// The declaration of the signature a call, `new`, decorator or JSX tag resolves to.
    fn called_declaration(&mut self, node: Node) -> Node {
        let mut target = node;
        while {
            let parent = self.parent(target);
            self.kind(parent) == k::PROPERTY_ACCESS_EXPRESSION && self.name(parent) == target
        } {
            target = self.parent(target);
        }
        let call = self.parent(target);
        if call.is_none() {
            return Node::NONE;
        }
        let invoked = match self.kind(call) {
            k::CALL_EXPRESSION | k::NEW_EXPRESSION | k::DECORATOR => self.expression(call),
            k::TAGGED_TEMPLATE_EXPRESSION => self.child(call, F::Tag),
            k::JSX_OPENING_ELEMENT | k::JSX_SELF_CLOSING_ELEMENT => self.child(call, F::TagName),
            k::BINARY_EXPRESSION if self.operator(call) == k::INSTANCE_OF_KEYWORD => self.child(call, F::Right),
            _ => Node::NONE,
        };
        if invoked != target {
            return Node::NONE;
        }
        let signature = self.get_resolved_signature(call);
        if signature == 0 {
            return Node::NONE;
        }
        let declaration = self.signatures[signature as usize].declaration;
        if declaration.is_some()
            && u::is_function_like(self.tree(declaration), declaration.id)
            && self.kind(declaration) != k::FUNCTION_TYPE
        {
            declaration
        } else {
            Node::NONE
        }
    }

    fn is_jsx_constructor_like(&self, declaration: Node) -> bool {
        matches!(
            self.kind(declaration),
            k::CONSTRUCTOR | k::CONSTRUCT_SIGNATURE | k::CONSTRUCTOR_TYPE
        )
    }

    fn symbol_matches_signature(&mut self, symbol: SymbolId, called: Node, called_symbol: SymbolId) -> bool {
        if symbol == called_symbol || (called_symbol != 0 && symbol == self.symbol(called_symbol).parent) {
            return true;
        }
        let parent = self.parent(called);
        if self.kind(parent) == k::BINARY_EXPRESSION {
            return true;
        }
        let call_like = matches!(
            self.kind(parent),
            k::CALL_EXPRESSION | k::NEW_EXPRESSION | k::TAGGED_TEMPLATE_EXPRESSION | k::DECORATOR
        ) || self.is_jsx_opening_like(parent);
        !call_like && u::is_declaration(self.tree(parent), parent.id) && self.node_symbol(parent) == symbol
    }

    fn object_literal_element_definitions(&mut self, node: Node) -> Vec<DefinitionSpan> {
        let element = self.containing_object_literal_element(node);
        let mut definitions = Vec::new();
        if element.is_some() {
            let literal = self.parent(element);
            if let Some(contextual) = self.get_contextual_type(literal, 0) {
                for property in self.property_symbols_from_contextual_type(element, contextual) {
                    definitions.extend(self.symbol_definitions(property, node));
                }
            }
        }
        definitions
    }

    fn symbol_definitions(&mut self, symbol: SymbolId, node: Node) -> Vec<DefinitionSpan> {
        let declarations = self.symbol(symbol).declarations.clone();
        let parent = self.parent(node);
        let call_target = {
            let mut target = node;
            let above = self.parent(target);
            if self.kind(above) == k::PROPERTY_ACCESS_EXPRESSION && self.name(above) == target {
                target = above;
            }
            let call = self.parent(target);
            matches!(self.kind(call), k::CALL_EXPRESSION | k::NEW_EXPRESSION) && self.expression(call) == target
        };
        let new_target = call_target && {
            let above = self.parent(node);
            let target = if self.kind(above) == k::PROPERTY_ACCESS_EXPRESSION && self.name(above) == node { above } else { node };
            self.kind(self.parent(target)) == k::NEW_EXPRESSION
        };
        let flags = self.symbol(symbol).flags;
        // The constructors of a class at `new`.
        if flags & sf::CLASS != 0
            && flags & (sf::FUNCTION | sf::VARIABLE) == 0
            && (new_target || self.kind(node) == k::CONSTRUCTOR)
        {
            if let Some(class) =
                declarations.iter().copied().find(|&d| matches!(self.kind(d), k::CLASS_DECLARATION | k::CLASS_EXPRESSION))
            {
                let members: Vec<Node> =
                    self.members_of(class).into_iter().filter(|&m| self.kind(m) == k::CONSTRUCTOR).collect();
                if let Some(found) = self.signature_definitions(&members) {
                    return found;
                }
            }
        }
        let name_of_function = self.kind(node) == k::IDENTIFIER
            && parent.is_some()
            && u::is_function_like(self.tree(parent), parent.id)
            && self.name(parent) == node;
        if call_target || name_of_function {
            let functions: Vec<Node> =
                declarations.iter().copied().filter(|&d| u::is_function_like(self.tree(d), d.id)).collect();
            if let Some(found) = self.signature_definitions(&functions) {
                return found;
            }
        }
        let declarations = self.without_expandos(&declarations);
        declarations.into_iter().map(|d| self.definition_of_node(d)).collect()
    }

    /// Properties added by assignment are left out when there is a real declaration.
    fn without_expandos(&self, declarations: &[Node]) -> Vec<Node> {
        let without: Vec<Node> = declarations.iter().copied().filter(|&d| !self.is_expando_declaration(d)).collect();
        if without.is_empty() { declarations.to_vec() } else { without }
    }

    /// `isExpandoDeclaration`
    fn is_expando_declaration(&self, node: Node) -> bool {
        let tree = self.tree(node);
        let assigned = |n: Node| {
            matches!(
                self.kind(n),
                k::BINARY_EXPRESSION
                    | k::PROPERTY_ACCESS_EXPRESSION
                    | k::ELEMENT_ACCESS_EXPRESSION
                    | k::IDENTIFIER
                    | k::CALL_EXPRESSION
            )
        };
        if !assigned(node) {
            return false;
        }
        let mut current = node;
        while current.is_some() {
            if u::is_assignment_expression(tree, current.id, false) {
                return u::assignment_declaration_kind(tree, current.id) == u::assignment::PROPERTY;
            }
            if !assigned(current) {
                return false;
            }
            current = self.parent(current);
        }
        false
    }

    fn signature_definitions(&mut self, declarations: &[Node]) -> Option<Vec<DefinitionSpan>> {
        let &last = declarations.last()?;
        let with_body: Vec<Node> = declarations.iter().copied().filter(|&d| self.body(d).is_some()).collect();
        Some(if with_body.is_empty() {
            vec![self.definition_of_node(last)]
        } else {
            with_body.into_iter().map(|d| self.definition_of_node(d)).collect()
        })
    }
}
