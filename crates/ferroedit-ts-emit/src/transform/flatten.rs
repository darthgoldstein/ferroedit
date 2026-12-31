//! `flattenDestructuringBinding` and `flattenDestructuringAssignment`: a pattern taken apart into
//! the declarations or assignments it stands for. The object rest of `transformES2018` and the
//! module transforms share them.

use ferroedit_ts_syntax::ast::NodeId;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::helpers::REST;
use crate::factory::Factory;

/// A declaration the flattening of a pattern ends in.
struct Pending {
    before: Vec<NodeId>,
    name: NodeId,
    value: NodeId,
    location: NodeId,
    original: NodeId,
}

/// `FlattenContext`
pub(super) struct Flatten {
    /// Every pattern is taken apart, not only those with an object rest.
    all: bool,
    /// Temporaries are hoisted and assigned in expressions.
    hoist: bool,
    /// Declarations are made, rather than assignments.
    binding: bool,
    expressions: Vec<NodeId>,
    declarations: Vec<Pending>,
    /// An array element was replaced by a temporary, after which what is not simple is too.
    transformed_prior: bool,
}

impl Flatten {
    fn new(all: bool, hoist: bool, binding: bool) -> Flatten {
        Flatten { all, hoist, binding, expressions: Vec::new(), declarations: Vec::new(), transformed_prior: false }
    }
}

pub(super) trait Flattener {
    fn f(&self) -> &Factory;
    fn fm(&mut self) -> &mut Factory;
    /// The node as the transform that flattens writes it.
    fn visit_one(&mut self, n: NodeId) -> NodeId;
    /// A temporary, declared in the function being visited when `declare`.
    fn flatten_temporary(&mut self, declare: bool) -> NodeId;
    /// Declares a temporary that was made undeclared.
    fn declare_temporary(&mut self, name: NodeId);
    /// What one part of a pattern assigns (`createAssignmentCallback`).
    fn flatten_assign(&mut self, target: NodeId, value: NodeId, location: NodeId, original: NodeId) -> NodeId;

    /// Whether arrays are read with `__read` where a pattern is all taken apart
    /// (`downlevelIteration` before ES2015).
    fn read_arrays(&self) -> bool {
        false
    }

    /// Where among the helpers one asked for at `place` in the source stands.
    fn helper_order(&mut self, place: u32) -> u32 {
        place
    }

    // ---- the pieces --------------------------------------------------------------------------

    fn kind(&self, n: NodeId) -> u16 {
        self.f().tree.kind(n)
    }

    fn child(&self, n: NodeId, field: F) -> NodeId {
        self.f().tree.child(n, field)
    }

    fn binary(&mut self, left: NodeId, operator: u16, right: NodeId) -> NodeId {
        let token = self.fm().token(operator);
        self.fm().make(k::BINARY_EXPRESSION, &[(F::Left, left), (F::OperatorToken, token), (F::Right, right)])
    }

    fn assign(&mut self, left: NodeId, right: NodeId) -> NodeId {
        self.binary(left, k::EQUALS_TOKEN, right)
    }

    fn void_zero(&mut self) -> NodeId {
        let zero = self.fm().number("0");
        self.fm().make(k::VOID_EXPRESSION, &[(F::Expression, zero)])
    }

    fn identifier(&mut self, text: &str) -> NodeId {
        self.fm().identifier(&text.encode_utf16().collect::<Vec<u16>>())
    }

    fn call(&mut self, callee: NodeId, arguments: Vec<NodeId>) -> NodeId {
        let arguments = self.fm().list(arguments);
        self.fm().make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)])
    }

    fn conditional(&mut self, condition: NodeId, when_true: NodeId, when_false: NodeId) -> NodeId {
        let question = self.fm().token(k::QUESTION_TOKEN);
        let colon = self.fm().token(k::COLON_TOKEN);
        self.fm().make(
            k::CONDITIONAL_EXPRESSION,
            &[(F::Condition, condition), (F::QuestionToken, question), (F::WhenTrue, when_true), (F::ColonToken, colon), (F::WhenFalse, when_false)],
        )
    }

    // ---- the flattening ----------------------------------------------------------------------

    /// Whether a pattern, a declaration of one, or a list of declarations holds an object rest
    /// (`containsObjectRestOrSpread`). What its values spread does not count.
    fn has_rest(&self, n: NodeId) -> bool {
        match self.kind(n) {
            k::VARIABLE_DECLARATION_LIST => self.f().tree.elements(n, F::Declarations).iter().any(|&d| self.has_rest(d)),
            k::VARIABLE_DECLARATION | k::PARAMETER => self.has_rest(self.child(n, F::Name)),
            k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN | k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION => {
                let object = matches!(self.kind(n), k::OBJECT_BINDING_PATTERN | k::OBJECT_LITERAL_EXPRESSION);
                self.elements_of(n).into_iter().any(|element| {
                    let target = self.target_of(element);
                    object && self.is_rest_element(element) || self.is_pattern(target) && self.has_rest(target)
                })
            }
            // An element of a pattern, by what it is taken into.
            _ => {
                let target = self.target_of(n);
                target != n && self.is_pattern(target) && self.has_rest(target)
            }
        }
    }

    fn is_pattern(&self, n: NodeId) -> bool {
        n != 0
            && matches!(
                self.kind(n),
                k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN | k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION
            )
    }

    fn is_assignment(&self, n: NodeId) -> bool {
        self.kind(n) == k::BINARY_EXPRESSION && self.kind(self.child(n, F::OperatorToken)) == k::EQUALS_TOKEN
    }

    /// `getTargetOfBindingOrAssignmentElement`
    fn target_of(&self, element: NodeId) -> NodeId {
        match self.kind(element) {
            k::VARIABLE_DECLARATION | k::PARAMETER | k::BINDING_ELEMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT => self.child(element, F::Name),
            k::PROPERTY_ASSIGNMENT => self.target_of(self.child(element, F::Initializer)),
            k::SPREAD_ASSIGNMENT => self.target_of(self.child(element, F::Expression)),
            k::SPREAD_ELEMENT => self.target_of(self.child(element, F::Expression)),
            _ if self.is_assignment(element) => self.target_of(self.child(element, F::Left)),
            _ => element,
        }
    }

    /// `getInitializerOfBindingOrAssignmentElement`
    fn initializer_of(&self, element: NodeId) -> NodeId {
        match self.kind(element) {
            k::VARIABLE_DECLARATION | k::PARAMETER | k::BINDING_ELEMENT => self.child(element, F::Initializer),
            k::PROPERTY_ASSIGNMENT => {
                let value = self.child(element, F::Initializer);
                if self.is_assignment(value) { self.child(value, F::Right) } else { 0 }
            }
            k::SHORTHAND_PROPERTY_ASSIGNMENT => self.child(element, F::ObjectAssignmentInitializer),
            k::SPREAD_ELEMENT => self.initializer_of(self.child(element, F::Expression)),
            _ if self.is_assignment(element) => self.child(element, F::Right),
            _ => 0,
        }
    }

    fn is_rest_element(&self, element: NodeId) -> bool {
        match self.kind(element) {
            k::BINDING_ELEMENT => self.child(element, F::DotDotDotToken) != 0,
            k::SPREAD_ELEMENT | k::SPREAD_ASSIGNMENT => true,
            _ => false,
        }
    }

    fn property_name_of(&self, element: NodeId) -> NodeId {
        let name = self.written_name_of(element);
        // `["a"]` names the property as `"a"` does.
        if name != 0 && self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            let expression = self.child(name, F::Expression);
            if matches!(self.kind(expression), k::STRING_LITERAL | k::NUMERIC_LITERAL) {
                return expression;
            }
        }
        name
    }

    fn written_name_of(&self, element: NodeId) -> NodeId {
        match self.kind(element) {
            k::BINDING_ELEMENT => {
                let property = self.child(element, F::PropertyName);
                if property != 0 { property } else { self.child(element, F::Name) }
            }
            k::PROPERTY_ASSIGNMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT => self.child(element, F::Name),
            _ => 0,
        }
    }

    fn elements_of(&self, pattern: NodeId) -> Vec<NodeId> {
        match self.kind(pattern) {
            k::OBJECT_LITERAL_EXPRESSION => self.f().tree.elements(pattern, F::Properties).to_vec(),
            _ => self.f().tree.elements(pattern, F::Elements).to_vec(),
        }
    }

    fn assigns_name(&self, element: NodeId, name: &[u16]) -> bool {
        let target = self.target_of(element);
        if self.is_pattern(target) {
            return self.elements_of(target).into_iter().any(|e| self.assigns_name(e, name));
        }
        target != 0 && self.kind(target) == k::IDENTIFIER && self.f().tree.text(target) == name
    }

    fn has_computed_name(&self, element: NodeId) -> bool {
        let property = self.property_name_of(element);
        if property != 0
            && self.kind(property) == k::COMPUTED_PROPERTY_NAME
            && !matches!(self.kind(self.child(property, F::Expression)), k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL)
        {
            return true;
        }
        let target = self.target_of(element);
        self.is_pattern(target) && self.elements_of(target).into_iter().any(|e| self.has_computed_name(e))
    }

    fn inline(&mut self, expressions: Vec<NodeId>) -> NodeId {
        let mut joined = 0;
        for expression in expressions {
            joined = if joined == 0 { expression } else { self.binary(joined, k::COMMA_TOKEN, expression) };
        }
        joined
    }

    fn ranged_assign(&mut self, target: NodeId, value: NodeId, location: NodeId) -> NodeId {
        let assignment = self.assign(target, value);
        if location != 0 {
            self.fm().range_of(assignment, location);
        }
        assignment
    }

    /// `emitBindingOrAssignment`
    fn bind(&mut self, context: &mut Flatten, target: NodeId, value: NodeId, location: NodeId, original: NodeId) {
        if context.binding {
            let before = std::mem::take(&mut context.expressions);
            context.declarations.push(Pending { before, name: target, value, location, original });
        } else {
            let assignment = self.flatten_assign(target, value, location, original);
            context.expressions.push(assignment);
        }
    }

    /// `ensureIdentifier`
    fn ensure(&mut self, context: &mut Flatten, value: NodeId, reuse: bool, location: NodeId) -> NodeId {
        if reuse && self.kind(value) == k::IDENTIFIER {
            return value;
        }
        let temporary = self.flatten_temporary(context.hoist);
        if context.hoist {
            let assignment = self.ranged_assign(temporary, value, location);
            context.expressions.push(assignment);
        } else {
            self.bind(context, temporary, value, location, 0);
        }
        temporary
    }

    fn flatten_element(&mut self, context: &mut Flatten, element: NodeId, mut value: NodeId, location: NodeId, skip_initializer: bool) {
        let target = self.target_of(element);
        if !skip_initializer {
            let initializer = self.initializer_of(element);
            if initializer != 0 {
                let initializer = self.visit_one(initializer);
                if value != 0 {
                    // `value === void 0 ? initializer : value`
                    value = self.ensure(context, value, true, location);
                    let nothing = self.void_zero();
                    let test = self.binary(value, k::EQUALS_EQUALS_EQUALS_TOKEN, nothing);
                    let checked = self.conditional(test, initializer, value);
                    value = checked;
                    if !self.is_inlineable(initializer) && self.is_pattern(target) {
                        value = self.ensure(context, value, true, location);
                    }
                } else {
                    value = initializer;
                }
            } else if value == 0 {
                value = self.void_zero();
            }
        }
        match self.kind(target) {
            k::OBJECT_BINDING_PATTERN | k::OBJECT_LITERAL_EXPRESSION => self.flatten_object(context, element, target, value, location),
            k::ARRAY_BINDING_PATTERN | k::ARRAY_LITERAL_EXPRESSION => self.flatten_array(context, element, target, value, location),
            _ => self.bind(context, target, value, location, element),
        }
    }

    /// `isSimpleInlineableExpression`
    fn is_inlineable(&self, n: NodeId) -> bool {
        let kind = self.kind(n);
        kind != k::IDENTIFIER
            && (matches!(kind, k::STRING_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL | k::NUMERIC_LITERAL | k::TRUE_KEYWORD | k::FALSE_KEYWORD | k::NULL_KEYWORD)
                || (k::BREAK_KEYWORD..=k::OF_KEYWORD).contains(&kind))
    }

    fn flush_object(&mut self, context: &mut Flatten, elements: &mut Vec<NodeId>, value: NodeId, location: NodeId, pattern: NodeId) {
        if elements.is_empty() {
            return;
        }
        let list = self.fm().list(std::mem::take(elements));
        let made = if context.binding {
            self.fm().make(k::OBJECT_BINDING_PATTERN, &[(F::Elements, list)])
        } else {
            self.fm().make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, list)])
        };
        self.bind(context, made, value, location, pattern);
    }

    fn is_declaration_element(&self, n: NodeId) -> bool {
        matches!(self.kind(n), k::VARIABLE_DECLARATION | k::PARAMETER | k::BINDING_ELEMENT)
    }

    fn flatten_object(&mut self, context: &mut Flatten, parent: NodeId, pattern: NodeId, mut value: NodeId, location: NodeId) {
        let elements = self.elements_of(pattern);
        if elements.len() != 1 {
            let reuse = !self.is_declaration_element(parent) || !elements.is_empty();
            value = self.ensure(context, value, reuse, location);
        }
        let mut kept = Vec::new();
        let mut computed = Vec::new();
        for (i, &element) in elements.iter().enumerate() {
            if !self.is_rest_element(element) {
                let property = self.property_name_of(element);
                if !context.all && !self.has_rest(element) && self.kind(property) != k::COMPUTED_PROPERTY_NAME {
                    kept.push(self.visit_one(element));
                    continue;
                }
                self.flush_object(context, &mut kept, value, location, pattern);
                let access = match self.kind(property) {
                    k::COMPUTED_PROPERTY_NAME => {
                        let expression = self.child(property, F::Expression);
                        let expression = self.visit_one(expression);
                        let argument = self.ensure(context, expression, false, property);
                        computed.push(argument);
                        self.fm().make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, value), (F::ArgumentExpression, argument)])
                    }
                    k::STRING_LITERAL | k::NUMERIC_LITERAL | k::BIG_INT_LITERAL => {
                        let argument = self.fm().clone_node(property);
                        self.fm().make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, value), (F::ArgumentExpression, argument)])
                    }
                    _ => {
                        let text = self.f().tree.text(property).to_vec();
                        let name = self.fm().identifier(&text);
                        self.fm().make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, value), (F::Name, name)])
                    }
                };
                self.flatten_element(context, element, access, element, false);
            } else if i == elements.len() - 1 {
                self.flush_object(context, &mut kept, value, location, pattern);
                let rest = self.rest_call(value, &elements, &computed, pattern);
                self.flatten_element(context, element, rest, element, false);
            }
        }
        self.flush_object(context, &mut kept, value, location, pattern);
    }

    /// `__rest(value, ["a", "b"])`
    fn rest_call(&mut self, value: NodeId, elements: &[NodeId], computed: &[NodeId], location: NodeId) -> NodeId {
        let place = self.f().tree.node(location).pos;
        let place = self.helper_order(place);
        self.fm().helper_at(place, REST);
        let mut names = Vec::new();
        let mut computed = computed.iter();
        for &element in &elements[..elements.len() - 1] {
            let property = self.property_name_of(element);
            if property == 0 {
                continue;
            }
            if self.kind(property) == k::COMPUTED_PROPERTY_NAME {
                let Some(&temporary) = computed.next() else { continue };
                // `typeof _a === "symbol" ? _a : _a + ""`
                let read = self.fm().make(k::TYPE_OF_EXPRESSION, &[(F::Expression, temporary)]);
                let symbol = self.fm().string(&"symbol".encode_utf16().collect::<Vec<u16>>());
                let test = self.binary(read, k::EQUALS_EQUALS_EQUALS_TOKEN, symbol);
                let empty = self.fm().string(&[]);
                let joined = self.binary(temporary, k::PLUS_TOKEN, empty);
                names.push(self.conditional(test, temporary, joined));
            } else {
                let text = self.f().tree.text(property).to_vec();
                names.push(self.fm().string(&text));
            }
        }
        let list = self.fm().list(names);
        let names = self.fm().make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, list)]);
        self.fm().range_of(names, location);
        let callee = self.fm().helper_name("__rest");
        self.call(callee, vec![value, names])
    }

    /// `isSimpleBindingOrAssignmentElement`
    fn is_simple_element(&self, element: NodeId) -> bool {
        let target = self.target_of(element);
        if target == 0 || self.kind(target) == k::OMITTED_EXPRESSION {
            return true;
        }
        let property = self.property_name_of(element);
        if property != 0 && !matches!(self.kind(property), k::IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL) {
            return false;
        }
        let initializer = self.initializer_of(element);
        if initializer != 0 && !self.is_inlineable(initializer) {
            return false;
        }
        if self.is_pattern(target) {
            return self.elements_of(target).into_iter().all(|e| self.is_simple_element(e));
        }
        self.kind(target) == k::IDENTIFIER
    }

    fn flatten_array(&mut self, context: &mut Flatten, parent: NodeId, pattern: NodeId, mut value: NodeId, location: NodeId) {
        let elements = self.elements_of(pattern);
        let count = elements.len();
        if context.all && self.read_arrays() {
            let rest = elements.last().is_some_and(|&e| self.is_rest_element(e));
            let place = self.f().tree.node(location).pos;
            let order = self.helper_order(place);
            self.fm().helper_at(order, super::helpers::READ);
            let callee = self.fm().helper_name("__read");
            let mut arguments = vec![value];
            if !rest {
                arguments.push(self.fm().number(&count.to_string()));
            }
            let read = self.call(callee, arguments);
            if location != 0 {
                self.fm().range_of(read, location);
            }
            value = self.ensure(context, read, false, location);
        } else if count != 1 && (context.all || count == 0) || elements.iter().all(|&e| self.kind(e) == k::OMITTED_EXPRESSION) {
            let reuse = !self.is_declaration_element(parent) || count != 0;
            value = self.ensure(context, value, reuse, location);
        }
        let mut kept = Vec::new();
        let mut later = Vec::new();
        for (i, &element) in elements.iter().enumerate() {
            if !context.all {
                if self.has_rest(element) || context.transformed_prior && !self.is_simple_element(element) {
                    context.transformed_prior = true;
                    let temporary = self.flatten_temporary(context.hoist);
                    later.push((temporary, element));
                    let made = if context.binding { self.fm().make(k::BINDING_ELEMENT, &[(F::Name, temporary)]) } else { temporary };
                    kept.push(made);
                } else {
                    kept.push(element);
                }
            } else if self.kind(element) == k::OMITTED_EXPRESSION {
                continue;
            } else if !self.is_rest_element(element) {
                let index = self.fm().number(&i.to_string());
                let access = self.fm().make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, value), (F::ArgumentExpression, index)]);
                self.flatten_element(context, element, access, element, false);
            } else if i == count - 1 {
                let name = self.identifier("slice");
                let callee = self.fm().make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, value), (F::Name, name)]);
                let arguments = if i == 0 { Vec::new() } else { vec![self.fm().number(&i.to_string())] };
                let slice = self.call(callee, arguments);
                self.flatten_element(context, element, slice, element, false);
            }
        }
        if !kept.is_empty() {
            let list = self.fm().list(kept);
            let kind = if context.binding { k::ARRAY_BINDING_PATTERN } else { k::ARRAY_LITERAL_EXPRESSION };
            let made = self.fm().make(kind, &[(F::Elements, list)]);
            self.bind(context, made, value, location, pattern);
        }
        for (temporary, element) in later {
            self.flatten_element(context, element, temporary, element, false);
        }
    }

    /// `flattenDestructuringAssignment` of a declaration whose pattern is all taken apart, as a
    /// module transform does with the variables it declares ahead.
    fn flatten_declaration(&mut self, node: NodeId) -> Vec<NodeId> {
        let mut context = Flatten::new(true, true, false);
        self.flatten_element(&mut context, node, 0, node, false);
        context.expressions
    }

    /// `flattenDestructuringBinding`: the declarations `node` is taken apart into.
    fn flatten_binding(&mut self, mut node: NodeId, value: NodeId, all: bool, hoist: bool, skip_initializer: bool) -> Vec<NodeId> {
        let mut context = Flatten::new(all, hoist, true);
        if self.kind(node) == k::VARIABLE_DECLARATION {
            let initializer = self.child(node, F::Initializer);
            if initializer != 0
                && (self.kind(initializer) == k::IDENTIFIER && self.assigns_name(node, self.f().tree.text(initializer)) || self.has_computed_name(node))
            {
                let visited = self.visit_one(initializer);
                let temporary = self.ensure(&mut context, visited, false, initializer);
                node = self.fm().update(node, &[(F::Initializer, temporary)]);
            }
        }
        self.flatten_element(&mut context, node, value, node, skip_initializer);
        if !context.expressions.is_empty() {
            let temporary = self.flatten_temporary(false);
            let expressions = std::mem::take(&mut context.expressions);
            if hoist {
                let value = self.inline(expressions);
                self.bind(&mut context, temporary, value, 0, 0);
            } else {
                self.declare_temporary(temporary);
                if let Some(last) = context.declarations.last_mut() {
                    let value = last.value;
                    let assignment = self.assign(temporary, value);
                    last.before.push(assignment);
                    last.before.extend(expressions);
                    last.value = temporary;
                }
            }
        }
        let mut out = Vec::new();
        for pending in context.declarations {
            let value = if pending.before.is_empty() {
                pending.value
            } else {
                let mut all = pending.before;
                all.push(pending.value);
                self.inline(all)
            };
            let declaration = self.fm().make(k::VARIABLE_DECLARATION, &[(F::Name, pending.name), (F::Initializer, value)]);
            if pending.location != 0 {
                self.fm().range_of(declaration, pending.location);
            }
            // `variable.original`, which takes over nothing the emitter kept for it.
            if pending.original != 0 {
                self.fm().info(declaration).original = pending.original;
            }
            out.push(declaration);
        }
        out
    }

    /// `flattenDestructuringAssignment`
    fn flatten_assignment(&mut self, node: NodeId, all: bool, needs_value: bool) -> NodeId {
        let mut location = node;
        let mut node = node;
        let mut value = self.child(node, F::Right);
        while self.elements_of(self.child(node, F::Left)).is_empty() {
            if self.is_assignment(value) && self.is_pattern(self.child(value, F::Left)) {
                location = value;
                node = value;
                value = self.child(node, F::Right);
            } else {
                return self.visit_one(value);
            }
        }
        let mut context = Flatten::new(all, true, false);
        let mut value = self.visit_one(value);
        if self.kind(value) == k::IDENTIFIER && self.assigns_name(node, self.f().tree.text(value)) || self.has_computed_name(node) {
            value = self.ensure(&mut context, value, false, location);
        } else if needs_value {
            value = self.ensure(&mut context, value, true, location);
        } else if (self.f().tree.node(node).pos as i32) < 0 {
            location = value;
        }
        self.flatten_element(&mut context, node, value, location, true);
        let mut expressions = context.expressions;
        if needs_value {
            if expressions.is_empty() {
                return value;
            }
            expressions.push(value);
        }
        if expressions.is_empty() {
            return self.fm().make(k::OMITTED_EXPRESSION, &[]);
        }
        self.inline(expressions)
    }
}
