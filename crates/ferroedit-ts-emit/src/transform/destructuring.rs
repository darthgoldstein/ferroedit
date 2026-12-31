//! Object rest before ES2018: `flattenDestructuringBinding` and `flattenDestructuringAssignment`,
//! and where `transformES2018` calls them.

use ferroedit_ts_syntax::ast::{bits, flags, NodeId};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::Down;
use crate::factory::{visit_each_child, Visited};
use crate::node::emit as ef;
use crate::transform::helpers::REST;

/// A declaration the flattening of a pattern ends in.
struct Pending {
    before: Vec<NodeId>,
    name: NodeId,
    value: NodeId,
    location: NodeId,
    original: NodeId,
}

/// `FlattenContext`
struct Flatten {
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

impl Down<'_> {
    /// Whether a pattern, a declaration of one, or a list of declarations holds an object rest
    /// (`containsObjectRestOrSpread`). What its values spread does not count.
    fn has_rest(&self, n: NodeId) -> bool {
        match self.kind(n) {
            k::VARIABLE_DECLARATION_LIST => self.f.tree.elements(n, F::Declarations).iter().any(|&d| self.has_rest(d)),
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
            k::OBJECT_LITERAL_EXPRESSION => self.f.tree.elements(pattern, F::Properties).to_vec(),
            _ => self.f.tree.elements(pattern, F::Elements).to_vec(),
        }
    }

    fn assigns_name(&self, element: NodeId, name: &[u16]) -> bool {
        let target = self.target_of(element);
        if self.is_pattern(target) {
            return self.elements_of(target).into_iter().any(|e| self.assigns_name(e, name));
        }
        target != 0 && self.kind(target) == k::IDENTIFIER && self.f.tree.text(target) == name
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
            self.f.range_of(assignment, location);
        }
        assignment
    }

    /// `emitBindingOrAssignment`
    fn bind(&mut self, context: &mut Flatten, target: NodeId, value: NodeId, location: NodeId, original: NodeId) {
        if context.binding {
            let before = std::mem::take(&mut context.expressions);
            context.declarations.push(Pending { before, name: target, value, location, original });
        } else {
            let target = self.one(target);
            let assignment = self.ranged_assign(target, value, location);
            if original != 0 {
                self.f.set_original(assignment, original);
            }
            context.expressions.push(assignment);
        }
    }

    /// `ensureIdentifier`
    fn ensure(&mut self, context: &mut Flatten, value: NodeId, reuse: bool, location: NodeId) -> NodeId {
        if reuse && self.kind(value) == k::IDENTIFIER {
            return value;
        }
        let temporary = self.temporary(context.hoist);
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
                let initializer = self.one(initializer);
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
        let list = self.f.list(std::mem::take(elements));
        let made = if context.binding {
            self.f.make(k::OBJECT_BINDING_PATTERN, &[(F::Elements, list)])
        } else {
            self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, list)])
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
                    kept.push(self.one(element));
                    continue;
                }
                self.flush_object(context, &mut kept, value, location, pattern);
                let access = match self.kind(property) {
                    k::COMPUTED_PROPERTY_NAME => {
                        let expression = self.child(property, F::Expression);
                        let expression = self.one(expression);
                        let argument = self.ensure(context, expression, false, property);
                        computed.push(argument);
                        self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, value), (F::ArgumentExpression, argument)])
                    }
                    k::STRING_LITERAL | k::NUMERIC_LITERAL | k::BIG_INT_LITERAL => {
                        let argument = self.f.clone_node(property);
                        self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, value), (F::ArgumentExpression, argument)])
                    }
                    _ => {
                        let text = self.f.tree.text(property).to_vec();
                        let name = self.f.identifier(&text);
                        self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, value), (F::Name, name)])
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
        self.f.helper_at(self.f.tree.node(location).pos, REST);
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
                let read = self.f.make(k::TYPE_OF_EXPRESSION, &[(F::Expression, temporary)]);
                let symbol = self.f.string(&"symbol".encode_utf16().collect::<Vec<u16>>());
                let test = self.binary(read, k::EQUALS_EQUALS_EQUALS_TOKEN, symbol);
                let empty = self.f.string(&[]);
                let joined = self.binary(temporary, k::PLUS_TOKEN, empty);
                names.push(self.conditional(test, temporary, joined));
            } else {
                let text = self.f.tree.text(property).to_vec();
                names.push(self.f.string(&text));
            }
        }
        let list = self.f.list(names);
        let names = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, list)]);
        self.f.range_of(names, location);
        let callee = self.f.helper_name("__rest");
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
        if count != 1 && (context.all || count == 0) || elements.iter().all(|&e| self.kind(e) == k::OMITTED_EXPRESSION) {
            let reuse = !self.is_declaration_element(parent) || count != 0;
            value = self.ensure(context, value, reuse, location);
        }
        let mut kept = Vec::new();
        let mut later = Vec::new();
        for (i, &element) in elements.iter().enumerate() {
            if !context.all {
                if self.has_rest(element) || context.transformed_prior && !self.is_simple_element(element) {
                    context.transformed_prior = true;
                    let temporary = self.temporary(context.hoist);
                    later.push((temporary, element));
                    let made = if context.binding { self.f.make(k::BINDING_ELEMENT, &[(F::Name, temporary)]) } else { temporary };
                    kept.push(made);
                } else {
                    kept.push(element);
                }
            } else if self.kind(element) == k::OMITTED_EXPRESSION {
                continue;
            } else if !self.is_rest_element(element) {
                let index = self.f.number(&i.to_string());
                let access = self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, value), (F::ArgumentExpression, index)]);
                self.flatten_element(context, element, access, element, false);
            } else if i == count - 1 {
                let name = self.identifier("slice");
                let callee = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, value), (F::Name, name)]);
                let arguments = if i == 0 { Vec::new() } else { vec![self.f.number(&i.to_string())] };
                let slice = self.call(callee, arguments);
                self.flatten_element(context, element, slice, element, false);
            }
        }
        if !kept.is_empty() {
            let list = self.f.list(kept);
            let kind = if context.binding { k::ARRAY_BINDING_PATTERN } else { k::ARRAY_LITERAL_EXPRESSION };
            let made = self.f.make(kind, &[(F::Elements, list)]);
            self.bind(context, made, value, location, pattern);
        }
        for (temporary, element) in later {
            self.flatten_element(context, element, temporary, element, false);
        }
    }

    /// `flattenDestructuringBinding`: the declarations `node` is taken apart into.
    fn flatten_binding(&mut self, mut node: NodeId, value: NodeId, all: bool, hoist: bool, skip_initializer: bool) -> Vec<NodeId> {
        let mut context = Flatten::new(all, hoist, true);
        if self.kind(node) == k::VARIABLE_DECLARATION {
            let initializer = self.child(node, F::Initializer);
            if initializer != 0
                && (self.kind(initializer) == k::IDENTIFIER && self.assigns_name(node, self.f.tree.text(initializer)) || self.has_computed_name(node))
            {
                let visited = self.one(initializer);
                let temporary = self.ensure(&mut context, visited, false, initializer);
                node = self.f.update(node, &[(F::Initializer, temporary)]);
            }
        }
        self.flatten_element(&mut context, node, value, node, skip_initializer);
        if !context.expressions.is_empty() {
            let temporary = self.temporary(false);
            let expressions = std::mem::take(&mut context.expressions);
            if hoist {
                let value = self.inline(expressions);
                self.bind(&mut context, temporary, value, 0, 0);
            } else {
                if let Some(scope) = self.hoisted.last_mut() {
                    scope.push(temporary);
                }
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
            let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, pending.name), (F::Initializer, value)]);
            if pending.location != 0 {
                self.f.range_of(declaration, pending.location);
            }
            // `variable.original`, which takes over nothing the emitter kept for it.
            if pending.original != 0 {
                self.f.info(declaration).original = pending.original;
            }
            out.push(declaration);
        }
        out
    }

    /// `flattenDestructuringAssignment`
    fn flatten_assignment(&mut self, node: NodeId, needs_value: bool) -> NodeId {
        let mut location = node;
        let mut node = node;
        let mut value = self.child(node, F::Right);
        while self.elements_of(self.child(node, F::Left)).is_empty() {
            if self.is_assignment(value) && self.is_pattern(self.child(value, F::Left)) {
                location = value;
                node = value;
                value = self.child(node, F::Right);
            } else {
                return self.one(value);
            }
        }
        let mut context = Flatten::new(false, true, false);
        let mut value = self.one(value);
        if self.kind(value) == k::IDENTIFIER && self.assigns_name(node, self.f.tree.text(value)) || self.has_computed_name(node) {
            value = self.ensure(&mut context, value, false, location);
        } else if needs_value {
            value = self.ensure(&mut context, value, true, location);
        } else if (self.f.tree.node(node).pos as i32) < 0 {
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
            return self.f.make(k::OMITTED_EXPRESSION, &[]);
        }
        self.inline(expressions)
    }

    fn statement_of(&mut self, declarations: Vec<NodeId>) -> NodeId {
        let list = self.f.list(declarations);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, list)]);
        self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)])
    }

    /// The expressions below `n` whose value nothing reads.
    fn mark_unused(&mut self, n: NodeId) {
        if n == 0 {
            return;
        }
        match self.kind(n) {
            k::PARENTHESIZED_EXPRESSION => self.mark_unused(self.child(n, F::Expression)),
            _ => {
                self.unused.insert(n);
            }
        }
    }

    /// The object rest pass.
    pub(super) fn object_rest(&mut self, n: NodeId) -> Visited {
        match self.kind(n) {
            k::EXPRESSION_STATEMENT | k::VOID_EXPRESSION => {
                self.mark_unused(self.child(n, F::Expression));
            }
            k::FOR_STATEMENT => {
                for field in [F::Initializer, F::Incrementor] {
                    self.mark_unused(self.child(n, field));
                }
            }
            k::BINARY_EXPRESSION => {
                let operator = self.kind(self.child(n, F::OperatorToken));
                if operator == k::COMMA_TOKEN {
                    self.mark_unused(self.child(n, F::Left));
                    if self.unused.contains(&n) {
                        self.mark_unused(self.child(n, F::Right));
                    }
                } else if operator == k::EQUALS_TOKEN {
                    let left = self.child(n, F::Left);
                    if matches!(self.kind(left), k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION) && self.has_rest(left) {
                        let needs_value = !self.unused.contains(&n);
                        return Visited::One(self.flatten_assignment(n, needs_value));
                    }
                }
            }
            k::VARIABLE_STATEMENT => {
                let exported = self.has_modifier(n, k::EXPORT_KEYWORD);
                let was = std::mem::replace(&mut self.exported_variables, exported);
                let new = visit_each_child(self, n);
                self.exported_variables = was;
                return Visited::One(new);
            }
            k::VARIABLE_DECLARATION => {
                let exported = std::mem::take(&mut self.exported_variables);
                let name = self.child(n, F::Name);
                let visited = if self.is_pattern(name) && self.has_rest(name) {
                    Visited::Many(self.flatten_binding(n, 0, false, exported, false))
                } else {
                    Visited::One(visit_each_child(self, n))
                };
                self.exported_variables = exported;
                return visited;
            }
            k::CATCH_CLAUSE => {
                let declaration = self.child(n, F::VariableDeclaration);
                let name = if declaration != 0 { self.child(declaration, F::Name) } else { 0 };
                if name != 0 && self.is_pattern(name) && self.has_rest(name) {
                    let temporary = self.temporary(false);
                    let updated = self.f.update(declaration, &[(F::Initializer, temporary)]);
                    let declarations = self.flatten_binding(updated, 0, false, false, false);
                    let block = self.child(n, F::Block);
                    let mut block = self.one(block);
                    if !declarations.is_empty() {
                        let statement = self.statement_of(declarations);
                        let mut statements = vec![statement];
                        statements.extend(self.elements(block, F::Statements));
                        // A list of its own, which has no place in the source.
                        let slot = self.f.list(statements);
                        block = self.f.update(block, &[(F::Statements, slot)]);
                    }
                    let declaration = self.f.update(declaration, &[(F::Name, temporary)]);
                    return Visited::One(self.f.update(n, &[(F::VariableDeclaration, declaration), (F::Block, block)]));
                }
            }
            k::FOR_OF_STATEMENT => {
                if let Some(rewritten) = self.for_of_rest(n) {
                    return Visited::One(visit_each_child(self, rewritten));
                }
            }
            _ => {}
        }
        Visited::One(visit_each_child(self, n))
    }

    /// `for (const { a, ...b } of c)` with the pattern taken apart in the body.
    fn for_of_rest(&mut self, n: NodeId) -> Option<NodeId> {
        let initializer = self.child(n, F::Initializer);
        let inner = self.skip_parentheses(initializer);
        let is_list = self.kind(inner) == k::VARIABLE_DECLARATION_LIST;
        let taken = if is_list {
            self.has_rest(inner)
        } else {
            matches!(self.kind(inner), k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION) && self.has_rest(inner)
        };
        if !taken {
            return None;
        }
        let temporary = self.temporary(false);
        let first = if is_list {
            let declaration = self.f.tree.elements(inner, F::Declarations).first().copied()?;
            let updated = self.f.update(declaration, &[(F::Initializer, temporary)]);
            let list = self.f.list(vec![updated]);
            let list = self.f.update(inner, &[(F::Declarations, list)]);
            let statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)]);
            self.f.range_of(statement, inner);
            statement
        } else {
            let assignment = self.ranged_assign(inner, temporary, inner);
            let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, assignment)]);
            self.f.range_of(statement, inner);
            statement
        };
        let body = self.child(n, F::Statement);
        let mut statements = vec![first];
        let mut location = (-1, -1);
        if self.kind(body) == k::BLOCK {
            statements.extend(self.elements(body, F::Statements));
            location = self.f.tree.list(body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
        } else if body != 0 {
            statements.push(body);
            location = (self.f.tree.node(body).pos as i32, self.f.tree.node(body).end as i32);
        }
        let slot = self.f.list_at(statements, location.0, location.1);
        let block = self.f.make(k::BLOCK, &[(F::Statements, slot)]);
        self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
        if body != 0 {
            self.f.range_of(block, body);
        }
        let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, temporary)]);
        self.f.range_of(declaration, initializer);
        let list = self.f.list(vec![declaration]);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, list)]);
        self.f.tree.node_mut(list).flags |= flags::LET;
        self.f.range_of(list, initializer);
        Some(self.f.update(n, &[(F::Initializer, list), (F::Statement, block)]))
    }

    /// The parameters of a function that hold an object rest, and those after them, are
    /// replaced by temporaries that the body takes apart. `n` has had its children visited.
    pub(super) fn rest_parameters(&mut self, n: NodeId, original: NodeId) -> NodeId {
        let parameters = self.f.tree.elements(original, F::Parameters).to_vec();
        let Some(first) = parameters.iter().position(|&p| self.has_rest(p)) else { return n };
        let mut written = self.f.tree.elements(n, F::Parameters).to_vec();
        if written.len() != parameters.len() {
            self.unsupported = true;
            return n;
        }
        let mut statements = Vec::new();
        for (i, &parameter) in parameters.iter().enumerate().skip(first) {
            let name = self.child(parameter, F::Name);
            let pattern = self.is_pattern(name);
            let flagged = self.has_rest(parameter);
            let preceded = i > first;
            let initializer = self.child(parameter, F::Initializer);
            let temporary = if pattern || flagged && !preceded { self.temporary(false) } else { name };
            if preceded {
                let dots = self.child(written[i], F::DotDotDotToken);
                let new = self.f.make(k::PARAMETER, &[(F::DotDotDotToken, dots), (F::Name, temporary)]);
                self.f.range_of(new, parameter);
                self.f.set_original(new, parameter);
                written[i] = new;
                if pattern {
                    if !self.elements_of(name).is_empty() {
                        let declarations = self.flatten_binding(parameter, temporary, true, false, false);
                        if !declarations.is_empty() {
                            statements.push(self.statement_of(declarations));
                        }
                    } else if initializer != 0 {
                        let value = self.one(initializer);
                        let assignment = self.assign(temporary, value);
                        statements.push(self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, assignment)]));
                    }
                } else if initializer != 0 {
                    statements.push(self.default_parameter(parameter, name, initializer));
                }
            } else {
                let dots = self.child(written[i], F::DotDotDotToken);
                let value = self.child(written[i], F::Initializer);
                let new = self.f.make(k::PARAMETER, &[(F::DotDotDotToken, dots), (F::Name, temporary), (F::Initializer, value)]);
                self.f.range_of(new, parameter);
                self.f.set_original(new, parameter);
                written[i] = new;
                let declarations = self.flatten_binding(parameter, temporary, false, false, true);
                if !declarations.is_empty() {
                    statements.push(self.statement_of(declarations));
                }
            }
        }
        let list = self.f.tree.list(n, F::Parameters).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(written, list.0, list.1);
        let mut changes = vec![(F::Parameters, slot)];
        if !statements.is_empty() {
            for &statement in &statements {
                self.f.custom_prologue.insert(statement);
            }
            let written = self.child(n, F::Body);
            let body = if self.kind(written) == k::BLOCK { written } else { self.f.return_block(written) };
            let mut all = self.elements(body, F::Statements);
            let prologue = all
                .iter()
                .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
                .count();
            all.splice(prologue..prologue, statements);
            let list = self.f.tree.list(body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
            let slot = self.f.list_at(all, list.0, list.1);
            let body = self.f.update(body, &[(F::Statements, slot)]);
            // A concise body becomes a block on lines of its own.
            if self.kind(written) != k::BLOCK {
                self.f.tree.node_mut(body).bits |= bits::MULTI_LINE;
            }
            changes.push((F::Body, body));
        }
        self.f.update(n, &changes)
    }

    /// `if (name === void 0) { name = value; }`
    fn default_parameter(&mut self, parameter: NodeId, name: NodeId, initializer: NodeId) -> NodeId {
        let value = self.one(initializer);
        self.default_check(parameter, name, value)
    }

    /// `if (name === void 0) { name = value; }`, with a value already visited.
    pub(super) fn default_check(&mut self, parameter: NodeId, name: NodeId, value: NodeId) -> NodeId {
        self.f.add_emit_flags(value, ef::NO_COMMENTS | ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
        let text = self.f.tree.text(name).to_vec();
        let written = self.f.identifier(&text);
        self.f.range_of(written, name);
        self.f.add_emit_flags(written, ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
        let assignment = self.assign(written, value);
        self.f.range_of(assignment, parameter);
        self.f.add_emit_flags(assignment, ef::NO_COMMENTS);
        let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, assignment)]);
        let list = self.f.list(vec![statement]);
        let block = self.f.make(k::BLOCK, &[(F::Statements, list)]);
        self.f.range_of(block, parameter);
        self.f.add_emit_flags(block, ef::SINGLE_LINE | ef::NO_TRAILING_SOURCE_MAP | ef::NO_TOKEN_LEADING_SOURCE_MAPS | ef::NO_TOKEN_TRAILING_SOURCE_MAPS | ef::NO_COMMENTS);
        let read = self.f.identifier(&text);
        let nothing = self.void_zero();
        let test = self.binary(read, k::EQUALS_EQUALS_EQUALS_TOKEN, nothing);
        let check = self.f.make(k::IF_STATEMENT, &[(F::Expression, test), (F::ThenStatement, block)]);
        self.f.info(check).starts_on_new_line = Some(true);
        self.f.range_of(check, parameter);
        self.f.add_emit_flags(check, ef::NO_TOKEN_LEADING_SOURCE_MAPS | ef::NO_TOKEN_TRAILING_SOURCE_MAPS | ef::NO_TRAILING_SOURCE_MAP | ef::NO_COMMENTS);
        check
    }
}
