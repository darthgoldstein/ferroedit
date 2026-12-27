//! What TypeScript's service asks its checker when completing: the names in scope, the properties of
//! a type, and the candidates of a call still being written.

use ferroedit_ts_syntax::ast::Atom;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::declared::utf16;
use super::Checker;
use crate::generated::flags::{symbol_flags as sf, type_flags as tf};

const IN_WITH_STATEMENT: u32 = 1 << 26;

impl<'p> Checker<'p> {
    /// `getSymbolsInScope`
    pub(crate) fn symbols_in_scope(&mut self, location: Node, meaning: u32) -> Vec<SymbolId> {
        let mut found = Vec::new();
        if self.tree(location).flags(location.id) & IN_WITH_STATEMENT != 0 {
            return found;
        }
        let mut seen = ferroedit_ts_syntax::hash::HashSet::default();
        let mut static_member = false;
        let mut location = location;
        while location.is_some() {
            if u::can_have_locals(self.kind(location)) && !self.is_global_source_file(location) {
                let locals = self.node_locals(location);
                self.copy_table(locals, meaning, &mut seen, &mut found);
            }
            let kind = self.kind(location);
            let module = kind == k::MODULE_DECLARATION
                || kind == k::SOURCE_FILE && self.is_external_module(location.file);
            if module {
                // The declared table, without what `export *` and `export =` bring in.
                let symbol = self.get_symbol_of_declaration(location);
                let exports = self.symbol(symbol).exports;
                for member in self.table_symbols(exports) {
                    let declarations = self.symbol(member).declarations.to_vec();
                    let hidden = declarations
                        .iter()
                        .any(|&d| matches!(self.kind(d), k::EXPORT_SPECIFIER | k::NAMESPACE_EXPORT))
                        || self.atoms.get(self.symbol(member).name) == utf16("default").as_slice();
                    if !hidden {
                        self.copy_symbol(member, meaning & sf::MODULE_MEMBER, &mut seen, &mut found);
                    }
                }
            } else if kind == k::ENUM_DECLARATION {
                let symbol = self.get_symbol_of_declaration(location);
                let exports = self.symbol(symbol).exports;
                self.copy_table(exports, meaning & sf::ENUM_MEMBER, &mut seen, &mut found);
            } else if matches!(kind, k::CLASS_EXPRESSION | k::CLASS_DECLARATION | k::INTERFACE_DECLARATION) {
                if kind == k::CLASS_EXPRESSION && self.name(location).is_some() {
                    let symbol = self.node_symbol(location);
                    self.copy_symbol(symbol, meaning, &mut seen, &mut found);
                }
                if !static_member {
                    let symbol = self.get_symbol_of_declaration(location);
                    let members = self.get_members_of_symbol(symbol);
                    self.copy_table(members, meaning & sf::TYPE, &mut seen, &mut found);
                }
            } else if kind == k::FUNCTION_EXPRESSION && self.name(location).is_some() {
                let symbol = self.node_symbol(location);
                self.copy_symbol(symbol, meaning, &mut seen, &mut found);
            }
            if matches!(
                kind,
                k::METHOD_DECLARATION | k::METHOD_SIGNATURE | k::CONSTRUCTOR | k::GET_ACCESSOR | k::SET_ACCESSOR | k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION
            ) {
                let arguments = self.arguments_symbol;
                self.copy_symbol(arguments, meaning, &mut seen, &mut found);
            }
            static_member = u::is_static(self.tree(location), location.id);
            location = self.parent(location);
        }
        let globals = self.globals;
        self.copy_table(globals, meaning, &mut seen, &mut found);
        let this = self.names.this;
        found.retain(|&s| self.symbol(s).name != this);
        found.retain(|&s| !self.is_reserved_member_name(self.symbol(s).name));
        found
    }

    fn copy_symbol(&mut self, symbol: SymbolId, meaning: u32, seen: &mut ferroedit_ts_syntax::hash::HashSet<Atom>, found: &mut Vec<SymbolId>) {
        if symbol != 0 && self.combined_local_and_export_flags(symbol) & meaning != 0 && seen.insert(self.symbol(symbol).name) {
            found.push(symbol);
        }
    }

    fn copy_table(&mut self, table: TableId, meaning: u32, seen: &mut ferroedit_ts_syntax::hash::HashSet<Atom>, found: &mut Vec<SymbolId>) {
        if meaning != 0 {
            for symbol in self.table_symbols(table) {
                self.copy_symbol(symbol, meaning, seen, found);
            }
        }
    }

    pub(crate) fn table_symbols(&self, table: TableId) -> Vec<SymbolId> {
        self.tables[table as usize].entries.iter().map(|(_, &s)| s).collect()
    }

    /// `getAugmentedPropertiesOfType`: with those every function has.
    pub(crate) fn augmented_properties_of_type(&mut self, t: TypeId) -> Vec<SymbolId> {
        let t = self.get_apparent_type(t);
        let mut properties = self.get_properties_of_type(t).to_vec();
        let function = if !self.get_signatures_of_type(t, false).is_empty() {
            self.global_callable_function_type
        } else if !self.get_signatures_of_type(t, true).is_empty() {
            self.global_newable_function_type
        } else {
            0
        };
        if function != 0 {
            let mut names: ferroedit_ts_syntax::hash::HashSet<Atom> = properties.iter().map(|&p| self.symbol(p).name).collect();
            for property in self.get_properties_of_type(function).to_vec() {
                if names.insert(self.symbol(property).name) {
                    properties.push(property);
                }
            }
        }
        properties.retain(|&p| !self.is_reserved_member_name(self.symbol(p).name) && self.symbol_is_value(p));
        properties
    }

    /// `getAllPossiblePropertiesOfTypes`
    pub(crate) fn all_possible_properties_of_types(&mut self, types: &[TypeId]) -> Vec<SymbolId> {
        let union = self.get_union_type(types);
        if self.flags(union) & tf::UNION == 0 {
            return self.augmented_properties_of_type(union);
        }
        let mut names = ferroedit_ts_syntax::hash::HashSet::default();
        let mut properties = Vec::new();
        for &member in types {
            for property in self.augmented_properties_of_type(member) {
                let name = self.symbol(property).name;
                if !names.contains(&name) {
                    let combined = self.get_union_or_intersection_property(union, name, false);
                    if combined != 0 {
                        names.insert(name);
                        properties.push(combined);
                    }
                }
            }
        }
        properties
    }

    /// `getPropertiesForCompletion`
    pub(crate) fn properties_for_completion(&mut self, t: TypeId) -> Vec<SymbolId> {
        if self.flags(t) & tf::UNION != 0 {
            let types = self.types_of(t).to_vec();
            self.all_possible_properties_of_types(&types)
        } else {
            self.augmented_properties_of_type_apparent(t)
        }
    }

    /// `type.getApparentProperties()`
    pub(crate) fn augmented_properties_of_type_apparent(&mut self, t: TypeId) -> Vec<SymbolId> {
        self.augmented_properties_of_type(t)
    }

    /// `isPropertyAccessible`
    pub(crate) fn is_property_accessible(&mut self, node: Node, is_super: bool, writing: bool, containing: TypeId, property: SymbolId) -> bool {
        if self.flags(containing) & tf::ANY != 0 {
            return true;
        }
        let value = self.symbol(property).value_declaration;
        if value.is_some() && self.is_private_identifier_class_element_declaration(value) {
            let class = u::containing_class(self.tree(value), value.id);
            let class = self.at(value, class);
            if u::is_optional_chain(self.tree(node), node.id) {
                return false;
            }
            let mut current = node;
            while current.is_some() {
                if current == class {
                    return true;
                }
                current = self.parent(current);
            }
            return false;
        }
        self.check_property_accessibility_at_location(node, is_super, writing, containing, property, Node::NONE)
    }

    /// `isValidPropertyAccessForCompletions`
    pub(crate) fn is_valid_property_access_for_completions(&mut self, node: Node, t: TypeId, property: SymbolId) -> bool {
        let is_super = self.kind(node) == k::PROPERTY_ACCESS_EXPRESSION && {
            let expression = self.expression(node);
            self.kind(expression) == k::SUPER_KEYWORD
        };
        self.is_property_accessible(node, is_super, false, t, property)
    }

    /// `isValidPropertyAccess`: whether `node` could name the property.
    pub(crate) fn is_valid_property_access(&mut self, node: Node, name: Atom) -> bool {
        let (is_super, t) = match self.kind(node) {
            k::PROPERTY_ACCESS_EXPRESSION => {
                let expression = self.expression(node);
                let t = self.check_expression(expression, 0);
                (self.kind(expression) == k::SUPER_KEYWORD, self.get_widened_type(t))
            }
            k::QUALIFIED_NAME => {
                let left = self.child(node, F::Left);
                let t = self.check_expression(left, 0);
                (false, self.get_widened_type(t))
            }
            k::IMPORT_TYPE => (false, self.get_type_from_type_node(node)),
            _ => return false,
        };
        if self.flags(t) & tf::ANY != 0 {
            return true;
        }
        let property = self.get_property_of_type(t, name);
        property != 0 && self.is_property_accessible(node, is_super, false, t, property)
    }

    /// `getJsxIntrinsicTagNamesAt`
    pub(crate) fn jsx_intrinsic_tag_names_at(&mut self, location: Node) -> Vec<SymbolId> {
        let intrinsics = self.jsx_type("IntrinsicElements", location);
        if intrinsics == 0 {
            Vec::new()
        } else {
            self.get_properties_of_type(intrinsics).to_vec()
        }
    }

    /// `getAmbientModules`: the globals named by a quoted module name.
    pub(crate) fn ambient_modules(&mut self) -> Vec<SymbolId> {
        let globals = self.globals;
        let mut modules = Vec::new();
        for symbol in self.table_symbols(globals) {
            let name = self.atoms.get(self.symbol(symbol).name);
            if name.len() >= 3 && name[0] == u16::from(b'"') && name[name.len() - 1] == u16::from(b'"') {
                modules.push(symbol);
            }
        }
        modules
    }

    /// Runs `ask` with the signatures remembered for the calls and functions around `node` set
    /// aside, as if none had been resolved.
    pub(crate) fn without_resolved_signature_caching<T>(&mut self, node: Node, ask: impl FnOnce(&mut Self) -> T) -> T {
        let mut signatures = Vec::new();
        let mut types = Vec::new();
        let mut current = self.call_like_or_function_like(node);
        while current.is_some() {
            signatures.push((current, self.node_links(current).resolved_signature));
            self.node_links_mut(current).resolved_signature = None;
            if matches!(self.kind(current), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
                let symbol = self.get_symbol_of_declaration(current);
                types.push((symbol, self.links(symbol).type_));
                self.links_mut(symbol).type_ = None;
            }
            let parent = self.parent(current);
            current = self.call_like_or_function_like(parent);
        }
        let result = ask(self);
        for (node, signature) in signatures {
            self.node_links_mut(node).resolved_signature = signature;
        }
        for (symbol, t) in types {
            self.links_mut(symbol).type_ = t;
        }
        result
    }

    pub(crate) fn call_like_or_function_like(&self, mut node: Node) -> Node {
        while node.is_some() {
            if self.is_call_like(node) || matches!(self.kind(node), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
                return node;
            }
            node = self.parent(node);
        }
        Node::NONE
    }

    fn is_call_like(&self, node: Node) -> bool {
        match self.kind(node) {
            k::CALL_EXPRESSION
            | k::NEW_EXPRESSION
            | k::TAGGED_TEMPLATE_EXPRESSION
            | k::DECORATOR
            | k::JSX_OPENING_ELEMENT
            | k::JSX_SELF_CLOSING_ELEMENT
            | k::JSX_OPENING_FRAGMENT => true,
            k::BINARY_EXPRESSION => self.kind(self.child(node, F::OperatorToken)) == k::INSTANCE_OF_KEYWORD,
            _ => false,
        }
    }

    /// `runWithInferenceBlockedFromSourceNode`: asks without inferring from `node`, which is
    /// still being written.
    pub(crate) fn with_inference_blocked<T>(&mut self, node: Node, ask: impl FnOnce(&mut Self) -> T) -> T {
        let mut call = node;
        while call.is_some() && !self.is_call_like(call) {
            call = self.parent(call);
        }
        let mut marked = Vec::new();
        if call.is_some() {
            let mut current = node;
            loop {
                marked.push(current);
                self.node_links_mut(current).skip_direct_inference = true;
                current = self.parent(current);
                if current.is_none() || current == call {
                    break;
                }
            }
        }
        let result = self.without_resolved_signature_caching(node, ask);
        for node in marked {
            self.node_links_mut(node).skip_direct_inference = false;
        }
        result
    }

    /// `getContextualType` as the service calls it. Its expression test only applies to synthesized
    /// nodes, so every parsed node is asked about.
    pub(crate) fn contextual_type_for_service(&mut self, node: Node, flags: u32) -> Option<TypeId> {
        if flags & 4 != 0 {
            self.with_inference_blocked(node, |c| c.get_contextual_type(node, flags))
        } else {
            self.get_contextual_type(node, flags)
        }
    }

    /// `getContextualTypeForArgumentAtIndex`
    pub(crate) fn contextual_type_for_argument_at_index(&mut self, call: Node, index: usize) -> Option<TypeId> {
        if self.kind(call) == k::CALL_EXPRESSION && self.kind(self.expression(call)) == k::IMPORT_KEYWORD {
            return Some(match index {
                0 => self.intrinsics.string,
                1 => self.get_global_type("ImportCallOptions", 0, false),
                _ => self.intrinsics.any,
            });
        }
        let resolving = self.resolving_signature;
        let signature = if self.node_links(call).resolved_signature == Some(resolving) {
            resolving
        } else {
            self.get_resolved_signature(call)
        };
        if self.is_jsx_opening_like(call) && index == 0 {
            return Some(self.jsx_props_type(signature, call));
        }
        let parameters = self.signatures[signature as usize].parameters.clone();
        let rest = parameters.len() as isize - 1;
        if self.signatures[signature as usize].flags & 1 != 0 && index as isize >= rest {
            let last = parameters[rest as usize];
            let t = self.get_type_of_symbol(last);
            let position = self.get_number_literal_type((index as isize - rest) as f64);
            let flags = crate::generated::flags::access_flags::CONTEXTUAL;
            return Some(self.get_indexed_access_type_or_undefined(t, position, flags).unwrap_or(self.intrinsics.unknown));
        }
        Some(self.get_type_at_position(signature, index))
    }

    /// The candidates for the literals a string argument could be: with inference from it blocked,
    /// and as if nothing had been resolved.
    pub(crate) fn candidate_signatures_for_literal_completions(&mut self, call: Node, editing: Node) -> Vec<SignatureId> {
        let mut candidates = self.with_inference_blocked(editing, |c| c.candidates_of_call(call));
        for candidate in self.without_resolved_signature_caching(editing, |c| c.candidates_of_call(call)) {
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
        candidates
    }

    fn candidates_of_call(&mut self, call: Node) -> Vec<SignatureId> {
        self.candidates_wanted = call;
        self.candidates_found.clear();
        self.resolve_signature_for_candidates(call, 0);
        self.candidates_wanted = Node::NONE;
        let mut found = std::mem::take(&mut self.candidates_found);
        let mut unique = ferroedit_ts_syntax::hash::HashSet::default();
        found.retain(|&s| unique.insert(s));
        found
    }

    /// `getTypeArgumentConstraint`
    pub(crate) fn type_argument_constraint(&mut self, node: Node) -> Option<TypeId> {
        let parent = self.parent(node);
        if !matches!(self.kind(parent), k::TYPE_REFERENCE | k::EXPRESSION_WITH_TYPE_ARGUMENTS) {
            return None;
        }
        let t = self.get_type_from_type_node(parent);
        if self.is_error_type(t) {
            return None;
        }
        let parameters = self.get_type_parameters_for_type_reference(parent, t)?;
        let nodes = self.elements(parent, F::TypeArguments);
        let index = nodes.iter().position(|&n| n == node)?;
        let parameter = parameters.get(index).copied()?;
        let constraint = self.get_constraint_of_type_parameter(parameter)?;
        let arguments: Vec<TypeId> = nodes.iter().map(|&n| self.get_type_from_type_node(n)).collect();
        let min = self.get_min_type_argument_count(&parameters);
        let js = self.is_in_js_file(parent);
        let filled = self.fill_missing_type_arguments(Some(arguments), &parameters, min, js);
        let mapper = self.create_type_mapper(parameters, Some(filled.into()));
        Some(self.instantiate_type(constraint, mapper))
    }

    /// `isTypeInvalidDueToUnionDiscriminant`
    pub(crate) fn is_type_invalid_due_to_union_discriminant(&mut self, contextual: TypeId, object: Node) -> bool {
        for property in self.elements(object, F::Properties) {
            let name = self.name(property);
            if name.is_none() {
                continue;
            }
            let name_type = self.get_literal_type_from_property_name(name);
            if !self.is_type_usable_as_property_name(name_type) {
                continue;
            }
            let name = self.get_property_name_from_type(name_type);
            let Some(expected) = self.get_type_of_property_of_type(contextual, name) else { continue };
            if self.is_literal_type(expected) {
                let actual = self.get_type_of_node(property);
                if !self.is_type_assignable_to(actual, expected) {
                    return true;
                }
            }
        }
        false
    }
}
