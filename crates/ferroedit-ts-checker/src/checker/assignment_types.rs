//! The type of a property declared by assigning to it: `getWidenedTypeForAssignmentDeclaration`,
//! for the expando properties of TypeScript files and everything JavaScript declares this way.

use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{object_flags as of, symbol_flags as sf, type_flags as tf, union_reduction};

impl<'p> Checker<'p> {
    pub(crate) fn get_widened_type_for_assignment_declaration(&mut self, symbol: SymbolId, resolved: SymbolId) -> TypeId {
        let value = self.symbol(symbol).value_declaration;
        let container = self.assigned_expando_initializer(value);
        if container.is_some() {
            if self.is_in_js_file(container) {
                let tag = u::js_doc_type_tag(self.tree(container), container.id);
                if tag != 0 {
                    let written = self.type_node(self.child(self.at(container, tag), F::TypeExpression));
                    if written.is_some() {
                        return self.get_type_from_type_node(written);
                    }
                }
            }
            if value.is_some() {
                if let Some(t) = self.get_js_container_object_type(value, symbol, container) {
                    return t;
                }
            }
            let t = self.check_expression_cached(container, 0);
            return self.get_widened_literal_type(t);
        }
        let mut found = None;
        let mut defined_in_constructor = false;
        let mut defined_in_method = false;
        if self.is_constructor_declared_property(symbol) {
            let constructor = self.get_declaring_constructor(symbol);
            found = self.get_flow_type_in_constructor(symbol, constructor);
        }
        if found.is_none() {
            let mut types: Vec<TypeId> = Vec::new();
            // Which of the types come from assignments in a constructor.
            let mut from_constructor: Vec<bool> = Vec::new();
            let mut annotated = None;
            for declaration in self.symbol(symbol).declarations.clone() {
                let expression = match self.kind(declaration) {
                    k::BINARY_EXPRESSION | k::CALL_EXPRESSION => declaration,
                    k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => {
                        let parent = self.parent(declaration);
                        if self.kind(parent) == k::BINARY_EXPRESSION {
                            parent
                        } else {
                            declaration
                        }
                    }
                    _ => continue,
                };
                let kind = if matches!(self.kind(expression), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
                    u::assignment_declaration_property_access_kind(self.tree(expression), expression.id)
                } else {
                    u::assignment_declaration_kind(self.tree(expression), expression.id)
                };
                let in_constructor = self.is_declaration_in_constructor(expression);
                if kind == u::assignment::THIS_PROPERTY
                    || self.kind(expression) == k::BINARY_EXPRESSION
                        && self.is_possibly_aliased_this_property(expression, kind)
                {
                    if in_constructor {
                        defined_in_constructor = true;
                    } else {
                        defined_in_method = true;
                    }
                }
                if self.kind(expression) != k::CALL_EXPRESSION {
                    annotated = self.annotated_type_for_assignment_declaration(annotated, expression, symbol, declaration);
                }
                if annotated.is_none() {
                    let t = if matches!(self.kind(expression), k::BINARY_EXPRESSION | k::CALL_EXPRESSION) {
                        self.initializer_type_of_assignment_declaration(symbol, resolved, expression, kind)
                    } else {
                        self.intrinsics.never
                    };
                    types.push(t);
                    from_constructor.push(in_constructor);
                }
            }
            found = annotated;
            if found.is_none() {
                if types.is_empty() {
                    return self.intrinsics.error;
                }
                let mut constructor_types: Vec<TypeId> = if defined_in_constructor {
                    types.iter().zip(&from_constructor).filter(|p| *p.1).map(|p| *p.0).collect()
                } else {
                    Vec::new()
                };
                if defined_in_method {
                    if let Some(t) = self.get_type_of_property_in_base_class(symbol) {
                        constructor_types.push(t);
                        defined_in_constructor = true;
                    }
                }
                let useful = constructor_types.iter().any(|&t| self.flags(t) & !tf::NULLABLE != 0);
                let source = if useful { &constructor_types } else { &types };
                found = Some(self.get_union_type_ex(source, union_reduction::LITERAL, 0, None, 0));
            }
        }
        let t = found.unwrap_or(self.intrinsics.error);
        let t = self.add_optionality(t, false, defined_in_method && !defined_in_constructor);
        let widened = self.get_widened_type(t);
        if value.is_some() && self.is_in_js_file(value) {
            let without = self.filter_type(widened, |c, t| c.flags(t) & !tf::NULLABLE != 0);
            if without == self.intrinsics.never {
                let any = self.intrinsics.any;
                self.report_implicit_any(value, any, None);
                return any;
            }
        }
        widened
    }

    /// `getJSContainerObjectType`: `var ns = {}` of a JavaScript file takes what is assigned
    /// into it.
    pub(crate) fn get_js_container_object_type(&mut self, mut declaration: Node, symbol: SymbolId, initializer: Node) -> Option<TypeId> {
        if !self.is_in_js_file(declaration)
            || initializer.is_none()
            || self.kind(initializer) != k::OBJECT_LITERAL_EXPRESSION
            || !self.elements(initializer, F::Properties).is_empty()
        {
            return None;
        }
        let exports = self.create_symbol_table();
        while declaration.is_some() && matches!(self.kind(declaration), k::BINARY_EXPRESSION | k::PROPERTY_ACCESS_EXPRESSION) {
            self.merge_exports_of_node(declaration, exports);
            let parent = self.parent(declaration);
            declaration = if self.kind(declaration) == k::BINARY_EXPRESSION { parent } else { self.parent(parent) };
        }
        self.merge_exports_of_node(declaration, exports);
        let none: List<SignatureId> = Vec::new().into();
        let t = self.create_anonymous_type(symbol, exports, none.clone(), none, Vec::new().into());
        self.ty_mut(t).object_flags |= of::JS_LITERAL;
        Some(t)
    }

    fn merge_exports_of_node(&mut self, node: Node, target: TableId) {
        if node.is_none() {
            return;
        }
        let symbol = self.node_symbol(node);
        if symbol != 0 {
            let exports = self.symbol(symbol).exports;
            if exports != 0 && !self.table_entries(exports).is_empty() {
                self.merge_symbol_table(target, exports, false, 0);
            }
        }
    }

    /// `getAssignedExpandoInitializer`, of a declaration written as an assignment.
    pub(crate) fn assigned_expando_initializer(&mut self, node: Node) -> Node {
        if node.is_none() {
            return Node::NONE;
        }
        let parent = self.parent(node);
        if parent.is_some() && self.kind(parent) == k::BINARY_EXPRESSION && self.operator(parent) == k::EQUALS_TOKEN {
            let left = self.child(parent, F::Left);
            let right = self.child(parent, F::Right);
            let prototype = u::is_prototype_access(self.tree(left), left.id);
            let found = self.expando_initializer_of(right, prototype);
            if found.is_some() {
                return found;
            }
            // `a.b = a.b || {}`
            if self.kind(right) == k::BINARY_EXPRESSION
                && matches!(self.operator(right), k::BAR_BAR_TOKEN | k::QUESTION_QUESTION_TOKEN)
            {
                let fallback = self.child(right, F::Right);
                let found = self.expando_initializer_of(fallback, prototype);
                let name = self.child(right, F::Left);
                if found.is_some() && self.is_same_entity_name(left, name) {
                    return found;
                }
            }
            return Node::NONE;
        }
        if self.kind(node) == k::CALL_EXPRESSION {
            let tree = self.tree(node);
            if u::is_bindable_object_define_property_call(tree, node.id) {
                let arguments = self.elements(node, F::Arguments);
                let prototype = self.text_u16(arguments[1]) == crate::checker::declared::utf16("prototype").as_slice();
                let descriptor = arguments[2];
                if self.kind(descriptor) == k::OBJECT_LITERAL_EXPRESSION {
                    for property in self.elements(descriptor, F::Properties) {
                        if self.kind(property) != k::PROPERTY_ASSIGNMENT {
                            continue;
                        }
                        let name = self.name(property);
                        let initializer = self.initializer(property);
                        if self.kind(name) == k::IDENTIFIER
                            && self.text_u16(name) == crate::checker::declared::utf16("value").as_slice()
                            && initializer.is_some()
                        {
                            let found = self.expando_initializer_of(initializer, prototype);
                            if found.is_some() {
                                return found;
                            }
                        }
                    }
                }
            }
        }
        Node::NONE
    }

    /// `isSameEntityName`, of the names an assignment can declare.
    pub(crate) fn is_same_entity_name(&self, name: Node, initializer: Node) -> bool {
        let literal = |n: Node| {
            matches!(self.kind(n), k::IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL)
        };
        if literal(name) && literal(initializer) {
            return self.text_u16(name) == self.text_u16(initializer);
        }
        let access = |n: Node| u::is_access_expression(self.tree(n), n.id);
        if matches!(self.kind(name), k::IDENTIFIER | k::PRIVATE_IDENTIFIER) && access(initializer) {
            // `var app = window.app || {}`
            let object = self.expression(initializer);
            let global = self.kind(object) == k::THIS_KEYWORD
                || self.kind(object) == k::IDENTIFIER
                    && ["window", "self", "global"].iter().any(|w| self.text_u16(object) == w.encode_utf16().collect::<Vec<_>>());
            if global {
                let written = if self.kind(initializer) == k::PROPERTY_ACCESS_EXPRESSION {
                    self.name(initializer)
                } else {
                    self.child(initializer, F::ArgumentExpression)
                };
                return self.is_same_entity_name(name, written);
            }
        }
        if access(name) && access(initializer) {
            let a = u::element_or_property_access_name(self.tree(name), name.id);
            let b = u::element_or_property_access_name(self.tree(initializer), initializer.id);
            return a.is_some() && a == b && self.is_same_entity_name(self.expression(name), self.expression(initializer));
        }
        false
    }

    pub(crate) fn expando_initializer_of(&self, initializer: Node, prototype: bool) -> Node {
        match self.kind(initializer) {
            k::CALL_EXPRESSION => {
                let expression = self.expression(initializer);
                let called = self.at(expression, u::skip_parentheses(self.tree(expression), expression.id));
                if matches!(self.kind(called), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION) {
                    initializer
                } else {
                    Node::NONE
                }
            }
            k::FUNCTION_EXPRESSION | k::CLASS_EXPRESSION | k::ARROW_FUNCTION => initializer,
            k::OBJECT_LITERAL_EXPRESSION if prototype || self.elements(initializer, F::Properties).is_empty() => initializer,
            _ => Node::NONE,
        }
    }

    pub(crate) fn is_constructor_declared_property(&mut self, symbol: SymbolId) -> bool {
        let value = self.symbol(symbol).value_declaration;
        if value.is_none() || self.kind(value) != k::BINARY_EXPRESSION {
            return false;
        }
        if let Some(known) = self.links(symbol).is_constructor_declared {
            return known;
        }
        self.links_mut(symbol).is_constructor_declared = Some(false);
        let mut result = self.get_declaring_constructor(symbol).is_some();
        if result {
            for declaration in self.symbol(symbol).declarations.clone() {
                if self.kind(declaration) != k::BINARY_EXPRESSION {
                    result = false;
                    break;
                }
                let kind = u::assignment_declaration_kind(self.tree(declaration), declaration.id);
                if !self.is_possibly_aliased_this_property(declaration, kind) {
                    result = false;
                    break;
                }
                let left = self.child(declaration, F::Left);
                if self.kind(left) == k::ELEMENT_ACCESS_EXPRESSION {
                    let argument = self.child(left, F::ArgumentExpression);
                    if !matches!(self.kind(argument), k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL) {
                        result = false;
                        break;
                    }
                }
                if self.annotated_type_for_assignment_declaration(None, declaration, symbol, declaration).is_some() {
                    result = false;
                    break;
                }
            }
        }
        self.links_mut(symbol).is_constructor_declared = Some(result);
        result
    }

    pub(crate) fn is_possibly_aliased_this_property(&mut self, declaration: Node, kind: u8) -> bool {
        if kind == u::assignment::THIS_PROPERTY {
            return true;
        }
        if !self.is_in_js_file(declaration) || kind != u::assignment::PROPERTY {
            return false;
        }
        let left = self.child(declaration, F::Left);
        let target = self.expression(left);
        if self.kind(target) != k::IDENTIFIER {
            return false;
        }
        let name = self.text(target);
        let symbol = self.resolve_name(left, name, sf::VALUE, None, true, false);
        if symbol == 0 {
            return false;
        }
        let value = self.symbol(symbol).value_declaration;
        value.is_some()
            && self.kind(value) == k::VARIABLE_DECLARATION
            && self.initializer(value).is_some()
            && self.kind(self.initializer(value)) == k::THIS_KEYWORD
    }

    fn is_declaration_in_constructor(&mut self, expression: Node) -> bool {
        let container = u::this_container(self.tree(expression), expression.id, false, false);
        let container = self.at(expression, container);
        match self.kind(container) {
            k::CONSTRUCTOR | k::FUNCTION_DECLARATION => true,
            k::FUNCTION_EXPRESSION => {
                let parent = self.parent(container);
                !(self.kind(parent) == k::BINARY_EXPRESSION
                    && u::assignment_declaration_kind(self.tree(parent), parent.id) == u::assignment::PROTOTYPE_PROPERTY)
            }
            _ => false,
        }
    }

    fn annotated_type_for_assignment_declaration(
        &mut self,
        declared: Option<TypeId>,
        expression: Node,
        symbol: SymbolId,
        declaration: Node,
    ) -> Option<TypeId> {
        let above = self.parent(expression);
        let annotation = self.get_effective_type_annotation_node(above);
        if annotation.is_some() {
            let t = self.get_type_from_type_node(annotation);
            let t = self.get_widened_type(t);
            match declared {
                None => return Some(t),
                Some(declared) => {
                    if !self.is_error_type(declared) && !self.is_error_type(t) && !self.is_type_identical_to(declared, t) {
                        self.error_next_variable_or_property_declaration_must_have_same_type(Node::NONE, declared, declaration, t);
                    }
                }
            }
        }
        let parent = self.symbol(symbol).parent;
        if parent != 0 && self.symbol(parent).value_declaration.is_some() {
            let owner = self.function_expression_parent_or_self(parent);
            let value = self.symbol(owner).value_declaration;
            if value.is_some() {
                let annotation = self.get_effective_type_annotation_node(value);
                if annotation.is_some() {
                    let t = self.get_type_from_type_node(annotation);
                    let name = self.symbol(symbol).name;
                    let property = self.get_property_of_type(t, name);
                    if property != 0 {
                        return Some(self.get_non_missing_type_of_symbol(property));
                    }
                }
            }
        }
        declared
    }

    /// The variable a function expression is assigned to stands for the function.
    pub(crate) fn function_expression_parent_or_self(&mut self, symbol: SymbolId) -> SymbolId {
        let value = self.symbol(symbol).value_declaration;
        if value.is_some() && matches!(self.kind(value), k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::CLASS_EXPRESSION) {
            let parent = self.parent(value);
            if self.kind(parent) == k::VARIABLE_DECLARATION {
                return self.node_symbol(parent);
            }
        }
        symbol
    }

    fn initializer_type_of_assignment_declaration(
        &mut self,
        symbol: SymbolId,
        resolved: SymbolId,
        expression: Node,
        kind: u8,
    ) -> TypeId {
        if self.kind(expression) == k::CALL_EXPRESSION {
            if resolved != 0 {
                return self.get_type_of_symbol(resolved);
            }
            let arguments = self.elements(expression, F::Arguments);
            let descriptor = self.check_expression_cached(arguments[2], 0);
            let value = self.atom("value");
            if let Some(t) = self.get_type_of_property_of_type(descriptor, value) {
                return t;
            }
            let get = self.atom("get");
            if let Some(getter) = self.get_type_of_property_of_type(descriptor, get) {
                if let Some(signature) = self.get_single_call_signature(getter) {
                    return self.get_return_type_of_signature(signature);
                }
            }
            let set = self.atom("set");
            if let Some(setter) = self.get_type_of_property_of_type(descriptor, set) {
                if let Some(signature) = self.get_single_call_signature(setter) {
                    return if self.signatures[signature as usize].parameters.is_empty() {
                        self.intrinsics.any
                    } else {
                        self.get_type_at_position(signature, 0)
                    };
                }
            }
            return self.intrinsics.any;
        }
        let left = self.child(expression, F::Left);
        let right = self.child(expression, F::Right);
        if self.kind(left) == k::PROPERTY_ACCESS_EXPRESSION
            && self.kind(self.expression(left)) == k::THIS_KEYWORD
            && self.has_matching_reference_inside(left, right)
        {
            return self.intrinsics.any;
        }
        let direct_export = kind == u::assignment::EXPORTS_PROPERTY
            && matches!(self.kind(left), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION)
            && {
                let target = self.expression(left);
                u::is_module_exports_access_expression(self.tree(target), target.id)
                    || u::is_exports_identifier(self.tree(target), target.id)
            };
        let t = if resolved != 0 {
            self.get_type_of_symbol(resolved)
        } else {
            let checked = self.check_expression_cached(right, 0);
            if direct_export {
                self.get_regular_type_of_literal_type(checked)
            } else {
                self.get_widened_literal_type(checked)
            }
        };
        if self.flags(t) & tf::OBJECT != 0 && kind == u::assignment::MODULE_EXPORTS && self.symbol(symbol).name == self.names.export_equals {
            return self.merged_module_exports_type(symbol, resolved, t);
        }
        if self.is_empty_array_literal_type(t) {
            let any_array = self.any_array_type;
            self.report_implicit_any(expression, any_array, None);
            return any_array;
        }
        t
    }

    /// Whether `this.x` is read within what is assigned to `this.x`.
    fn has_matching_reference_inside(&mut self, reference: Node, node: Node) -> bool {
        let mut children = Vec::new();
        self.tree(node).for_each_child(node.id, &mut |child| {
            children.push(child);
            false
        });
        for child in children {
            let child = self.at(node, child);
            if self.is_matching_reference(reference, child) || self.has_matching_reference_inside(reference, child) {
                return true;
            }
        }
        false
    }

    /// The type of `module.exports = {...}` with the later `exports.x = ...` in it.
    fn merged_module_exports_type(&mut self, symbol: SymbolId, resolved_symbol: SymbolId, t: TypeId) -> TypeId {
        let exported = self.resolve_structured_type_members(t);
        let members = self.create_symbol_table();
        for (name, s) in self.table_entries(exported.members) {
            self.table_set(members, name, s);
        }
        let initial_size = self.table_len(members);
        if resolved_symbol != 0 && self.symbol(resolved_symbol).exports == 0 {
            let table = self.create_symbol_table();
            self.sym(resolved_symbol).exports = table;
        }
        let from = if resolved_symbol != 0 { resolved_symbol } else { symbol };
        let from = self.symbol(from).exports;
        let entries = if from != 0 { self.table_entries(from) } else { Vec::new() };
        for (name, s) in entries {
            let present = self.table_get(members, name);
            if present != 0 && present != s && self.symbol(s).flags & sf::ALIAS == 0 {
                if self.symbol(s).flags & sf::VALUE != 0 && self.symbol(present).flags & sf::VALUE != 0 {
                    let first = self.symbol(s).value_declaration;
                    let second = self.symbol(present).value_declaration;
                    if first.is_some() && second.is_some() && first.file != second.file {
                        let written = self.atoms.get(self.symbol(s).name).to_vec();
                        let second_name = Some(self.name(second)).filter(|n| n.is_some()).unwrap_or(second);
                        let index = self.error(first, ferroedit_ts_syntax::diagnostics::Duplicate_identifier_0, &[&written]);
                        let related = self.diagnostic_for_node(second_name, ferroedit_ts_syntax::diagnostics::_0_was_also_declared_here, &[&written]);
                        self.diagnostics[index].related.push(related);
                        let index = self.error(second_name, ferroedit_ts_syntax::diagnostics::Duplicate_identifier_0, &[&written]);
                        let related = self.diagnostic_for_node(first, ferroedit_ts_syntax::diagnostics::_0_was_also_declared_here, &[&written]);
                        self.diagnostics[index].related.push(related);
                    }
                    let flags = self.symbol(s).flags | self.symbol(present).flags;
                    let union = self.create_symbol(flags, name);
                    let a = self.get_type_of_symbol(s);
                    let b = self.get_type_of_symbol(present);
                    let united = self.get_union_type(&[a, b]);
                    self.links_mut(union).type_ = Some(united);
                    let value = self.symbol(present).value_declaration;
                    let mut declarations = self.symbol(present).declarations.clone();
                    declarations.extend(self.symbol(s).declarations.iter().copied());
                    let target = self.sym(union);
                    target.value_declaration = value;
                    target.declarations = declarations;
                    self.table_set(members, name, union);
                } else {
                    let merged = self.merge_symbol(s, present, false);
                    self.table_set(members, name, merged);
                }
            } else {
                self.table_set(members, name, s);
            }
        }
        let size = self.table_len(members);
        let original = self.ty(t).symbol;
        let result = self.create_anonymous_type(
            if initial_size != size { 0 } else { original },
            members,
            exported.call_signatures.clone(),
            exported.construct_signatures.clone(),
            exported.index_infos.clone(),
        );
        if initial_size == size {
            if let Some(alias) = self.ty(t).alias.clone() {
                self.ty_mut(result).alias = Some(alias);
            }
            if self.object_flags(t) & of::REFERENCE != 0 {
                let symbol = self.ty(t).symbol;
                let arguments = self.get_type_arguments(t);
                let type_arguments = (!arguments.is_empty()).then_some(arguments);
                self.ty_mut(result).alias = Some(std::rc::Rc::new(super::data::Alias { symbol, type_arguments }));
            }
        }
        let mut flags = self.propagating_flags_of_types(&[t], 0);
        flags |= self.object_flags(t) & (of::JS_LITERAL | of::ARRAY_LITERAL | of::OBJECT_LITERAL);
        self.ty_mut(result).object_flags |= flags;
        let symbol_of_result = self.ty(result).symbol;
        if symbol_of_result != 0
            && self.symbol(symbol_of_result).flags & sf::CLASS != 0
            && t == self.get_declared_type_of_class_or_interface(symbol_of_result)
        {
            self.ty_mut(result).object_flags |= of::IS_CLASS_INSTANCE_CLONE;
        }
        result
    }
}
