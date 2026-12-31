//! `isolatedDeclarations`: where the syntax alone does not give a type that the declaration file
//! writes. This walks what TypeScript's syntactic type builder walks, and reports the same
//! places (`reportInferenceFallback`) with the same errors (`createGetIsolatedDeclarationErrors`).

use ferroedit_ts_syntax::diagnostic::Message;
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::*;

const CONST_OR_USING: u32 = flags::CONST | flags::USING;

/// What the syntax gives for an expression.
#[derive(Clone, Copy, PartialEq)]
enum Syntactic {
    /// A type.
    Type,
    /// None: the caller reports it.
    Failed,
    /// None, with whatever is wrong in it already said.
    Said,
}

impl Declarations<'_> {
    /// `serializeTypeOfDeclaration`, or `serializeReturnTypeForSignature` of a signature.
    pub(super) fn isolated_type(&mut self, node: NodeId) {
        match self.kind(node) {
            k::PARAMETER => self.isolated_parameter(node),
            k::VARIABLE_DECLARATION => self.isolated_variable(node),
            k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE => self.isolated_property(node),
            k::BINDING_ELEMENT => self.fallback(node),
            k::EXPORT_ASSIGNMENT => {
                let expression = self.child(node, F::Expression);
                self.isolated_expression(expression, true);
            }
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::BINARY_EXPRESSION | k::PROPERTY_ASSIGNMENT
            | k::SHORTHAND_PROPERTY_ASSIGNMENT => {}
            k::GET_ACCESSOR => self.isolated_accessor(node),
            _ => self.isolated_return(node, true),
        }
    }

    /// `serializeTypeOfExpression`
    pub(super) fn isolated_expression(&mut self, expression: NodeId, preserve: bool) {
        if self.syntactic(expression, false, false, preserve) == Syntactic::Failed {
            self.fallback(expression);
        }
    }

    /// `reportInferenceFallback`
    pub(super) fn fallback(&mut self, node: NodeId) {
        if !self.options.isolated || self.options.javascript {
            return;
        }
        if self.kind(node) == k::VARIABLE_DECLARATION && self.resolver.is_expando_function_declaration(node) {
            self.expando_errors(node);
        } else {
            self.isolated_error(node);
        }
    }

    /// `reportExpandoFunctionErrors`
    pub(super) fn expando_errors(&mut self, node: NodeId) {
        for (_, assignment) in self.resolver.container_function_properties(node) {
            let target = if self.kind(assignment) == k::BINARY_EXPRESSION { self.child(assignment, F::Left) } else { assignment };
            self.say(
                target,
                d::Assigning_properties_to_functions_without_declaring_them_is_not_supported_with_isolatedDeclarations_Add_an_explicit_declaration_for_the_properties_assigned_to_this_function,
                Vec::new(),
                Vec::new(),
            );
        }
    }

    fn isolated_variable(&mut self, node: NodeId) {
        let written = self.child(node, F::Type);
        let initializer = self.child(node, F::Initializer);
        let result = if written != 0 {
            if self.resolver.can_reuse_type(written, self.enclosing) {
                Syntactic::Type
            } else {
                Syntactic::Failed
            }
        } else if initializer != 0
            && self.resolver.is_only_variable_declaration(node)
            && !self.resolver.is_expando_function_declaration(node)
            && !self.is_contextually_typed(node)
        {
            let constant = u::combined_node_flags(&self.f.tree, node) & CONST_OR_USING != 0;
            self.syntactic(initializer, false, false, constant)
        } else {
            Syntactic::Failed
        };
        if result == Syntactic::Failed {
            self.fallback(node);
            // The checker writes a function's type then, and reads what it returns by its syntax.
            if initializer != 0
                && written == 0
                && matches!(self.kind(initializer), k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION)
                && self.resolver.is_expando_function_declaration(node)
            {
                self.isolated_return(initializer, true);
            }
        }
    }

    fn isolated_parameter(&mut self, node: NodeId) {
        let parent = self.parent(node);
        if self.kind(parent) == k::SET_ACCESSOR {
            return self.isolated_accessor(parent);
        }
        let written = self.child(node, F::Type);
        let undefined = self.resolver.requires_adding_implicit_undefined(node);
        let initializer = self.child(node, F::Initializer);
        let result = if written != 0 {
            self.annotation_with_fallback(written, undefined)
        } else if initializer != 0 && self.kind(self.child(node, F::Name)) == k::IDENTIFIER && !self.is_contextually_typed(node) {
            self.syntactic(initializer, false, undefined, false)
        } else {
            Syntactic::Failed
        };
        if result == Syntactic::Failed {
            self.fallback(node);
        }
    }

    fn isolated_property(&mut self, node: NodeId) {
        let written = self.child(node, F::Type);
        let undefined = self.resolver.requires_adding_implicit_undefined(node);
        let initializer = if self.kind(node) == k::PROPERTY_DECLARATION { self.child(node, F::Initializer) } else { 0 };
        let result = if written != 0 {
            self.annotation_with_fallback(written, undefined)
        } else if initializer != 0 && !self.is_contextually_typed(node) {
            let readonly = self.is_readonly(node);
            self.syntactic(initializer, false, undefined, readonly)
        } else {
            Syntactic::Failed
        };
        if result == Syntactic::Failed {
            self.fallback(node);
        }
    }

    fn annotation_with_fallback(&mut self, written: NodeId, undefined: bool) -> Syntactic {
        if (!undefined || self.can_add_undefined(written)) && self.resolver.can_reuse_type(written, self.enclosing) {
            Syntactic::Type
        } else {
            Syntactic::Failed
        }
    }

    /// `serializeExistingTypeNodeWithFallback`
    fn existing(&mut self, written: NodeId) {
        if written != 0 && !self.resolver.can_reuse_type(written, self.enclosing) {
            self.fallback(written);
        }
    }

    /// `serializeTypeOfAccessor`
    fn isolated_accessor(&mut self, node: NodeId) {
        let (get, set) = self.resolver.accessors(node);
        let annotation = |t: &Self, accessor: NodeId| {
            if accessor == 0 {
                return 0;
            }
            if t.kind(accessor) == k::GET_ACCESSOR {
                t.child(accessor, F::Type)
            } else {
                t.elements(accessor, F::Parameters).last().map_or(0, |&p| t.child(p, F::Type))
            }
        };
        let first = if get != 0 && (set == 0 || self.f.tree.node(get).pos < self.f.tree.node(set).pos) { get } else { set };
        let mut written = annotation(self, node);
        if written == 0 && node != first {
            written = annotation(self, first);
        }
        if written == 0 && get != 0 && set != 0 {
            let second = if first == get { set } else { get };
            if node != second {
                written = annotation(self, second);
            }
        }
        if written != 0 && self.kind(written) != k::TYPE_PREDICATE {
            if !self.resolver.can_reuse_type(written, self.enclosing) {
                self.fallback(node);
            }
        } else if get != 0 {
            self.isolated_return(get, true);
        } else {
            self.fallback(node);
        }
    }

    /// `createReturnFromSignature`
    fn isolated_return(&mut self, function: NodeId, report: bool) {
        if self.child(function, F::Type) != 0 {
            return;
        }
        let has_body = matches!(
            self.kind(function),
            k::FUNCTION_DECLARATION | k::METHOD_DECLARATION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::GET_ACCESSOR
                | k::CONSTRUCTOR | k::SET_ACCESSOR
        );
        let result = if has_body { self.single_return_type(function) } else { Syntactic::Failed };
        if result == Syntactic::Failed && report {
            self.fallback(function);
        }
    }

    /// `typeFromSingleReturnExpression`
    fn single_return_type(&mut self, function: NodeId) -> Syntactic {
        let body = self.child(function, F::Body);
        if body == 0 || self.has(function, mf::ASYNC) || self.f.tree.slot(function, F::AsteriskToken) != 0 {
            return Syntactic::Failed;
        }
        let candidate = self.single_return(function);
        if candidate == 0 {
            return Syntactic::Failed;
        }
        if self.is_contextually_typed(candidate) {
            if matches!(self.kind(candidate), k::AS_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION) {
                let written = self.child(candidate, F::Type);
                if !self.is_const_reference(written) {
                    return if self.resolver.can_reuse_type(written, self.enclosing) { Syntactic::Type } else { Syntactic::Failed };
                }
            }
            return Syntactic::Failed;
        }
        self.syntactic(candidate, false, false, false)
    }

    /// `typeFromExpression`
    fn syntactic(&mut self, node: NodeId, constant: bool, undefined: bool, preserve: bool) -> Syntactic {
        match self.kind(node) {
            k::PARENTHESIZED_EXPRESSION => {
                let inner = self.child(node, F::Expression);
                self.syntactic(inner, constant, undefined, false)
            }
            k::IDENTIFIER if self.resolver.is_undefined(node) => Syntactic::Type,
            k::NULL_KEYWORD => Syntactic::Type,
            k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION => {
                let outer = self.enclosing;
                self.enclosing = node;
                self.signature(node);
                self.enclosing = outer;
                Syntactic::Type
            }
            k::AS_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION => {
                let written = self.child(node, F::Type);
                if self.is_const_reference(written) {
                    let inner = self.child(node, F::Expression);
                    return self.syntactic(inner, true, undefined, false);
                }
                self.existing(written);
                Syntactic::Type
            }
            k::PREFIX_UNARY_EXPRESSION if self.primitive_literal(node) => Syntactic::Type,
            k::ARRAY_LITERAL_EXPRESSION => self.array(node, constant, undefined),
            k::OBJECT_LITERAL_EXPRESSION => self.object(node, constant, undefined),
            k::CLASS_EXPRESSION => {
                self.fallback(node);
                Syntactic::Type
            }
            k::TEMPLATE_EXPRESSION if !constant && !preserve => Syntactic::Type,
            k::NUMERIC_LITERAL | k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::BIG_INT_LITERAL | k::TRUE_KEYWORD
            | k::FALSE_KEYWORD => Syntactic::Type,
            _ => Syntactic::Failed,
        }
    }

    /// The type parameters and parameters of a function written as a type, then what it returns.
    fn signature(&mut self, function: NodeId) {
        self.isolated_return(function, true);
        for parameter in self.elements(function, F::TypeParameters) {
            self.existing(self.child(parameter, F::Constraint));
            self.existing(self.child(parameter, F::Default));
        }
        for parameter in self.elements(function, F::Parameters) {
            self.isolated_parameter(parameter);
        }
    }

    /// What a literal that cannot be read by its syntax gives: nothing more is said where a
    /// declaration holds it, and the whole is reported by what asked.
    fn inferred_literal(&mut self, node: NodeId, undefined: bool) -> Syntactic {
        let mut parent = self.parent(node);
        while self.kind(parent) == k::PARENTHESIZED_EXPRESSION {
            parent = self.parent(parent);
        }
        if undefined || u::is_declaration(&self.f.tree, parent) {
            Syntactic::Said
        } else {
            Syntactic::Type
        }
    }

    fn array(&mut self, node: NodeId, constant: bool, undefined: bool) -> Syntactic {
        let elements = self.elements(node, F::Elements);
        let spread = elements.iter().copied().find(|&e| self.kind(e) == k::SPREAD_ELEMENT);
        if !constant || spread.is_some() {
            self.fallback(if constant { spread.unwrap_or(node) } else { node });
            return self.inferred_literal(node, undefined);
        }
        for element in elements {
            if self.kind(element) != k::OMITTED_EXPRESSION && self.syntactic(element, constant, false, false) == Syntactic::Failed {
                self.fallback(element);
            }
        }
        Syntactic::Said
    }

    fn object(&mut self, node: NodeId, constant: bool, undefined: bool) -> Syntactic {
        let properties = self.elements(node, F::Properties);
        let mut readable = true;
        for &property in &properties {
            if matches!(self.kind(property), k::SHORTHAND_PROPERTY_ASSIGNMENT | k::SPREAD_ASSIGNMENT) {
                self.fallback(property);
                readable = false;
                continue;
            }
            let name = self.child(property, F::Name);
            match self.kind(name) {
                k::PRIVATE_IDENTIFIER => readable = false,
                k::COMPUTED_PROPERTY_NAME => {
                    let expression = self.child(name, F::Expression);
                    if !self.primitive_literal(expression) && !self.resolver.is_global_symbol_reference(expression) {
                        self.fallback(name);
                        readable = false;
                    }
                }
                _ => {}
            }
        }
        if !readable {
            // The checker writes the type then, and its members are read by their syntax.
            for property in properties {
                let function = match self.kind(property) {
                    k::METHOD_DECLARATION => property,
                    k::PROPERTY_ASSIGNMENT => self.child(property, F::Initializer),
                    _ => 0,
                };
                if function != 0 && matches!(self.kind(function), k::METHOD_DECLARATION | k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION) {
                    self.isolated_return(function, true);
                }
            }
            return self.inferred_literal(node, undefined);
        }
        for property in properties {
            match self.kind(property) {
                k::METHOD_DECLARATION => {
                    let outer = self.enclosing;
                    self.enclosing = property;
                    self.signature(property);
                    self.enclosing = outer;
                }
                k::PROPERTY_ASSIGNMENT => {
                    let initializer = self.child(property, F::Initializer);
                    if self.syntactic(initializer, constant, false, false) == Syntactic::Failed {
                        self.fallback(property);
                    }
                }
                k::GET_ACCESSOR | k::SET_ACCESSOR => self.object_accessor(property),
                _ => {}
            }
        }
        Syntactic::Said
    }

    fn object_accessor(&mut self, accessor: NodeId) {
        let (get, set) = self.resolver.accessors(accessor);
        let get_type = if get != 0 { self.child(get, F::Type) } else { 0 };
        let set_type = if set != 0 { self.elements(set, F::Parameters).last().map_or(0, |&p| self.child(p, F::Type)) } else { 0 };
        if get_type != 0 && set_type != 0 {
            for parameter in self.elements(accessor, F::Parameters) {
                self.isolated_parameter(parameter);
            }
            if self.kind(accessor) == k::GET_ACCESSOR {
                self.existing(get_type);
            }
            return;
        }
        let first = if get != 0 && (set == 0 || self.f.tree.node(get).pos < self.f.tree.node(set).pos) { get } else { set };
        if first != accessor {
            return;
        }
        let written = if get_type != 0 { get_type } else { set_type };
        if written != 0 {
            self.existing(written);
        } else if self.kind(accessor) == k::GET_ACCESSOR {
            self.isolated_return(accessor, true);
        } else {
            self.fallback(accessor);
            if get != 0 {
                self.isolated_return(get, true);
            }
        }
    }

    /// `isContextuallyTyped`
    fn is_contextually_typed(&self, node: NodeId) -> bool {
        let mut at = self.parent(node);
        while at != 0 {
            let kind = self.kind(at);
            if kind == k::CALL_EXPRESSION || matches!(kind, k::JSX_ELEMENT | k::JSX_EXPRESSION) {
                return true;
            }
            let function = matches!(
                kind,
                k::FUNCTION_DECLARATION | k::METHOD_DECLARATION | k::CONSTRUCTOR | k::GET_ACCESSOR | k::SET_ACCESSOR
                    | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION
            );
            if !function && self.child(at, F::Type) != 0 {
                return true;
            }
            at = self.parent(at);
        }
        false
    }

    fn is_const_reference(&self, written: NodeId) -> bool {
        written != 0 && self.kind(written) == k::TYPE_REFERENCE && {
            let name = self.child(written, F::TypeName);
            self.kind(name) == k::IDENTIFIER && self.f.tree.text(name) == wide("const").as_slice()
        }
    }

    /// `isDeclarationReadonly`
    fn is_readonly(&self, node: NodeId) -> bool {
        self.has(node, mf::READONLY) && !(self.kind(node) == k::PARAMETER && self.kind(self.parent(node)) == k::CONSTRUCTOR)
    }

    fn can_add_undefined(&self, written: NodeId) -> bool {
        if !self.options.strict_null_checks {
            return true;
        }
        let kind = self.kind(written);
        (k::BREAK_KEYWORD..=k::DEFER_KEYWORD).contains(&kind)
            || matches!(
                kind,
                k::LITERAL_TYPE | k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE | k::ARRAY_TYPE | k::TUPLE_TYPE | k::TYPE_LITERAL
                    | k::TEMPLATE_LITERAL_TYPE | k::THIS_TYPE
            )
            || kind == k::PARENTHESIZED_TYPE && self.can_add_undefined(self.child(written, F::Type))
            || matches!(kind, k::UNION_TYPE | k::INTERSECTION_TYPE)
                && self.elements(written, F::Types).iter().all(|&t| self.can_add_undefined(t))
    }

    /// `findNearestDeclaration`
    fn nearest_declaration(&self, node: NodeId) -> NodeId {
        let mut at = node;
        while at != 0 {
            let kind = self.kind(at);
            if kind == k::EXPORT_ASSIGNMENT {
                return at;
            }
            if kind == k::RETURN_STATEMENT {
                let mut function = self.parent(at);
                while function != 0
                    && !matches!(
                        self.kind(function),
                        k::FUNCTION_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::FUNCTION_EXPRESSION
                            | k::ARROW_FUNCTION
                    )
                {
                    function = self.parent(function);
                }
                return function;
            }
            if u::is_statement(&self.f.tree, at) {
                return 0;
            }
            if matches!(kind, k::VARIABLE_DECLARATION | k::PROPERTY_DECLARATION | k::PARAMETER) {
                return at;
            }
            at = self.parent(at);
        }
        0
    }

    fn suggestion(&mut self, at: NodeId, declaration: NodeId) -> Option<Reported> {
        let message = match self.kind(declaration) {
            k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION => d::Add_a_return_type_to_the_function_expression,
            k::METHOD_DECLARATION => d::Add_a_return_type_to_the_method,
            k::GET_ACCESSOR => d::Add_a_return_type_to_the_get_accessor_declaration,
            k::SET_ACCESSOR => d::Add_a_type_to_parameter_of_the_set_accessor_declaration,
            k::FUNCTION_DECLARATION | k::CONSTRUCT_SIGNATURE => d::Add_a_return_type_to_the_function_declaration,
            k::PARAMETER => d::Add_a_type_annotation_to_the_parameter_0,
            k::VARIABLE_DECLARATION => d::Add_a_type_annotation_to_the_variable_0,
            k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE => d::Add_a_type_annotation_to_the_property_0,
            k::EXPORT_ASSIGNMENT => d::Move_the_expression_in_default_export_to_a_variable_and_add_a_type_annotation_to_it,
            _ => return None,
        };
        let name = if self.kind(declaration) == k::EXPORT_ASSIGNMENT { 0 } else { self.child(declaration, F::Name) };
        let target = if name != 0 { self.source_text(name) } else { Vec::new() };
        Some(Reported { node: at, message, args: vec![target], related: Vec::new() })
    }

    fn error_for(&self, kind: u16) -> Message {
        match kind {
            k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION | k::ARROW_FUNCTION => {
                d::Function_must_have_an_explicit_return_type_annotation_with_isolatedDeclarations
            }
            k::METHOD_DECLARATION | k::CONSTRUCT_SIGNATURE => {
                d::Method_must_have_an_explicit_return_type_annotation_with_isolatedDeclarations
            }
            k::GET_ACCESSOR | k::SET_ACCESSOR => d::At_least_one_accessor_must_have_an_explicit_type_annotation_with_isolatedDeclarations,
            k::PARAMETER => d::Parameter_must_have_an_explicit_type_annotation_with_isolatedDeclarations,
            k::VARIABLE_DECLARATION => d::Variable_must_have_an_explicit_type_annotation_with_isolatedDeclarations,
            k::PROPERTY_DECLARATION | k::PROPERTY_SIGNATURE => d::Property_must_have_an_explicit_type_annotation_with_isolatedDeclarations,
            k::COMPUTED_PROPERTY_NAME => d::Computed_property_names_on_class_or_object_literals_cannot_be_inferred_with_isolatedDeclarations,
            k::SPREAD_ASSIGNMENT => d::Objects_that_contain_spread_assignments_can_t_be_inferred_with_isolatedDeclarations,
            k::SHORTHAND_PROPERTY_ASSIGNMENT => d::Objects_that_contain_shorthand_properties_can_t_be_inferred_with_isolatedDeclarations,
            k::ARRAY_LITERAL_EXPRESSION => d::Only_const_arrays_can_be_inferred_with_isolatedDeclarations,
            k::EXPORT_ASSIGNMENT => d::Default_exports_can_t_be_inferred_with_isolatedDeclarations,
            k::SPREAD_ELEMENT => d::Arrays_with_spread_elements_can_t_inferred_with_isolatedDeclarations,
            _ => d::Expression_type_can_t_be_inferred_with_isolatedDeclarations,
        }
    }

    /// `createGetIsolatedDeclarationErrors`
    fn isolated_error(&mut self, node: NodeId) {
        let mut at = node;
        while at != 0 {
            if self.kind(at) == k::HERITAGE_CLAUSE {
                return self.say(node, d::Extends_clause_can_t_contain_an_expression_with_isolatedDeclarations, Vec::new(), Vec::new());
            }
            at = self.parent(at);
        }
        let parent = self.parent(node);
        if (u::is_part_of_type_node(&self.f.tree, node) || parent != 0 && self.kind(parent) == k::TYPE_QUERY)
            && u::is_entity_name_expression(&self.f.tree, node)
        {
            let message = d::Type_containing_private_name_0_can_t_be_used_with_isolatedDeclarations;
            let related = self.parent_suggestion(node);
            return self.say(node, message, vec![self.source_text(node)], related);
        }
        let kind = self.kind(node);
        match kind {
            k::GET_ACCESSOR | k::SET_ACCESSOR => self.accessor_error(node),
            k::COMPUTED_PROPERTY_NAME | k::SHORTHAND_PROPERTY_ASSIGNMENT | k::SPREAD_ASSIGNMENT | k::ARRAY_LITERAL_EXPRESSION
            | k::SPREAD_ELEMENT => {
                let related = self.parent_suggestion(node);
                self.say(node, self.error_for(kind), Vec::new(), related);
            }
            k::METHOD_DECLARATION | k::CONSTRUCT_SIGNATURE | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION | k::FUNCTION_DECLARATION => {
                let mut related = self.parent_suggestion(node);
                related.extend(self.suggestion(node, node));
                self.say(node, self.error_for(kind), Vec::new(), related);
            }
            k::BINDING_ELEMENT => {
                self.say(node, d::Binding_elements_can_t_be_exported_directly_with_isolatedDeclarations, Vec::new(), Vec::new());
            }
            k::PROPERTY_DECLARATION | k::VARIABLE_DECLARATION => {
                let related = self.suggestion(node, node).into_iter().collect();
                self.say(node, self.error_for(kind), Vec::new(), related);
            }
            k::PARAMETER => self.parameter_error(node),
            k::PROPERTY_ASSIGNMENT => {
                let initializer = self.child(node, F::Initializer);
                self.expression_error(initializer, None);
            }
            k::CLASS_EXPRESSION => {
                self.expression_error(node, Some(d::Inference_from_class_expressions_is_not_supported_with_isolatedDeclarations));
            }
            _ => self.expression_error(node, None),
        }
    }

    fn parent_suggestion(&mut self, node: NodeId) -> Vec<Reported> {
        let declaration = self.nearest_declaration(node);
        if declaration == 0 {
            return Vec::new();
        }
        self.suggestion(declaration, declaration).into_iter().collect()
    }

    fn accessor_error(&mut self, node: NodeId) {
        let (get, set) = self.resolver.accessors(node);
        let target = if self.kind(node) == k::SET_ACCESSOR {
            self.elements(node, F::Parameters).first().copied().unwrap_or(node)
        } else {
            node
        };
        let mut related = Vec::new();
        for accessor in [set, get] {
            if accessor != 0 {
                related.extend(self.suggestion(accessor, accessor));
            }
        }
        self.say(target, self.error_for(self.kind(node)), Vec::new(), related);
    }

    fn parameter_error(&mut self, node: NodeId) {
        let parent = self.parent(node);
        if self.kind(parent) == k::SET_ACCESSOR {
            return self.accessor_error(parent);
        }
        let undefined = self.resolver.requires_adding_implicit_undefined(node);
        let initializer = self.child(node, F::Initializer);
        if !undefined && initializer != 0 {
            return self.expression_error(initializer, None);
        }
        let message = if undefined {
            d::Declaration_emit_for_this_parameter_requires_implicitly_adding_undefined_to_its_type_This_is_not_supported_with_isolatedDeclarations
        } else {
            self.error_for(k::PARAMETER)
        };
        let related = self.suggestion(node, node).into_iter().collect();
        self.say(node, message, Vec::new(), related);
    }

    fn expression_error(&mut self, node: NodeId, message: Option<Message>) {
        let declaration = self.nearest_declaration(node);
        if declaration == 0 {
            let message = message.unwrap_or(d::Expression_type_can_t_be_inferred_with_isolatedDeclarations);
            return self.say(node, message, Vec::new(), Vec::new());
        }
        // Whether only parentheses and assertions stand between it and the declaration.
        let mut holder = self.parent(node);
        while holder != 0 && self.kind(holder) != k::EXPORT_ASSIGNMENT {
            if u::is_statement(&self.f.tree, holder) {
                holder = 0;
                break;
            }
            if !matches!(self.kind(holder), k::PARENTHESIZED_EXPRESSION | k::TYPE_ASSERTION_EXPRESSION | k::AS_EXPRESSION) {
                break;
            }
            holder = self.parent(holder);
        }
        let mut related: Vec<Reported> = self.suggestion(declaration, declaration).into_iter().collect();
        let message = if declaration == holder {
            message.unwrap_or_else(|| self.error_for(self.kind(declaration)))
        } else {
            related.push(Reported {
                node,
                message: d::Add_satisfies_and_a_type_assertion_to_this_expression_satisfies_T_as_T_to_make_the_type_explicit,
                args: Vec::new(),
                related: Vec::new(),
            });
            message.unwrap_or(d::Expression_type_can_t_be_inferred_with_isolatedDeclarations)
        };
        self.say(node, message, Vec::new(), related);
    }
}
