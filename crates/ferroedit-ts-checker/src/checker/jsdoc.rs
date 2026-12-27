//! What JavaScript files write in their comments instead of TypeScript syntax.

use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::data::*;
use super::Checker;
use crate::generated::flags::{check_flags as cf, symbol_flags as sf};
use ferroedit_ts_syntax::diagnostics as d;

impl<'p> Checker<'p> {
    fn js_doc_tags_of(&self, node: Node) -> Vec<Node> {
        u::js_doc_tags(self.tree(node), node.id).into_iter().map(|t| self.at(node, t)).collect()
    }

    /// The type written in a tag's `{...}`.
    pub(crate) fn tag_type_node(&self, tag: Node) -> Node {
        let expression = self.child(tag, F::TypeExpression);
        if expression.is_none() {
            return Node::NONE;
        }
        self.child(expression, F::Type)
    }

    /// `getJSDocReturnType`
    pub(crate) fn js_doc_return_type(&self, node: Node) -> Node {
        let returns = self.js_doc_tags_of(node).into_iter().find(|&t| self.kind(t) == k::JS_DOC_RETURN_TAG);
        if let Some(tag) = returns {
            if self.child(tag, F::TypeExpression).is_some() {
                return self.tag_type_node(tag);
            }
        }
        let tag = u::js_doc_type_tag(self.tree(node), node.id);
        if tag != 0 {
            let written = self.tag_type_node(self.at(node, tag));
            if written.is_some() {
                if self.kind(written) == k::TYPE_LITERAL {
                    return match self.elements(written, F::Members).into_iter().find(|&m| self.kind(m) == k::CALL_SIGNATURE) {
                        Some(signature) => self.type_node(signature),
                        None => Node::NONE,
                    };
                }
                if matches!(self.kind(written), k::FUNCTION_TYPE | k::JS_DOC_FUNCTION_TYPE) {
                    return self.type_node(written);
                }
            }
        }
        Node::NONE
    }

    /// `getSignatureOfTypeTag`
    pub(crate) fn signature_of_type_tag(&mut self, node: Node) -> Option<SignatureId> {
        if !self.is_in_js_file(node) || !u::is_function_like(self.tree(node), node.id) {
            return None;
        }
        let tag = u::js_doc_type_tag(self.tree(node), node.id);
        if tag == 0 {
            return None;
        }
        let written = self.tag_type_node(self.at(node, tag));
        if written.is_none() {
            return None;
        }
        let t = self.get_type_from_type_node(written);
        self.get_single_call_signature(t)
    }

    /// `checkUnmatchedJSDocParameters`
    pub(crate) fn check_unmatched_js_doc_parameters(&mut self, node: Node) {
        let tags: Vec<Node> = self
            .js_doc_tags_of(node)
            .into_iter()
            .filter(|&t| self.kind(t) == k::JS_DOC_PARAMETER_TAG)
            .collect();
        if tags.is_empty() {
            return;
        }
        let is_js = self.is_in_js_file(node);
        let mut names = Vec::new();
        let mut patterns = Vec::new();
        for (index, parameter) in self.elements(node, F::Parameters).into_iter().enumerate() {
            let name = self.name(parameter);
            if self.kind(name) == k::IDENTIFIER {
                names.push(self.text(name));
            }
            if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
                patterns.push(index);
            }
        }
        if self.contains_arguments_reference(node) {
            let index = tags.len() - 1;
            let tag = tags[index];
            let name = self.name(tag);
            let written = self.tag_type_node(tag);
            if is_js
                && self.kind(name) == k::IDENTIFIER
                && written.is_some()
                && !names.contains(&self.text(name))
                && !patterns.contains(&index)
            {
                let t = self.get_type_from_type_node(written);
                if !self.is_array_type(t) {
                    let text = self.text_of_node(name);
                    self.error(
                        name,
                        d::JSDoc_param_tag_has_name_0_but_there_is_no_parameter_with_that_name_It_would_match_arguments_if_it_had_an_array_type,
                        &[&text],
                    );
                }
            }
            return;
        }
        for (index, tag) in tags.into_iter().enumerate() {
            let name = self.name(tag);
            if patterns.contains(&index) || self.kind(name) == k::IDENTIFIER && names.contains(&self.text(name)) {
                continue;
            }
            if self.kind(name) == k::QUALIFIED_NAME {
                if is_js {
                    let whole = self.entity_name_to_string(name);
                    let left = self.child(name, F::Left);
                    let left = self.entity_name_to_string(left);
                    self.error(name, d::Qualified_name_0_is_not_allowed_without_a_leading_param_object_1, &[&whole, &left]);
                }
            } else if self.tree(tag).node(tag.id).bits & ferroedit_ts_syntax::ast::bits::NAME_FIRST == 0 {
                let text = self.text_of_node(name);
                self.error_or_suggestion(is_js, name, d::JSDoc_param_tag_has_name_0_but_there_is_no_parameter_with_that_name, &[&text]);
            }
        }
    }

    /// `containsArgumentsReference`
    pub(crate) fn contains_arguments_reference(&mut self, node: Node) -> bool {
        let body = self.body(node);
        body.is_some() && self.reads_arguments(body)
    }

    fn reads_arguments(&mut self, node: Node) -> bool {
        match self.kind(node) {
            k::IDENTIFIER => {
                let text = self.text(node);
                return self.atom_text(text) == "arguments" && self.get_resolved_symbol(node) == self.arguments_symbol;
            }
            k::PROPERTY_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => {
                let name = self.name(node);
                return self.kind(name) == k::COMPUTED_PROPERTY_NAME && self.reads_arguments(name);
            }
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => {
                let expression = self.expression(node);
                return self.reads_arguments(expression);
            }
            k::PROPERTY_ASSIGNMENT => {
                let initializer = self.initializer(node);
                return initializer.is_some() && self.reads_arguments(initializer);
            }
            _ => {}
        }
        if u::is_part_of_type_node(self.tree(node), node.id) {
            return false;
        }
        let mut children = Vec::new();
        self.tree(node).for_each_child(node.id, &mut |child| {
            children.push(child);
            false
        });
        children.into_iter().any(|child| {
            let child = self.at(node, child);
            self.reads_arguments(child)
        })
    }

    /// `getJSDocType`
    pub(crate) fn js_doc_type_of(&self, node: Node) -> Node {
        let tags = self.js_doc_tags_of(node);
        if let Some(&tag) = tags.iter().find(|&&t| self.kind(t) == k::JS_DOC_TYPE_TAG) {
            return self.tag_type_node(tag);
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

    pub(crate) fn get_type_for_declaration_from_js_doc_comment(&mut self, node: Node) -> Option<TypeId> {
        let written = self.js_doc_type_of(node);
        written.is_some().then(|| self.get_type_from_type_node(written))
    }

    pub(crate) fn js_doc_overload_tags(&self, node: Node) -> Vec<Node> {
        self.js_doc_tags_of(node).into_iter().filter(|&t| self.kind(t) == k::JS_DOC_OVERLOAD_TAG).collect()
    }

    /// `isCommonJsRequire`
    pub(crate) fn is_common_js_require(&mut self, node: Node) -> bool {
        if !self.is_require_call(node, true) {
            return false;
        }
        let expression = self.expression(node);
        let name = self.text(expression);
        let required = self.resolve_name(expression, name, sf::VALUE, None, true, false);
        if required == self.require_symbol {
            return true;
        }
        if required == 0 || self.symbol(required).flags & sf::ALIAS != 0 {
            return false;
        }
        let flags = self.symbol(required).flags;
        let kind = if flags & sf::FUNCTION != 0 {
            k::FUNCTION_DECLARATION
        } else if flags & sf::VARIABLE != 0 {
            k::VARIABLE_DECLARATION
        } else {
            return false;
        };
        let declaration = self.get_declaration_of_kind(required, kind);
        declaration.is_some() && self.node_flags(declaration) & ferroedit_ts_syntax::ast::flags::AMBIENT != 0
    }

    /// `resolveExternalModuleTypeByLiteral`
    pub(crate) fn module_type_by_literal(&mut self, name: Node) -> TypeId {
        let module = self.resolve_external_module_name(name, name, false);
        if module != 0 {
            let resolved = self.resolve_external_module_symbol(module, false);
            if resolved != 0 {
                return self.get_type_of_symbol(resolved);
            }
        }
        self.intrinsics.any
    }

    /// A function of a JavaScript file that says nothing about its types.
    pub(crate) fn is_untyped_javascript_signature(&mut self, declaration: Node) -> bool {
        let value = matches!(
            self.kind(declaration),
            k::FUNCTION_DECLARATION
                | k::FUNCTION_EXPRESSION
                | k::ARROW_FUNCTION
                | k::METHOD_DECLARATION
                | k::GET_ACCESSOR
                | k::SET_ACCESSOR
                | k::CONSTRUCTOR
        );
        value
            && u::immediately_invoked_function_expression(self.tree(declaration), declaration.id) == 0
            && !self.js_doc_tags_of(declaration).into_iter().any(|t| self.kind(t) == k::JS_DOC_PARAMETER_TAG)
            && !self.elements(declaration, F::Parameters).into_iter().any(|p| self.js_doc_type_of(p).is_some())
            && self.js_doc_type_of(declaration).is_none()
            && self.get_contextual_signature_for_function_like_declaration(declaration).is_none()
    }

    /// `maybeAddJsSyntheticRestParameter`: a body that reads `arguments` takes any number.
    pub(crate) fn add_js_synthetic_rest_parameter(&mut self, declaration: Node, parameters: &mut Vec<SymbolId>) -> bool {
        if self.kind(declaration) == k::JS_DOC_SIGNATURE || !self.contains_arguments_reference(declaration) {
            return false;
        }
        let tags: Vec<Node> = match self.elements(declaration, F::Parameters).last() {
            Some(&last) => u::js_doc_parameter_tags(self.tree(last), last.id).into_iter().map(|t| self.at(last, t)).collect(),
            None => self.js_doc_tags_of(declaration).into_iter().filter(|&t| self.kind(t) == k::JS_DOC_PARAMETER_TAG).collect(),
        };
        let variadic = tags.into_iter().map(|t| self.tag_type_node(t)).find(|&t| t.is_some() && self.kind(t) == k::JS_DOC_VARIADIC_TYPE);
        let name = self.atom("args");
        let symbol = self.create_symbol_with(sf::FUNCTION_SCOPED_VARIABLE, name, cf::REST_PARAMETER);
        let t = match variadic {
            Some(written) => {
                let element = self.type_node(written);
                let element = self.get_type_from_type_node(element);
                self.create_array_type(element, false)
            }
            None => self.any_array_type,
        };
        self.links_mut(symbol).type_ = Some(t);
        if variadic.is_some() {
            parameters.pop();
        }
        parameters.push(symbol);
        true
    }

    /// `getTypeForThisExpressionFromJSDoc`
    pub(crate) fn this_type_from_js_doc(&mut self, node: Node) -> Option<TypeId> {
        if let Some(&tag) = self.js_doc_tags_of(node).iter().find(|&&t| self.kind(t) == k::JS_DOC_THIS_TAG) {
            let written = self.tag_type_node(tag);
            if written.is_some() {
                return Some(self.get_type_from_type_node(written));
            }
        }
        let signature = self.signature_of_type_tag(node)?;
        self.get_this_type_of_signature(signature)
    }

    /// `getClassNameFromPrototypeMethod`: the `C` of `C.prototype.m = function () {}`.
    pub(crate) fn class_name_from_prototype_method(&self, container: Node) -> Node {
        let tree = self.tree(container);
        let kind_of = |n: Node| u::assignment_declaration_kind(tree, n.id);
        let kind = self.kind(container);
        let parent = self.parent(container);
        let is_binary = |n: Node| n.is_some() && self.kind(n) == k::BINARY_EXPRESSION;
        let is_literal = |n: Node| n.is_some() && self.kind(n) == k::OBJECT_LITERAL_EXPRESSION;
        let left = |n: Node| self.child(n, F::Left);
        let accessor_name = |n: Node| {
            n.is_some() && self.kind(n) == k::IDENTIFIER && {
                let text = self.text_u16(n);
                ["value", "get", "set"].iter().any(|w| text == w.encode_utf16().collect::<Vec<_>>())
            }
        };
        let defined_on = |call: Node, literal: Node| {
            if call.is_some() && self.kind(call) == k::CALL_EXPRESSION {
                let arguments = self.elements(call, F::Arguments);
                if arguments.len() > 2
                    && arguments[2] == literal
                    && kind_of(call) == u::assignment::OBJECT_DEFINE_PROTOTYPE_PROPERTY
                {
                    return self.expression(arguments[0]);
                }
            }
            Node::NONE
        };
        if kind == k::FUNCTION_EXPRESSION && is_binary(parent) && kind_of(parent) == u::assignment::PROTOTYPE_PROPERTY {
            return self.expression(self.expression(left(parent)));
        }
        if kind == k::METHOD_DECLARATION && is_literal(parent) {
            let outer = self.parent(parent);
            if is_binary(outer) && kind_of(outer) == u::assignment::PROTOTYPE {
                return self.expression(left(outer));
            }
            if accessor_name(self.name(container)) {
                return defined_on(self.parent(parent), parent);
            }
        }
        if kind == k::FUNCTION_EXPRESSION && parent.is_some() && self.kind(parent) == k::PROPERTY_ASSIGNMENT {
            let literal = self.parent(parent);
            if is_literal(literal) {
                let outer = self.parent(literal);
                if is_binary(outer) && kind_of(outer) == u::assignment::PROTOTYPE {
                    return self.expression(left(outer));
                }
                if accessor_name(self.name(parent)) {
                    return defined_on(outer, literal);
                }
            }
        }
        Node::NONE
    }

    /// The type of the `module` of a CommonJS file: `{ exports: typeof file }`.
    pub(crate) fn module_exports_symbol_type(&mut self, symbol: SymbolId) -> TypeId {
        let declaration = self.symbol(symbol).value_declaration;
        let source_file = self.at(declaration, self.tree(declaration).root);
        let file = self.get_symbol_of_declaration(source_file);
        let flags = self.symbol(file).flags;
        let name = self.atom("exports");
        let result = self.create_symbol(flags, name);
        let declarations = self.symbol(file).declarations.clone();
        let value = self.symbol(file).value_declaration;
        let members = self.symbol(file).members;
        let exports = self.symbol(file).exports;
        let members = if members != 0 { self.clone_table(members) } else { 0 };
        let exports = if exports != 0 { self.clone_table(exports) } else { 0 };
        let s = self.sym(result);
        s.declarations = declarations;
        s.parent = symbol;
        s.value_declaration = value;
        s.members = members;
        s.exports = exports;
        self.links_mut(result).target = file;
        let table = self.create_symbol_table();
        self.table_set(table, name, result);
        let none: List<SignatureId> = Vec::new().into();
        self.create_anonymous_type(symbol, table, none.clone(), none, Vec::new().into())
    }

    pub(crate) fn is_js_doc_type_reference(&self, node: Node) -> bool {
        self.node_flags(node) & ferroedit_ts_syntax::ast::flags::JSDOC != 0
            && matches!(self.kind(node), k::TYPE_REFERENCE | k::IMPORT_TYPE)
    }

    /// `getExpandoSymbol`: the function or class a JavaScript variable is named after.
    pub(crate) fn get_expando_symbol(&mut self, symbol: SymbolId) -> SymbolId {
        let declaration = self.symbol(symbol).value_declaration;
        if declaration.is_none()
            || !self.is_in_js_file(declaration)
            || self.symbol(symbol).flags & sf::TYPE_ALIAS != 0
            || self.expando_initializer_of(declaration, false).is_some()
        {
            return 0;
        }
        let initializer = if self.kind(declaration) == k::VARIABLE_DECLARATION {
            let written = self.get_effective_initializer(declaration);
            if written.is_none() {
                Node::NONE
            } else {
                let name = self.name(declaration);
                let prototype = u::is_prototype_access(self.tree(name), name.id);
                self.expando_initializer_of(written, prototype)
            }
        } else {
            self.assigned_expando_initializer(declaration)
        };
        if initializer.is_some() {
            let own = self.node_symbol(initializer);
            let own = self.get_merged_symbol(own);
            if own != 0 {
                return self.merge_js_symbols(own, symbol);
            }
        }
        0
    }

    /// The meanings JSDoc gives to names like `String`, `function` or `Object<K, V>`.
    pub(crate) fn intended_type_from_js_doc_reference(&mut self, node: Node) -> Option<TypeId> {
        let name = self.child(node, F::TypeName);
        if name.is_none() || self.kind(name) != k::IDENTIFIER {
            return None;
        }
        let text = String::from_utf16_lossy(&self.text_u16(name));
        let arguments = self.elements(node, F::TypeArguments);
        let implicit_allowed = !self.program.options.no_implicit_any();
        let simple = match text.as_str() {
            "String" => Some(self.intrinsics.string),
            "Number" => Some(self.intrinsics.number),
            "BigInt" => Some(self.intrinsics.bigint),
            "Boolean" => Some(self.intrinsics.boolean),
            "Void" => Some(self.intrinsics.void),
            "Undefined" => Some(self.intrinsics.undefined),
            "Null" => Some(self.intrinsics.null),
            "Function" | "function" => Some(self.global_function_type),
            _ => None,
        };
        if simple.is_some() {
            self.check_no_type_arguments(node, 0);
            return simple;
        }
        match text.as_str() {
            "array" => (arguments.is_empty() && implicit_allowed).then_some(self.any_array_type),
            "promise" => {
                if arguments.is_empty() && implicit_allowed {
                    let any = self.intrinsics.any;
                    Some(self.create_promise_type(any))
                } else {
                    None
                }
            }
            "Object" => {
                if arguments.len() == 2 {
                    if matches!(self.kind(arguments[0]), k::STRING_KEYWORD | k::NUMBER_KEYWORD) {
                        let key = self.get_type_from_type_node(arguments[0]);
                        let value = self.get_type_from_type_node(arguments[1]);
                        let mut infos = Vec::new();
                        if key == self.intrinsics.string || key == self.intrinsics.number {
                            infos.push(self.create_index_info(key, value, false, Node::NONE, 0));
                        }
                        let none: List<SignatureId> = Vec::new().into();
                        let table = self.empty_symbols;
                        return Some(self.create_anonymous_type(0, table, none.clone(), none, infos.into()));
                    }
                    return Some(self.intrinsics.any);
                }
                self.check_no_type_arguments(node, 0);
                implicit_allowed.then_some(self.intrinsics.any)
            }
            _ => None,
        }
    }

    /// The `this` types of JavaScript: prototype object literals, prototype methods and constructors.
    pub(crate) fn js_this_type(&mut self, node: Node, container: Node) -> Option<TypeId> {
        if !self.is_in_js_file(node) {
            return None;
        }
        let parent = self.parent(container);
        let prototype_owner = |c: &mut Checker<'p>, assignment: Node| {
            let left = c.child(assignment, F::Left);
            let symbol = c.node_symbol(left);
            let owner = c.symbol(symbol).parent;
            if owner == 0 {
                return None;
            }
            let declared = c.get_declared_type_of_class_or_interface(owner);
            Some(c.object(declared).this_type)
        };
        if parent.is_some() && self.kind(parent) == k::OBJECT_LITERAL_EXPRESSION {
            let outer = self.parent(parent);
            if outer.is_some()
                && self.kind(outer) == k::BINARY_EXPRESSION
                && u::assignment_declaration_kind(self.tree(outer), outer.id) == u::assignment::PROTOTYPE
            {
                return prototype_owner(self, outer);
            }
        }
        if self.node_flags(node) & ferroedit_ts_syntax::ast::flags::JSDOC != 0 {
            let host = u::effective_js_doc_host(self.tree(node), node.id);
            let host = if host == 0 { Node::NONE } else { self.at(node, host) };
            if host.is_some() && self.kind(host) == k::FUNCTION_EXPRESSION {
                let above = self.parent(host);
                if above.is_some()
                    && self.kind(above) == k::BINARY_EXPRESSION
                    && u::assignment_declaration_kind(self.tree(above), above.id) == u::assignment::PROTOTYPE_PROPERTY
                {
                    return prototype_owner(self, above);
                }
            }
        }
        if self.is_js_constructor(container) && self.is_node_descendant_of(node, self.body(container)) {
            let symbol = self.get_symbol_of_declaration(container);
            let declared = self.get_declared_type_of_class_or_interface(symbol);
            return Some(self.object(declared).this_type);
        }
        None
    }

    /// `resolveEntityNameFromAssignmentDeclaration`: a name in the JSDoc of a prototype member.
    pub(crate) fn resolve_entity_name_from_assignment_declaration(&mut self, name: Node, meaning: u32) -> SymbolId {
        let parent = self.parent(name);
        if parent.is_none() || !self.is_js_doc_type_reference(parent) {
            return 0;
        }
        let location = self.assignment_declaration_location(parent);
        if location.is_none() {
            return 0;
        }
        let text = self.text(name);
        self.resolve_name(location, text, meaning, None, true, false)
    }

    fn assignment_declaration_location(&mut self, node: Node) -> Node {
        let mut current = node;
        while current.is_some()
            && (u::is_js_doc_node_kind(self.kind(current)) || self.node_flags(current) & ferroedit_ts_syntax::ast::flags::JSDOC != 0)
        {
            if u::is_js_doc_type_alias(self.tree(current), current.id) {
                return Node::NONE;
            }
            current = self.parent(current);
        }
        let tree = self.tree(node);
        let kind_of = |n: Node| u::assignment_declaration_kind(tree, n.id);
        let host = u::js_doc_host(tree, node.id);
        if host != 0 {
            let host = self.at(node, host);
            let is_binary = |c: &Self, n: Node| n.is_some() && c.kind(n) == k::BINARY_EXPRESSION;
            if self.kind(host) == k::EXPRESSION_STATEMENT {
                let expression = self.expression(host);
                if is_binary(self, expression) && kind_of(expression) == u::assignment::PROTOTYPE_PROPERTY {
                    let left = self.child(expression, F::Left);
                    let symbol = self.get_symbol_of_declaration(left);
                    if symbol != 0 {
                        return self.declaration_of_js_prototype_container(symbol);
                    }
                }
            }
            let parent = self.parent(host);
            if self.kind(host) == k::FUNCTION_EXPRESSION
                && is_binary(self, parent)
                && kind_of(parent) == u::assignment::PROTOTYPE_PROPERTY
                && self.kind(self.parent(parent)) == k::EXPRESSION_STATEMENT
            {
                let left = self.child(parent, F::Left);
                let symbol = self.get_symbol_of_declaration(left);
                if symbol != 0 {
                    return self.declaration_of_js_prototype_container(symbol);
                }
            }
            if parent.is_some()
                && (u::is_object_literal_method(tree, host.id) || self.kind(host) == k::PROPERTY_ASSIGNMENT)
            {
                let above = self.parent(parent);
                if is_binary(self, above) && kind_of(above) == u::assignment::PROTOTYPE {
                    let left = self.child(above, F::Left);
                    let symbol = self.get_symbol_of_declaration(left);
                    if symbol != 0 {
                        return self.declaration_of_js_prototype_container(symbol);
                    }
                }
            }
        }
        let signature = u::effective_js_doc_host(tree, node.id);
        if signature != 0 {
            let signature = self.at(node, signature);
            if self.is_function_like(signature) {
                let symbol = self.get_symbol_of_declaration(signature);
                if symbol != 0 {
                    return self.symbol(symbol).value_declaration;
                }
            }
        }
        Node::NONE
    }

    fn declaration_of_js_prototype_container(&mut self, symbol: SymbolId) -> Node {
        let parent = self.symbol(symbol).parent;
        let declaration = if parent == 0 { Node::NONE } else { self.symbol(parent).value_declaration };
        if declaration.is_none() {
            return Node::NONE;
        }
        let initializer = match self.kind(declaration) {
            k::BINARY_EXPRESSION | k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::IDENTIFIER | k::CALL_EXPRESSION => {
                self.assigned_expando_initializer(declaration)
            }
            k::VARIABLE_DECLARATION
            | k::PARAMETER
            | k::BINDING_ELEMENT
            | k::PROPERTY_DECLARATION
            | k::PROPERTY_ASSIGNMENT
            | k::ENUM_MEMBER => {
                let written = self.get_effective_initializer(declaration);
                let name = self.name(declaration);
                if written.is_some() && name.is_some() {
                    let prototype = u::is_prototype_access(self.tree(name), name.id);
                    self.expando_initializer_of(written, prototype)
                } else {
                    Node::NONE
                }
            }
            _ => Node::NONE,
        };
        if initializer.is_some() {
            initializer
        } else {
            declaration
        }
    }

    /// A parenthesized expression with `@satisfies` or `@type` in its comment.
    pub(crate) fn check_js_doc_cast(&mut self, node: Node, mode: u32) -> Option<TypeId> {
        let tags = self.js_doc_tags_of(node);
        if let Some(&tag) = tags.iter().find(|&&t| self.kind(t) == k::JS_DOC_SATISFIES_TAG) {
            let written = self.tag_type_node(tag);
            if written.is_some() {
                let expression = self.expression(node);
                return Some(self.check_satisfies_expression_worker(expression, written, mode));
            }
        }
        if u::is_js_doc_type_assertion(self.tree(node), node.id) {
            let written = self.js_doc_type_of(node);
            return Some(self.check_assertion_worker(node, written, mode));
        }
        None
    }
}

/// `plainJSErrors`: what is reported for a JavaScript file nobody asked to check.
pub(crate) const PLAIN_JS_ERRORS: [u32; 92] = [
    ferroedit_ts_syntax::diagnostics::Cannot_redeclare_block_scoped_variable_0.code,
    ferroedit_ts_syntax::diagnostics::A_module_cannot_have_multiple_default_exports.code,
    ferroedit_ts_syntax::diagnostics::Another_export_default_is_here.code,
    ferroedit_ts_syntax::diagnostics::The_first_export_default_is_here.code,
    ferroedit_ts_syntax::diagnostics::Identifier_expected_0_is_a_reserved_word_at_the_top_level_of_a_module.code,
    ferroedit_ts_syntax::diagnostics::Identifier_expected_0_is_a_reserved_word_in_strict_mode_Modules_are_automatically_in_strict_mode.code,
    ferroedit_ts_syntax::diagnostics::Identifier_expected_0_is_a_reserved_word_that_cannot_be_used_here.code,
    ferroedit_ts_syntax::diagnostics::constructor_is_a_reserved_word.code,
    ferroedit_ts_syntax::diagnostics::delete_cannot_be_called_on_an_identifier_in_strict_mode.code,
    ferroedit_ts_syntax::diagnostics::Code_contained_in_a_class_is_evaluated_in_JavaScript_s_strict_mode_which_does_not_allow_this_use_of_0_For_more_information_see_https_Colon_Slash_Slashdeveloper_mozilla_org_Slashen_US_Slashdocs_SlashWeb_SlashJavaScript_SlashReference_SlashStrict_mode.code,
    ferroedit_ts_syntax::diagnostics::Invalid_use_of_0_Modules_are_automatically_in_strict_mode.code,
    ferroedit_ts_syntax::diagnostics::Invalid_use_of_0_in_strict_mode.code,
    ferroedit_ts_syntax::diagnostics::A_label_is_not_allowed_here.code,
    ferroedit_ts_syntax::diagnostics::with_statements_are_not_allowed_in_strict_mode.code,
    ferroedit_ts_syntax::diagnostics::A_break_statement_can_only_be_used_within_an_enclosing_iteration_or_switch_statement.code,
    ferroedit_ts_syntax::diagnostics::A_break_statement_can_only_jump_to_a_label_of_an_enclosing_statement.code,
    ferroedit_ts_syntax::diagnostics::A_class_declaration_without_the_default_modifier_must_have_a_name.code,
    ferroedit_ts_syntax::diagnostics::A_class_member_cannot_have_the_0_keyword.code,
    ferroedit_ts_syntax::diagnostics::A_comma_expression_is_not_allowed_in_a_computed_property_name.code,
    ferroedit_ts_syntax::diagnostics::A_continue_statement_can_only_be_used_within_an_enclosing_iteration_statement.code,
    ferroedit_ts_syntax::diagnostics::A_continue_statement_can_only_jump_to_a_label_of_an_enclosing_iteration_statement.code,
    ferroedit_ts_syntax::diagnostics::A_continue_statement_can_only_jump_to_a_label_of_an_enclosing_iteration_statement.code,
    ferroedit_ts_syntax::diagnostics::A_default_clause_cannot_appear_more_than_once_in_a_switch_statement.code,
    ferroedit_ts_syntax::diagnostics::A_default_export_must_be_at_the_top_level_of_a_file_or_module_declaration.code,
    ferroedit_ts_syntax::diagnostics::A_definite_assignment_assertion_is_not_permitted_in_this_context.code,
    ferroedit_ts_syntax::diagnostics::A_destructuring_declaration_must_have_an_initializer.code,
    ferroedit_ts_syntax::diagnostics::A_get_accessor_cannot_have_parameters.code,
    ferroedit_ts_syntax::diagnostics::A_rest_element_cannot_contain_a_binding_pattern.code,
    ferroedit_ts_syntax::diagnostics::A_rest_element_cannot_have_a_property_name.code,
    ferroedit_ts_syntax::diagnostics::A_rest_element_cannot_have_an_initializer.code,
    ferroedit_ts_syntax::diagnostics::A_rest_element_must_be_last_in_a_destructuring_pattern.code,
    ferroedit_ts_syntax::diagnostics::A_rest_parameter_cannot_have_an_initializer.code,
    ferroedit_ts_syntax::diagnostics::A_rest_parameter_must_be_last_in_a_parameter_list.code,
    ferroedit_ts_syntax::diagnostics::A_rest_parameter_or_binding_pattern_may_not_have_a_trailing_comma.code,
    ferroedit_ts_syntax::diagnostics::A_return_statement_cannot_be_used_inside_a_class_static_block.code,
    ferroedit_ts_syntax::diagnostics::A_set_accessor_cannot_have_rest_parameter.code,
    ferroedit_ts_syntax::diagnostics::A_set_accessor_must_have_exactly_one_parameter.code,
    ferroedit_ts_syntax::diagnostics::An_export_declaration_can_only_be_used_at_the_top_level_of_a_module.code,
    ferroedit_ts_syntax::diagnostics::An_export_declaration_cannot_have_modifiers.code,
    ferroedit_ts_syntax::diagnostics::An_import_declaration_can_only_be_used_at_the_top_level_of_a_module.code,
    ferroedit_ts_syntax::diagnostics::An_import_declaration_cannot_have_modifiers.code,
    ferroedit_ts_syntax::diagnostics::An_object_member_cannot_be_declared_optional.code,
    ferroedit_ts_syntax::diagnostics::Argument_of_dynamic_import_cannot_be_spread_element.code,
    ferroedit_ts_syntax::diagnostics::Cannot_assign_to_private_method_0_Private_methods_are_not_writable.code,
    ferroedit_ts_syntax::diagnostics::Cannot_redeclare_identifier_0_in_catch_clause.code,
    ferroedit_ts_syntax::diagnostics::Catch_clause_variable_cannot_have_an_initializer.code,
    ferroedit_ts_syntax::diagnostics::Class_decorators_can_t_be_used_with_static_private_identifier_Consider_removing_the_experimental_decorator.code,
    ferroedit_ts_syntax::diagnostics::Classes_can_only_extend_a_single_class.code,
    ferroedit_ts_syntax::diagnostics::Classes_may_not_have_a_field_named_constructor.code,
    ferroedit_ts_syntax::diagnostics::Did_you_mean_to_use_a_Colon_An_can_only_follow_a_property_name_when_the_containing_object_literal_is_part_of_a_destructuring_pattern.code,
    ferroedit_ts_syntax::diagnostics::Duplicate_label_0.code,
    ferroedit_ts_syntax::diagnostics::Dynamic_imports_can_only_accept_a_module_specifier_and_an_optional_set_of_attributes_as_arguments.code,
    ferroedit_ts_syntax::diagnostics::for_await_loops_cannot_be_used_inside_a_class_static_block.code,
    ferroedit_ts_syntax::diagnostics::JSX_attributes_must_only_be_assigned_a_non_empty_expression.code,
    ferroedit_ts_syntax::diagnostics::JSX_elements_cannot_have_multiple_attributes_with_the_same_name.code,
    ferroedit_ts_syntax::diagnostics::JSX_expressions_may_not_use_the_comma_operator_Did_you_mean_to_write_an_array.code,
    ferroedit_ts_syntax::diagnostics::JSX_property_access_expressions_cannot_include_JSX_namespace_names.code,
    ferroedit_ts_syntax::diagnostics::Jump_target_cannot_cross_function_boundary.code,
    ferroedit_ts_syntax::diagnostics::Line_terminator_not_permitted_before_arrow.code,
    ferroedit_ts_syntax::diagnostics::Modifiers_cannot_appear_here.code,
    ferroedit_ts_syntax::diagnostics::Only_a_single_variable_declaration_is_allowed_in_a_for_in_statement.code,
    ferroedit_ts_syntax::diagnostics::Only_a_single_variable_declaration_is_allowed_in_a_for_of_statement.code,
    ferroedit_ts_syntax::diagnostics::Private_identifiers_are_not_allowed_outside_class_bodies.code,
    ferroedit_ts_syntax::diagnostics::Private_identifiers_are_only_allowed_in_class_bodies_and_may_only_be_used_as_part_of_a_class_member_declaration_property_access_or_on_the_left_hand_side_of_an_in_expression.code,
    ferroedit_ts_syntax::diagnostics::Property_0_is_not_accessible_outside_class_1_because_it_has_a_private_identifier.code,
    ferroedit_ts_syntax::diagnostics::Tagged_template_expressions_are_not_permitted_in_an_optional_chain.code,
    ferroedit_ts_syntax::diagnostics::The_left_hand_side_of_a_for_of_statement_may_not_be_async.code,
    ferroedit_ts_syntax::diagnostics::The_variable_declaration_of_a_for_in_statement_cannot_have_an_initializer.code,
    ferroedit_ts_syntax::diagnostics::The_variable_declaration_of_a_for_of_statement_cannot_have_an_initializer.code,
    ferroedit_ts_syntax::diagnostics::Trailing_comma_not_allowed.code,
    ferroedit_ts_syntax::diagnostics::Variable_declaration_list_cannot_be_empty.code,
    ferroedit_ts_syntax::diagnostics::_0_and_1_operations_cannot_be_mixed_without_parentheses.code,
    ferroedit_ts_syntax::diagnostics::_0_expected.code,
    ferroedit_ts_syntax::diagnostics::_0_is_not_a_valid_meta_property_for_keyword_1_Did_you_mean_2.code,
    ferroedit_ts_syntax::diagnostics::_0_list_cannot_be_empty.code,
    ferroedit_ts_syntax::diagnostics::_0_modifier_already_seen.code,
    ferroedit_ts_syntax::diagnostics::_0_modifier_cannot_appear_on_a_constructor_declaration.code,
    ferroedit_ts_syntax::diagnostics::_0_modifier_cannot_appear_on_a_module_or_namespace_element.code,
    ferroedit_ts_syntax::diagnostics::_0_modifier_cannot_appear_on_a_parameter.code,
    ferroedit_ts_syntax::diagnostics::_0_modifier_cannot_appear_on_class_elements_of_this_kind.code,
    ferroedit_ts_syntax::diagnostics::_0_modifier_cannot_be_used_here.code,
    ferroedit_ts_syntax::diagnostics::_0_modifier_must_precede_1_modifier.code,
    ferroedit_ts_syntax::diagnostics::_0_declarations_can_only_be_declared_inside_a_block.code,
    ferroedit_ts_syntax::diagnostics::_0_declarations_must_be_initialized.code,
    ferroedit_ts_syntax::diagnostics::extends_clause_already_seen.code,
    ferroedit_ts_syntax::diagnostics::let_is_not_allowed_to_be_used_as_a_name_in_let_or_const_declarations.code,
    ferroedit_ts_syntax::diagnostics::Class_constructor_may_not_be_a_generator.code,
    ferroedit_ts_syntax::diagnostics::Class_constructor_may_not_be_an_accessor.code,
    ferroedit_ts_syntax::diagnostics::await_expressions_are_only_allowed_within_async_functions_and_at_the_top_levels_of_modules.code,
    ferroedit_ts_syntax::diagnostics::await_using_statements_are_only_allowed_within_async_functions_and_at_the_top_levels_of_modules.code,
    ferroedit_ts_syntax::diagnostics::Private_field_0_must_be_declared_in_an_enclosing_class.code,
    ferroedit_ts_syntax::diagnostics::This_condition_will_always_return_0_since_JavaScript_compares_objects_by_reference_not_value.code,
];
