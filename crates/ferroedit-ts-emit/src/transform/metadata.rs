//! The `design:` metadata of `emitDecoratorMetadata`: `createRuntimeTypeSerializer`.

use ferroedit_ts_syntax::ast::NodeId;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::decorators::{units, Decorators};

/// How `getTypeReferenceSerializationKind` says to write a type reference.
mod reference {
    pub const UNKNOWN: u32 = 0;
    pub const CONSTRUCTOR: u32 = 1;
    pub const VOID: u32 = 2;
    pub const NUMBER: u32 = 3;
    pub const BIG_INT: u32 = 4;
    pub const STRING: u32 = 5;
    pub const BOOLEAN: u32 = 6;
    pub const ARRAY: u32 = 7;
    pub const SYMBOL: u32 = 8;
    pub const PROMISE: u32 = 9;
    pub const FUNCTION: u32 = 10;
}

const METADATA: &str = r#"var __metadata = (this && this.__metadata) || function (k, v) {
    if (typeof Reflect === "object" && typeof Reflect.metadata === "function") return Reflect.metadata(k, v);
};"#;

const ES2015: u32 = 2;
const ES2020: u32 = 7;

impl Decorators<'_> {
    /// `getOldTypeMetadata`: the calls of `__metadata` for a class, or for a member of one.
    pub(super) fn metadata(&mut self, node: NodeId, class: NodeId) -> Vec<NodeId> {
        if !self.options.emit_decorator_metadata {
            return Vec::new();
        }
        let (node, class) = (self.f.original(node), self.f.original(class));
        let kind = self.f.tree.kind(node);
        let is_class = matches!(kind, k::CLASS_DECLARATION | k::CLASS_EXPRESSION);
        let mut out = Vec::new();
        if matches!(kind, k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::PROPERTY_DECLARATION) {
            let value = match kind {
                k::PROPERTY_DECLARATION => {
                    let written = self.f.tree.child(node, F::Type);
                    self.serialize_type(written, class)
                }
                k::METHOD_DECLARATION => self.name_of("Function"),
                _ => {
                    let written = self.accessor_type(node, class);
                    self.serialize_type(written, class)
                }
            };
            out.push(self.metadata_call("design:type", value));
        }
        let constructor = if is_class { self.constructor_of(class) } else { 0 };
        if constructor != 0 || matches!(kind, k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR) {
            let value = self.parameter_types(node, class);
            out.push(self.metadata_call("design:paramtypes", value));
        }
        if kind == k::METHOD_DECLARATION {
            let written = self.f.tree.child(node, F::Type);
            let value = if written != 0 {
                self.serialize_type(written, class)
            } else if self.has_modifier(node, k::ASYNC_KEYWORD) && self.f.tree.child(node, F::AsteriskToken) == 0 {
                self.name_of("Promise")
            } else {
                self.void_zero()
            };
            out.push(self.metadata_call("design:returntype", value));
        }
        out
    }

    fn metadata_call(&mut self, key: &str, value: NodeId) -> NodeId {
        self.f.helper(3, METADATA);
        let callee = self.f.helper_name("__metadata");
        let key = self.f.string(&units(key));
        let arguments = self.f.list(vec![key, value]);
        self.f.make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)])
    }

    fn name_of(&mut self, text: &str) -> NodeId {
        self.f.identifier(&units(text))
    }

    fn void_zero(&mut self) -> NodeId {
        let zero = self.f.number("0");
        self.f.make(k::VOID_EXPRESSION, &[(F::Expression, zero)])
    }

    fn constructor_of(&self, class: NodeId) -> NodeId {
        self.f
            .tree
            .elements(class, F::Members)
            .iter()
            .copied()
            .find(|&m| self.f.tree.kind(m) == k::CONSTRUCTOR && self.f.tree.child(m, F::Body) != 0)
            .unwrap_or(0)
    }

    /// The other accessor of the pair `node` belongs to, or 0.
    fn paired_accessor(&self, node: NodeId, class: NodeId, kind: u16) -> NodeId {
        let tree = &self.f.tree;
        let name = tree.text(tree.child(node, F::Name));
        let statics = |m: NodeId| tree.elements(m, F::Modifiers).iter().any(|&x| tree.kind(x) == k::STATIC_KEYWORD);
        tree.elements(class, F::Members)
            .iter()
            .copied()
            .find(|&m| tree.kind(m) == kind && statics(m) == statics(node) && (m == node || !name.is_empty() && tree.text(tree.child(m, F::Name)) == name))
            .unwrap_or(0)
    }

    /// The type of the parameter of the setter, or else the one the getter returns.
    fn accessor_type(&self, node: NodeId, class: NodeId) -> NodeId {
        let setter = self.paired_accessor(node, class, k::SET_ACCESSOR);
        if setter != 0 {
            let value = self.f.tree.elements(setter, F::Parameters).iter().copied().find(|&p| !self.is_this_parameter(p));
            let written = value.map_or(0, |p| self.f.tree.child(p, F::Type));
            if written != 0 {
                return written;
            }
        }
        let getter = self.paired_accessor(node, class, k::GET_ACCESSOR);
        if getter != 0 {
            self.f.tree.child(getter, F::Type)
        } else {
            0
        }
    }

    fn is_this_parameter(&self, parameter: NodeId) -> bool {
        let name = self.f.tree.child(parameter, F::Name);
        self.f.tree.kind(name) == k::THIS_KEYWORD || self.f.tree.kind(name) == k::IDENTIFIER && self.f.tree.text(name) == units("this").as_slice()
    }

    fn parameter_types(&mut self, node: NodeId, class: NodeId) -> NodeId {
        let declaration = match self.f.tree.kind(node) {
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION => self.constructor_of(node),
            k::GET_ACCESSOR => {
                let setter = self.paired_accessor(node, class, k::SET_ACCESSOR);
                if setter != 0 { setter } else { node }
            }
            _ => node,
        };
        let parameters = if declaration != 0 { self.f.tree.elements(declaration, F::Parameters).to_vec() } else { Vec::new() };
        let mut types = Vec::new();
        for (i, parameter) in parameters.into_iter().enumerate() {
            if i == 0 && self.is_this_parameter(parameter) {
                continue;
            }
            let written = self.f.tree.child(parameter, F::Type);
            let value = if self.f.tree.child(parameter, F::DotDotDotToken) != 0 {
                let element = self.rest_element_type(written);
                self.serialize_type(element, class)
            } else {
                self.serialize_type(written, class)
            };
            types.push(value);
        }
        let elements = self.f.list(types);
        self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, elements)])
    }

    /// `getRestParameterElementType`
    fn rest_element_type(&self, written: NodeId) -> NodeId {
        if written != 0 && self.f.tree.kind(written) == k::ARRAY_TYPE {
            return self.f.tree.child(written, F::ElementType);
        }
        if written != 0 && self.f.tree.kind(written) == k::TYPE_REFERENCE {
            if let [only] = self.f.tree.elements(written, F::TypeArguments) {
                return *only;
            }
        }
        0
    }

    fn without_parentheses(&self, mut written: NodeId) -> NodeId {
        while written != 0 && self.f.tree.kind(written) == k::PARENTHESIZED_TYPE {
            written = self.f.tree.child(written, F::Type);
        }
        written
    }

    /// A global that an older target may not have, with `Object` for where it is missing.
    fn global_constructor(&mut self, name: &str, since: u32) -> NodeId {
        if self.options.target >= since {
            return self.name_of(name);
        }
        let tested = self.name_of(name);
        let condition = self.type_check(tested, "function");
        let then = self.name_of(name);
        let otherwise = self.name_of("Object");
        self.conditional(condition, then, otherwise)
    }

    fn binary(&mut self, left: NodeId, operator: u16, right: NodeId) -> NodeId {
        let operator = self.f.token(operator);
        self.f.make(k::BINARY_EXPRESSION, &[(F::Left, left), (F::OperatorToken, operator), (F::Right, right)])
    }

    fn type_check(&mut self, value: NodeId, name: &str) -> NodeId {
        let value = self.f.make(k::TYPE_OF_EXPRESSION, &[(F::Expression, value)]);
        let name = self.f.string(&units(name));
        self.binary(value, k::EQUALS_EQUALS_EQUALS_TOKEN, name)
    }

    fn conditional(&mut self, condition: NodeId, then: NodeId, otherwise: NodeId) -> NodeId {
        let question = self.f.token(k::QUESTION_TOKEN);
        let colon = self.f.token(k::COLON_TOKEN);
        self.f.make(
            k::CONDITIONAL_EXPRESSION,
            &[(F::Condition, condition), (F::QuestionToken, question), (F::WhenTrue, then), (F::ColonToken, colon), (F::WhenFalse, otherwise)],
        )
    }

    /// `serializeTypeNode`
    fn serialize_type(&mut self, written: NodeId, class: NodeId) -> NodeId {
        let written = self.without_parentheses(written);
        if written == 0 {
            return self.name_of("Object");
        }
        match self.f.tree.kind(written) {
            k::VOID_KEYWORD | k::UNDEFINED_KEYWORD | k::NEVER_KEYWORD => self.void_zero(),
            k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE => self.name_of("Function"),
            k::ARRAY_TYPE | k::TUPLE_TYPE => self.name_of("Array"),
            k::TYPE_PREDICATE => {
                if self.f.tree.child(written, F::AssertsModifier) != 0 {
                    self.void_zero()
                } else {
                    self.name_of("Boolean")
                }
            }
            k::BOOLEAN_KEYWORD => self.name_of("Boolean"),
            k::TEMPLATE_LITERAL_TYPE | k::STRING_KEYWORD => self.name_of("String"),
            k::OBJECT_KEYWORD => self.name_of("Object"),
            k::LITERAL_TYPE => {
                let mut literal = self.f.tree.child(written, F::Literal);
                if self.f.tree.kind(literal) == k::PREFIX_UNARY_EXPRESSION {
                    literal = self.f.tree.child(literal, F::Operand);
                }
                match self.f.tree.kind(literal) {
                    k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL => self.name_of("String"),
                    k::NUMERIC_LITERAL => self.name_of("Number"),
                    k::BIG_INT_LITERAL => self.global_constructor("BigInt", ES2020),
                    k::TRUE_KEYWORD | k::FALSE_KEYWORD => self.name_of("Boolean"),
                    k::NULL_KEYWORD => self.void_zero(),
                    _ => self.name_of("Object"),
                }
            }
            k::NUMBER_KEYWORD => self.name_of("Number"),
            k::BIG_INT_KEYWORD => self.global_constructor("BigInt", ES2020),
            k::SYMBOL_KEYWORD => self.global_constructor("Symbol", ES2015),
            k::TYPE_REFERENCE => self.serialize_reference(written, class),
            k::INTERSECTION_TYPE => {
                let types = self.f.tree.elements(written, F::Types).to_vec();
                self.serialize_constituents(&types, true, class)
            }
            k::UNION_TYPE => {
                let types = self.f.tree.elements(written, F::Types).to_vec();
                self.serialize_constituents(&types, false, class)
            }
            k::CONDITIONAL_TYPE => {
                let types = [self.f.tree.child(written, F::TrueType), self.f.tree.child(written, F::FalseType)];
                self.serialize_constituents(&types, false, class)
            }
            k::TYPE_OPERATOR if self.f.tree.node(written).aux as u16 == k::READONLY_KEYWORD => {
                let inner = self.f.tree.child(written, F::Type);
                self.serialize_type(inner, class)
            }
            _ => self.name_of("Object"),
        }
    }

    fn serialize_constituents(&mut self, types: &[NodeId], intersection: bool, class: NodeId) -> NodeId {
        // What the constituents so far are written as, and its name where it has one.
        let mut result: Option<(NodeId, Vec<u16>)> = None;
        for &written in types {
            let written = self.without_parentheses(written);
            match self.f.tree.kind(written) {
                k::NEVER_KEYWORD => {
                    if intersection {
                        return self.void_zero();
                    }
                    continue;
                }
                k::UNKNOWN_KEYWORD => {
                    if !intersection {
                        return self.name_of("Object");
                    }
                    continue;
                }
                k::ANY_KEYWORD => return self.name_of("Object"),
                _ => {}
            }
            let null = self.f.tree.kind(written) == k::LITERAL_TYPE && self.f.tree.kind(self.f.tree.child(written, F::Literal)) == k::NULL_KEYWORD;
            if !self.options.strict_null_checks && (null || self.f.tree.kind(written) == k::UNDEFINED_KEYWORD) {
                continue;
            }
            let constituent = self.serialize_type(written, class);
            let shape = self.shape(constituent);
            if shape == units("Object") {
                return constituent;
            }
            match &result {
                Some((_, first)) if *first != shape => return self.name_of("Object"),
                Some(_) => {}
                None => result = Some((constituent, shape)),
            }
        }
        match result {
            Some((node, _)) => node,
            None => self.void_zero(),
        }
    }

    /// What `equateSerializedTypeNodes` compares: the text of an expression, with all the
    /// temporaries alike.
    fn shape(&self, n: NodeId) -> Vec<u16> {
        let tree = &self.f.tree;
        let kind = tree.kind(n);
        if kind == k::IDENTIFIER {
            return if self.temporary_names.contains(&n) { units("_") } else { tree.text(n).to_vec() };
        }
        let mut out = units(&format!("{kind}:"));
        out.extend_from_slice(tree.text(n));
        let mut children = Vec::new();
        tree.for_each_child(n, &mut |child| {
            children.push(child);
            false
        });
        for child in children {
            out.push(u16::from(b'('));
            out.extend(self.shape(child));
            out.push(u16::from(b')'));
        }
        out
    }

    fn serialize_reference(&mut self, written: NodeId, class: NodeId) -> NodeId {
        let name = self.f.tree.child(written, F::TypeName);
        match self.resolver.type_serialization_kind(name, class) {
            reference::UNKNOWN => {
                let mut n = written;
                loop {
                    let parent = self.f.tree.node(n).parent;
                    if parent == 0 {
                        break;
                    }
                    if self.f.tree.kind(parent) == k::CONDITIONAL_TYPE
                        && (self.f.tree.child(parent, F::TrueType) == n || self.f.tree.child(parent, F::FalseType) == n)
                    {
                        return self.name_of("Object");
                    }
                    n = parent;
                }
                let serialized = self.entity_fallback(name);
                let temp = self.hoisted_temporary();
                let target = self.temporary_reference(&temp);
                let assigned = self.binary(target, k::EQUALS_TOKEN, serialized);
                let condition = self.type_check(assigned, "function");
                let then = self.temporary_reference(&temp);
                let otherwise = self.name_of("Object");
                self.conditional(condition, then, otherwise)
            }
            reference::CONSTRUCTOR => self.entity_expression(name),
            reference::VOID => self.void_zero(),
            reference::NUMBER => self.name_of("Number"),
            reference::BIG_INT => self.global_constructor("BigInt", ES2020),
            reference::STRING => self.name_of("String"),
            reference::BOOLEAN => self.name_of("Boolean"),
            reference::ARRAY => self.name_of("Array"),
            reference::SYMBOL => self.global_constructor("Symbol", ES2015),
            reference::PROMISE => self.name_of("Promise"),
            reference::FUNCTION => self.name_of("Function"),
            _ => self.name_of("Object"),
        }
    }

    /// The name after a dot, mapped to where it is written.
    fn member_name(&mut self, name: NodeId) -> NodeId {
        let text = self.f.tree.text(name).to_vec();
        let copy = self.f.identifier(&text);
        self.f.range_of(copy, name);
        copy
    }

    fn temporary_reference(&mut self, text: &[u16]) -> NodeId {
        let id = self.f.identifier(text);
        self.temporary_names.insert(id);
        id
    }

    /// The name of a type as the value of that name.
    fn entity_expression(&mut self, name: NodeId) -> NodeId {
        if self.f.tree.kind(name) == k::QUALIFIED_NAME {
            let (left, right) = (self.f.tree.child(name, F::Left), self.f.tree.child(name, F::Right));
            let left = self.entity_expression(left);
            let right = self.member_name(right);
            return self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, left), (F::Name, right)]);
        }
        let text = self.f.tree.text(name).to_vec();
        let copy = self.f.identifier(&text);
        self.f.range_of(copy, name);
        // The module transform names an import by where it is used.
        self.f.reference_locations.insert(copy, name);
        copy
    }

    /// `typeof X !== "undefined" && X`
    fn checked(&mut self, left: NodeId, right: NodeId) -> NodeId {
        let tested = self.f.make(k::TYPE_OF_EXPRESSION, &[(F::Expression, left)]);
        let undefined = self.f.string(&units("undefined"));
        let condition = self.binary(tested, k::EXCLAMATION_EQUALS_EQUALS_TOKEN, undefined);
        self.binary(condition, k::AMPERSAND_AMPERSAND_TOKEN, right)
    }

    /// The same, for a name that may not be there at all.
    fn entity_fallback(&mut self, name: NodeId) -> NodeId {
        if self.f.tree.kind(name) != k::QUALIFIED_NAME {
            let tested = self.entity_expression(name);
            let value = self.entity_expression(name);
            return self.checked(tested, value);
        }
        let (left, right) = (self.f.tree.child(name, F::Left), self.f.tree.child(name, F::Right));
        if self.f.tree.kind(left) != k::QUALIFIED_NAME {
            let tested = self.entity_expression(left);
            let value = self.entity_expression(name);
            return self.checked(tested, value);
        }
        // `a && (_a = b) !== void 0 && _a.c`
        let fallback = self.entity_fallback(left);
        let (first, second) = (self.f.tree.child(fallback, F::Left), self.f.tree.child(fallback, F::Right));
        let temp = self.hoisted_temporary();
        let target = self.temporary_reference(&temp);
        let assigned = self.binary(target, k::EQUALS_TOKEN, second);
        let nothing = self.void_zero();
        let defined = self.binary(assigned, k::EXCLAMATION_EQUALS_EQUALS_TOKEN, nothing);
        let both = self.binary(first, k::AMPERSAND_AMPERSAND_TOKEN, defined);
        let object = self.temporary_reference(&temp);
        let member = self.member_name(right);
        let access = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, member)]);
        self.binary(both, k::AMPERSAND_AMPERSAND_TOKEN, access)
    }
}
