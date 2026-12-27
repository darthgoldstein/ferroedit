//! Decorators: the signatures the runtime calls them with, resolving them and checking them.

use ferroedit_ts_syntax::diagnostic::Message;
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::calls::Arg;
use super::data::*;
use super::Checker;
use crate::diagnostics::MessageChain;
use crate::generated::flags::{modifier_flags as mf, symbol_flags as sf, type_flags as tf};

impl<'p> Checker<'p> {
    pub(crate) fn check_decorators(&mut self, node: Node) {
        if !self.elements(node, F::Modifiers).iter().any(|&m| self.kind(m) == k::DECORATOR)
            || !self.node_can_be_decorated(node)
        {
            return;
        }
        let modifiers = self.elements(node, F::Modifiers);
        let Some(&first) = modifiers.iter().find(|&&m| self.kind(m) == k::DECORATOR) else { return };
        if self.program.options.experimental_decorators {
            self.check_external_emit_helpers(first, 8);
            if self.kind(node) == k::PARAMETER {
                self.check_external_emit_helpers(first, 32);
            }
            let ambient = self.node_flags(node) & ferroedit_ts_syntax::ast::flags::AMBIENT != 0 && self.kind(node) != k::PROPERTY_DECLARATION;
            if self.program.options.emit_decorator_metadata && !self.program.options.verbatim_module_syntax && !ambient {
                self.check_external_emit_helpers(first, 16);
            }
            // Metadata only reports anything when each file is compiled on its own.
            if self.program.options.emit_decorator_metadata && self.program.options.isolated_modules() {
                self.check_decorator_metadata_types(node);
            }
        } else if self.program.options.emit_script_target() < 99 {
            self.check_external_emit_helpers(first, 8);
            let kind = self.kind(node);
            if kind == k::CLASS_DECLARATION {
                if self.name(node).is_none() || self.first_transformable_static_class_element(node).is_some() {
                    self.check_external_emit_helpers(first, 4194304);
                }
            } else if kind != k::CLASS_EXPRESSION {
                let name = self.name(node);
                let named_member = matches!(kind, k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR)
                    || kind == k::PROPERTY_DECLARATION && ferroedit_ts_syntax::utilities::has_syntactic_modifier(self.tree(node), node.id, mf::ACCESSOR);
                if self.kind(name) == k::PRIVATE_IDENTIFIER && named_member {
                    self.check_external_emit_helpers(first, 4194304);
                }
                if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
                    self.check_external_emit_helpers(first, 8388608);
                }
            }
        }
        for modifier in modifiers {
            if self.kind(modifier) == k::DECORATOR {
                self.check_decorator(modifier);
            }
        }
    }

    /// `markDecoratorAliasReferenced`, for the errors it reports: a type named where the emitted
    /// metadata would need its import to survive.
    fn check_decorator_metadata_types(&mut self, node: Node) {
        match self.kind(node) {
            k::CLASS_DECLARATION => {
                let constructor = self.elements(node, F::Members).into_iter().find(|&m| self.kind(m) == k::CONSTRUCTOR && self.body(m).is_some());
                if let Some(constructor) = constructor {
                    for parameter in self.parameters_of(constructor) {
                        let written = self.parameter_type_node_for_decorator(parameter);
                        self.check_metadata_type(written);
                    }
                }
            }
            k::GET_ACCESSOR | k::SET_ACCESSOR => {
                let other = if self.kind(node) == k::GET_ACCESSOR { k::SET_ACCESSOR } else { k::GET_ACCESSOR };
                let symbol = self.get_symbol_of_declaration(node);
                let other = self.get_declaration_of_kind(symbol, other);
                let mut written = self.accessor_type_node(node);
                if written.is_none() && other.is_some() {
                    written = self.accessor_type_node(other);
                }
                self.check_metadata_type(written);
            }
            k::METHOD_DECLARATION => {
                for parameter in self.parameters_of(node) {
                    let written = self.parameter_type_node_for_decorator(parameter);
                    self.check_metadata_type(written);
                }
                let written = self.get_effective_return_type_node(node);
                self.check_metadata_type(written);
            }
            k::PROPERTY_DECLARATION => {
                let written = self.get_effective_type_annotation_node(node);
                self.check_metadata_type(written);
            }
            k::PARAMETER => {
                let written = self.parameter_type_node_for_decorator(node);
                self.check_metadata_type(written);
                let signature = self.parent(node);
                for parameter in self.parameters_of(signature) {
                    let written = self.parameter_type_node_for_decorator(parameter);
                    self.check_metadata_type(written);
                }
                let written = self.get_effective_return_type_node(signature);
                self.check_metadata_type(written);
            }
            _ => {}
        }
    }

    fn accessor_type_node(&mut self, accessor: Node) -> Node {
        if self.kind(accessor) == k::GET_ACCESSOR {
            self.get_effective_return_type_node(accessor)
        } else {
            self.get_effective_set_accessor_type_annotation_node(accessor)
        }
    }

    fn parameter_type_node_for_decorator(&mut self, parameter: Node) -> Node {
        let written = self.get_effective_type_annotation_node(parameter);
        if self.child(parameter, F::DotDotDotToken).is_none() || written.is_none() {
            return written;
        }
        match self.kind(written) {
            k::ARRAY_TYPE => self.child(written, F::ElementType),
            k::TYPE_REFERENCE => match self.elements(written, F::TypeArguments)[..] {
                [argument] => argument,
                _ => Node::NONE,
            },
            _ => Node::NONE,
        }
    }

    /// `getEntityNameForDecoratorMetadata`
    fn metadata_entity_name(&self, node: Node) -> Node {
        if node.is_none() {
            return Node::NONE;
        }
        match self.kind(node) {
            k::INTERSECTION_TYPE | k::UNION_TYPE => {
                let types = self.elements(node, F::Types);
                self.metadata_entity_name_of_list(&types)
            }
            k::CONDITIONAL_TYPE => {
                self.metadata_entity_name_of_list(&[self.child(node, F::TrueType), self.child(node, F::FalseType)])
            }
            k::PARENTHESIZED_TYPE | k::NAMED_TUPLE_MEMBER => self.metadata_entity_name(self.type_node(node)),
            k::TYPE_REFERENCE => self.child(node, F::TypeName),
            _ => Node::NONE,
        }
    }

    fn metadata_entity_name_of_list(&self, types: &[Node]) -> Node {
        let mut common = Node::NONE;
        for &written in types {
            let mut written = written;
            while matches!(self.kind(written), k::PARENTHESIZED_TYPE | k::NAMED_TUPLE_MEMBER) {
                written = self.type_node(written);
            }
            if self.kind(written) == k::NEVER_KEYWORD {
                continue;
            }
            if !self.strict_null_checks()
                && (self.kind(written) == k::UNDEFINED_KEYWORD
                    || self.kind(written) == k::LITERAL_TYPE && self.kind(self.child(written, F::Literal)) == k::NULL_KEYWORD)
            {
                continue;
            }
            let name = self.metadata_entity_name(written);
            if name.is_none() {
                return Node::NONE;
            }
            if common.is_some()
                && !(self.kind(common) == k::IDENTIFIER && self.kind(name) == k::IDENTIFIER && self.text_u16(common) == self.text_u16(name))
            {
                return Node::NONE;
            }
            common = name;
        }
        common
    }

    fn check_metadata_type(&mut self, written: Node) {
        let name = self.metadata_entity_name(written);
        if name.is_none() || self.program.options.emit_module_kind() < 5 {
            return;
        }
        let root = self.get_first_identifier(name);
        let meaning = if self.kind(name) == k::IDENTIFIER { sf::TYPE } else { sf::NAMESPACE } | sf::ALIAS;
        let text = self.text(root);
        let symbol = self.resolve_name(root, text, meaning, None, true, false);
        if symbol == 0 || self.symbol(symbol).flags & sf::ALIAS == 0 || self.symbol_is_value(symbol) {
            return;
        }
        let declarations = self.symbol(symbol).declarations.clone();
        if declarations.iter().any(|&n| self.is_type_only_import_or_export_declaration(n)) {
            return;
        }
        let index = self.error(name, d::A_type_referenced_in_a_decorated_signature_must_be_imported_with_import_type_or_a_namespace_import_when_isolatedModules_and_emitDecoratorMetadata_are_enabled, &[]);
        let alias = declarations.iter().copied().find(|&n| self.is_alias_symbol_declaration(n));
        if let Some(alias) = alias {
            let text = self.text_u16(root).to_vec();
            let related = self.diagnostic_for_node(alias, d::_0_was_imported_here, &[&text]);
            self.diagnostics[index].related.push(related);
        }
    }

    fn check_decorator(&mut self, node: Node) {
        self.check_grammar_decorator(node);
        let signature = self.get_resolved_signature(node);
        self.check_deprecated_signature(signature, node);
        let return_type = self.get_return_type_of_signature(signature);
        if self.flags(return_type) & tf::ANY != 0 {
            return;
        }
        let Some(decorator_signature) = self.decorator_call_signature(node) else { return };
        let Some(expected) = self.signatures[decorator_signature as usize].resolved_return_type else { return };
        let message = match self.kind(self.parent(node)) {
            k::PARAMETER => d::Decorator_function_return_type_is_0_but_is_expected_to_be_void_or_any,
            k::PROPERTY_DECLARATION if self.program.options.experimental_decorators => {
                d::Decorator_function_return_type_is_0_but_is_expected_to_be_void_or_any
            }
            _ => d::Decorator_function_return_type_0_is_not_assignable_to_type_1,
        };
        let expression = self.expression(node);
        self.check_type_assignable_to(return_type, expected, expression, Some(message));
    }

    fn check_grammar_decorator(&mut self, decorator: Node) -> bool {
        if self.has_parse_diagnostics(decorator.file) {
            return false;
        }
        let expression = self.expression(decorator);
        let mut node = expression;
        if self.kind(node) == k::PARENTHESIZED_EXPRESSION {
            return false;
        }
        let mut can_have_call = true;
        let mut error_node = Node::NONE;
        loop {
            match self.kind(node) {
                k::EXPRESSION_WITH_TYPE_ARGUMENTS | k::NON_NULL_EXPRESSION => node = self.expression(node),
                k::CALL_EXPRESSION => {
                    if !can_have_call {
                        error_node = node;
                    }
                    let question = self.child(node, F::QuestionDotToken);
                    if question.is_some() {
                        error_node = question;
                    }
                    node = self.expression(node);
                    can_have_call = false;
                }
                k::PROPERTY_ACCESS_EXPRESSION => {
                    let question = self.child(node, F::QuestionDotToken);
                    if question.is_some() {
                        error_node = question;
                    }
                    node = self.expression(node);
                    can_have_call = false;
                }
                kind => {
                    if kind != k::IDENTIFIER {
                        error_node = node;
                    }
                    break;
                }
            }
        }
        if error_node.is_none() {
            return false;
        }
        let index = self.error(expression, d::Expression_must_be_enclosed_in_parentheses_to_be_used_as_a_decorator, &[]);
        let related = self.diagnostic_for_node(error_node, d::Invalid_syntax_in_decorator, &[]);
        self.diagnostics[index].related.push(related);
        true
    }

    pub(crate) fn resolve_decorator(&mut self, node: Node) -> SignatureId {
        let expression = self.expression(node);
        let function = self.check_expression(expression, 0);
        let apparent = self.get_apparent_type(function);
        if self.is_error_type(apparent) {
            return self.resolve_error_call(node);
        }
        let calls = self.get_signatures_of_type(apparent, false).to_vec();
        let constructs = self.get_signatures_of_type(apparent, true).len();
        if self.is_untyped_function_call(function, apparent, calls.len(), constructs) {
            return self.untyped_call(node);
        }
        let uncalled = !calls.is_empty()
            && calls.iter().all(|&s| {
                self.signatures[s as usize].min_argument_count == 0
                    && !self.has_rest_parameter_flag(s)
                    && self.signatures[s as usize].parameters.len() < self.decorator_argument_count(node, s)
            });
        if uncalled && self.kind(expression) != k::PARENTHESIZED_EXPRESSION {
            let source = &self.program.files[expression.file as usize].text;
            let start = ferroedit_ts_syntax::chars::skip_trivia(source, self.pos(expression) as usize);
            let end = self.tree(expression).node(expression.id).end as usize;
            let text = source[start..end].to_vec();
            self.error(
                node,
                d::_0_accepts_too_few_arguments_to_be_used_as_a_decorator_here_Did_you_mean_to_call_it_first_and_write_0,
                &[&text],
            );
            return self.resolve_error_call(node);
        }
        let head = self.decorator_head_message(node);
        if calls.is_empty() {
            self.invocation_error(expression, apparent, false, None, Some(head));
            return self.resolve_error_call(node);
        }
        self.resolve_call(node, calls, 0, 0, Some(head))
    }

    fn decorator_head_message(&self, node: Node) -> Message {
        match self.kind(self.parent(node)) {
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION => {
                d::Unable_to_resolve_signature_of_class_decorator_when_called_as_an_expression
            }
            k::PARAMETER => d::Unable_to_resolve_signature_of_parameter_decorator_when_called_as_an_expression,
            k::PROPERTY_DECLARATION => d::Unable_to_resolve_signature_of_property_decorator_when_called_as_an_expression,
            _ => d::Unable_to_resolve_signature_of_method_decorator_when_called_as_an_expression,
        }
    }

    /// How many arguments the runtime passes a decorator that has `signature`.
    pub(crate) fn decorator_argument_count(&mut self, node: Node, signature: SignatureId) -> usize {
        if !self.program.options.experimental_decorators {
            return self.get_parameter_count(signature).clamp(1, 2);
        }
        let parent = self.parent(node);
        match self.kind(parent) {
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION => 1,
            k::PROPERTY_DECLARATION => {
                if self.has_modifier(parent, mf::ACCESSOR) {
                    3
                } else {
                    2
                }
            }
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => {
                if self.signatures[signature as usize].parameters.len() <= 2 {
                    2
                } else {
                    3
                }
            }
            _ => 3,
        }
    }

    pub(crate) fn get_effective_decorator_arguments(&mut self, node: Node) -> Vec<Arg> {
        let expression = self.expression(node);
        let Some(signature) = self.decorator_call_signature(node) else { self.unported("decorator without a call signature") };
        let parameters = self.signatures[signature as usize].parameters.clone();
        parameters
            .iter()
            .map(|&parameter| {
                let type_ = self.get_type_of_symbol(parameter);
                Arg::Synthetic { at: expression, type_, spread: false, name: Node::NONE }
            })
            .collect()
    }

    pub(crate) fn get_contextual_type_for_decorator(&mut self, decorator: Node) -> Option<TypeId> {
        let signature = self.decorator_call_signature(decorator)?;
        Some(self.get_or_create_type_from_signature(signature))
    }

    fn decorator_call_signature(&mut self, decorator: Node) -> Option<SignatureId> {
        let parent = self.parent(decorator);
        if self.node_links(parent).decorator_signature.is_none() {
            self.node_links_mut(parent).decorator_signature = Some(self.any_signature);
            let signature = if self.program.options.experimental_decorators {
                self.legacy_decorator_signature(parent)
            } else {
                self.es_decorator_signature(parent)
            };
            if let Some(signature) = signature {
                self.node_links_mut(parent).decorator_signature = Some(signature);
            }
        }
        self.node_links(parent).decorator_signature.filter(|&s| s != self.any_signature)
    }

    /// A call signature the compiler makes up, not one a declaration writes.
    fn synthetic_signature(&mut self, this: SymbolId, parameters: Vec<SymbolId>, return_type: TypeId) -> SignatureId {
        let signature = self.create_signature(Signature {
            min_argument_count: parameters.len() as u32,
            this_parameter: this,
            parameters: parameters.into(),
            resolved_return_type: Some(return_type),
            resolved_type_predicate: Some(None),
            ..Default::default()
        });
        // Without a declaration the type would be taken for a constructor's.
        let members = self.empty_symbols;
        let t = self.create_anonymous_type(0, members, vec![signature].into(), empty_list(), empty_list());
        self.signatures[signature as usize].isolated_signature_type = t;
        signature
    }

    fn synthetic_parameter(&mut self, name: &str, t: TypeId) -> SymbolId {
        let name = self.atom(name);
        let symbol = self.create_symbol(sf::FUNCTION_SCOPED_VARIABLE, name);
        self.links_mut(symbol).type_ = Some(t);
        symbol
    }

    fn function_type_of(&mut self, this: Option<TypeId>, parameters: &[(&str, TypeId)], return_type: TypeId) -> TypeId {
        let this = this.map_or(0, |t| self.synthetic_parameter("this", t));
        let parameters = parameters.iter().map(|&(name, t)| self.synthetic_parameter(name, t)).collect();
        let signature = self.synthetic_signature(this, parameters, return_type);
        self.get_or_create_type_from_signature(signature)
    }

    fn global_type_of(&mut self, name: &str, arguments: Vec<TypeId>) -> TypeId {
        let target = self.get_global_type(name, arguments.len(), true);
        self.create_type_from_generic_global_type(target, arguments)
    }

    fn class_of_element(&mut self, node: Node) -> TypeId {
        let class = self.parent(node);
        let symbol = self.get_symbol_of_declaration(class);
        if self.has_modifier(node, mf::STATIC) {
            self.get_type_of_symbol(symbol)
        } else {
            self.get_declared_type_of_class_or_interface(symbol)
        }
    }

    fn class_element_key_type(&mut self, element: Node) -> TypeId {
        let name = self.name(element);
        match self.kind(name) {
            k::IDENTIFIER | k::PRIVATE_IDENTIFIER | k::NUMERIC_LITERAL | k::STRING_LITERAL => {
                let text = self.text(name);
                self.get_string_literal_type(text)
            }
            k::COMPUTED_PROPERTY_NAME => {
                let name_type = self.check_computed_property_name(name);
                if self.is_type_assignable_to_kind(name_type, tf::ES_SYMBOL_LIKE) {
                    name_type
                } else {
                    self.intrinsics.string
                }
            }
            _ => self.unported("unsupported property name"),
        }
    }

    fn type_of_declaration(&mut self, node: Node) -> TypeId {
        let symbol = self.get_symbol_of_declaration(node);
        self.get_type_of_symbol(symbol)
    }

    fn es_decorator_signature(&mut self, node: Node) -> Option<SignatureId> {
        let kind = self.kind(node);
        let (target, context, return_type) = match kind {
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION => {
                let target = self.type_of_declaration(node);
                let context = self.global_type_of("ClassDecoratorContext", vec![target]);
                (target, context, target)
            }
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::PROPERTY_DECLARATION => {
                let class = self.parent(node);
                if !self.is_class_like(class) {
                    return None;
                }
                let value = if kind == k::METHOD_DECLARATION {
                    let signature = self.get_signature_from_declaration(node);
                    self.get_or_create_type_from_signature(signature)
                } else {
                    self.type_of_declaration(node)
                };
                let symbol = self.get_symbol_of_declaration(class);
                let this = if self.has_modifier(node, mf::STATIC) {
                    self.get_type_of_symbol(symbol)
                } else {
                    self.get_declared_type_of_class_or_interface(symbol)
                };
                let accessor = self.has_modifier(node, mf::ACCESSOR);
                let undefined = self.intrinsics.undefined;
                let void = self.intrinsics.void;
                let (target, return_type) = match kind {
                    k::METHOD_DECLARATION => (value, value),
                    k::GET_ACCESSOR => {
                        let getter = self.function_type_of(None, &[], value);
                        (getter, self.function_type_of(None, &[], value))
                    }
                    k::SET_ACCESSOR => {
                        let setter = self.function_type_of(None, &[("value", value)], void);
                        (setter, self.function_type_of(None, &[("value", value)], void))
                    }
                    _ if accessor => {
                        let target = self.global_type_of("ClassAccessorDecoratorTarget", vec![this, value]);
                        (target, self.global_type_of("ClassAccessorDecoratorResult", vec![this, value]))
                    }
                    _ => (undefined, self.function_type_of(Some(this), &[("value", value)], value)),
                };
                let context_name = match kind {
                    k::METHOD_DECLARATION => "ClassMethodDecoratorContext",
                    k::GET_ACCESSOR => "ClassGetterDecoratorContext",
                    k::SET_ACCESSOR => "ClassSetterDecoratorContext",
                    _ if accessor => "ClassAccessorDecoratorContext",
                    _ => "ClassFieldDecoratorContext",
                };
                let context = self.global_type_of(context_name, vec![this, value]);
                let override_type = self.decorator_context_override(node);
                (target, self.get_intersection_type(&[context, override_type]), return_type)
            }
            _ => return None,
        };
        let target = self.synthetic_parameter("target", target);
        let context = self.synthetic_parameter("context", context);
        let void = self.intrinsics.void;
        let return_type = self.get_union_type(&[return_type, void]);
        Some(self.synthetic_signature(0, vec![target, context], return_type))
    }

    /// The `name`, `private` and `static` a member's decorator context is narrowed to.
    fn decorator_context_override(&mut self, node: Node) -> TypeId {
        let name = self.name(node);
        let is_private = self.kind(name) == k::PRIVATE_IDENTIFIER;
        let is_static = self.has_modifier(node, mf::STATIC);
        let name_type = if is_private {
            let text = self.text(name);
            self.get_string_literal_type(text)
        } else {
            self.get_literal_type_from_property_name(name)
        };
        let key = (is_private, is_static, name_type);
        if let Some(&known) = self.decorator_context_overrides.get(&key) {
            return known;
        }
        let members = self.create_symbol_table();
        let truth = self.intrinsics.true_;
        let falsity = self.intrinsics.false_;
        for (name, t) in [
            ("name", name_type),
            ("private", if is_private { truth } else { falsity }),
            ("static", if is_static { truth } else { falsity }),
        ] {
            let atom = self.atom(name);
            let symbol = self.create_symbol(sf::PROPERTY, atom);
            self.links_mut(symbol).type_ = Some(t);
            self.table_set(members, atom, symbol);
        }
        let t = self.create_anonymous_type(0, members, empty_list(), empty_list(), empty_list());
        self.decorator_context_overrides.insert(key, t);
        t
    }

    fn legacy_decorator_signature(&mut self, node: Node) -> Option<SignatureId> {
        match self.kind(node) {
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION => {
                let target = self.type_of_declaration(node);
                let parameter = self.synthetic_parameter("target", target);
                let void = self.intrinsics.void;
                let return_type = self.get_union_type(&[target, void]);
                Some(self.synthetic_signature(0, vec![parameter], return_type))
            }
            k::PARAMETER => {
                let function = self.parent(node);
                let constructor = self.kind(function) == k::CONSTRUCTOR;
                if !constructor
                    && !(self.kind(function) == k::METHOD_DECLARATION
                        || self.kind(function) == k::SET_ACCESSOR && self.is_class_like(self.parent(function)))
                {
                    return None;
                }
                let parameters = self.elements(function, F::Parameters);
                let has_this = parameters.first().is_some_and(|&p| {
                    let name = self.name(p);
                    self.kind(name) == k::IDENTIFIER && self.text_u16(name) == "this".encode_utf16().collect::<Vec<_>>()
                });
                if has_this && parameters[0] == node {
                    return None;
                }
                let index = parameters.iter().position(|&p| p == node)? - usize::from(has_this);
                let (target, key) = if constructor {
                    let class = self.parent(function);
                    (self.type_of_declaration(class), self.intrinsics.undefined)
                } else {
                    (self.class_of_element(function), self.class_element_key_type(function))
                };
                let index_type = self.get_number_literal_type(index as f64);
                let parameters = vec![
                    self.synthetic_parameter("target", target),
                    self.synthetic_parameter("propertyKey", key),
                    self.synthetic_parameter("parameterIndex", index_type),
                ];
                let void = self.intrinsics.void;
                Some(self.synthetic_signature(0, parameters, void))
            }
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::PROPERTY_DECLARATION => {
                if !self.is_class_like(self.parent(node)) {
                    return None;
                }
                let property = self.kind(node) == k::PROPERTY_DECLARATION;
                let target = self.class_of_element(node);
                let target = self.synthetic_parameter("target", target);
                let key = self.class_element_key_type(node);
                let key = self.synthetic_parameter("propertyKey", key);
                let void = self.intrinsics.void;
                let value = self.type_of_declaration(node);
                let return_type =
                    if property { void } else { self.global_type_of("TypedPropertyDescriptor", vec![value]) };
                let mut parameters = vec![target, key];
                if !property || self.has_modifier(node, mf::ACCESSOR) {
                    let descriptor = self.global_type_of("TypedPropertyDescriptor", vec![value]);
                    parameters.push(self.synthetic_parameter("descriptor", descriptor));
                }
                let return_type = self.get_union_type(&[return_type, void]);
                Some(self.synthetic_signature(0, parameters, return_type))
            }
            _ => None,
        }
    }
}
