//! The transforms for targets before ESNext: class fields, ES2021, ES2020, ES2019, ES2018,
//! ES2017 and ES2016. What they cannot write yet they report, and the file is then written as
//! nothing rather than wrongly.

use ferroedit_ts_syntax::ast::{bits, flags, NodeId, LIST_BIT};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::Options;
use crate::factory::{visit_each_child, Factory, Visited, Visitor};
use crate::node::emit as ef;

#[derive(Clone, Copy, PartialEq)]
enum Pass {
    ClassFields,
    LogicalAssignment,
    Optional,
    CatchBinding,
    Spread,
    Async,
    Power,
}

struct Down<'a> {
    f: &'a mut Factory,
    options: &'a Options,
    pass: Pass,
    /// The temporaries to declare in each function being visited.
    hoisted: Vec<Vec<NodeId>>,
    /// Inside the body of a function being made a generator.
    in_async: bool,
    /// Whether `this` means something where the visit is.
    has_this: bool,
    unsupported: bool,
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub const AWAITER_PRIORITY: u8 = 5;

/// `false` where the file holds something that is not ported.
pub fn transform(f: &mut Factory, options: &Options) -> bool {
    if f.tree.is_declaration_file {
        return true;
    }
    let target = options.target;
    let mut passes = Vec::new();
    if target < 9 || !options.use_define_for_class_fields {
        passes.push(Pass::ClassFields);
    }
    if target < 8 {
        passes.push(Pass::LogicalAssignment);
    }
    if target < 7 {
        passes.push(Pass::Optional);
    }
    if target < 6 {
        passes.push(Pass::CatchBinding);
    }
    if target < 5 {
        passes.push(Pass::Spread);
    }
    if target < 4 {
        passes.push(Pass::Async);
    }
    if target < 3 {
        passes.push(Pass::Power);
    }
    let mut ok = true;
    if target < 99 {
        ok &= !needs_more(f, options, f.tree.root);
    }
    if !ok {
        return false;
    }
    for pass in passes {
        // At the top of a file that is not strict, `this` is the global object.
        let strict = options.always_strict
            || f.tree.external_module_indicator != 0
            || f.tree.elements(f.tree.root, F::Statements).first().is_some_and(|&s| {
                f.tree.kind(s) == k::EXPRESSION_STATEMENT && f.tree.text(f.tree.child(s, F::Expression)) == units("use strict").as_slice()
            });
        let mut t = Down { f, options, pass, hoisted: vec![Vec::new()], in_async: false, has_this: !strict, unsupported: false };
        let root = t.f.tree.root;
        let new = visit_each_child(&mut t, root);
        t.f.tree.root = new;
        let hoisted = t.hoisted.pop().unwrap_or_default();
        if !hoisted.is_empty() {
            let statements = t.elements(new, F::Statements);
            let statements = t.f.declare_variables(statements, hoisted);
            let list = t.f.tree.list(new, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
            let slot = t.f.list_at(statements, list.0, list.1);
            t.f.tree.root = t.f.update(new, &[(F::Statements, slot)]);
        }
        if t.unsupported {
            return false;
        }
    }
    true
}

/// What no pass here writes: `using`, standard decorators, object rest, async generators and
/// private names.
fn needs_more(f: &Factory, options: &Options, node: NodeId) -> bool {
    let tree = &f.tree;
    let target = options.target;
    let kind = tree.kind(node);
    let here = match kind {
        k::VARIABLE_DECLARATION_LIST => tree.flags(node) & flags::USING != 0,
        k::DECORATOR => !options.experimental_decorators,
        k::PRIVATE_IDENTIFIER => target < 9,
        k::CLASS_STATIC_BLOCK_DECLARATION => target < 9,
        k::OBJECT_BINDING_PATTERN => {
            target < 5 && tree.elements(node, F::Elements).iter().any(|&e| tree.child(e, F::DotDotDotToken) != 0)
        }
        // `({ ...rest } = value)`
        k::BINARY_EXPRESSION => {
            let left = tree.child(node, F::Left);
            target < 5
                && tree.kind(tree.child(node, F::OperatorToken)) == k::EQUALS_TOKEN
                && tree.kind(left) == k::OBJECT_LITERAL_EXPRESSION
                && tree.elements(left, F::Properties).iter().any(|&p| tree.kind(p) == k::SPREAD_ASSIGNMENT)
        }
        k::FOR_OF_STATEMENT => target < 5 && tree.child(node, F::AwaitModifier) != 0,
        k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION | k::METHOD_DECLARATION => {
            target < 5 && tree.child(node, F::AsteriskToken) != 0 && tree.elements(node, F::Modifiers).iter().any(|&m| tree.kind(m) == k::ASYNC_KEYWORD)
        }
        _ => false,
    };
    here || tree.for_each_child(node, &mut |child| needs_more(f, options, child))
}

impl Visitor for Down<'_> {
    fn factory(&mut self) -> &mut Factory {
        self.f
    }

    fn visit(&mut self, n: NodeId) -> Visited {
        let kind = self.kind(n);
        if u::is_function_like_kind(kind) && self.child(n, F::Body) != 0 {
            return Visited::One(self.function(n));
        }
        match self.pass {
            Pass::ClassFields => match kind {
                k::CLASS_DECLARATION => self.class(n),
                k::CLASS_EXPRESSION => {
                    // A static field is written after the class, which an expression has no
                    // place for without a name of its own.
                    if self.f.tree.elements(n, F::Members).iter().any(|&m| {
                        self.options.target < 9 && self.is_field(m) && self.has_modifier(m, k::STATIC_KEYWORD) && self.child(m, F::Initializer) != 0
                    }) {
                        self.unsupported = true;
                        return Visited::One(n);
                    }
                    self.class(n)
                }
                _ => Visited::One(visit_each_child(self, n)),
            },
            Pass::LogicalAssignment => Visited::One(self.logical_assignment(n)),
            Pass::Optional => Visited::One(self.optional(n)),
            Pass::CatchBinding => {
                if kind == k::CATCH_CLAUSE && self.child(n, F::VariableDeclaration) == 0 {
                    let block = self.child(n, F::Block);
                    let block = self.one(block);
                    let name = self.temporary(false);
                    let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name)]);
                    return Visited::One(self.f.update(n, &[(F::VariableDeclaration, declaration), (F::Block, block)]));
                }
                Visited::One(visit_each_child(self, n))
            }
            Pass::Spread => Visited::One(self.spread(n)),
            Pass::Async => Visited::One(self.await_expression(n)),
            Pass::Power => Visited::One(self.power(n)),
        }
    }
}

impl Down<'_> {
    fn kind(&self, n: NodeId) -> u16 {
        self.f.tree.kind(n)
    }

    fn child(&self, n: NodeId, field: F) -> NodeId {
        self.f.tree.child(n, field)
    }

    fn elements(&self, n: NodeId, field: F) -> Vec<NodeId> {
        self.f.tree.elements(n, field).to_vec()
    }

    fn has_modifier(&self, n: NodeId, kind: u16) -> bool {
        self.f.tree.elements(n, F::Modifiers).iter().any(|&m| self.kind(m) == kind)
    }

    fn one(&mut self, n: NodeId) -> NodeId {
        if n == 0 {
            return 0;
        }
        match self.visit(n) {
            Visited::One(e) => e,
            Visited::Many(e) => e.first().copied().unwrap_or(0),
            Visited::Removed => 0,
        }
    }

    // ---- the pieces --------------------------------------------------------------------------

    /// A temporary, declared in the function being visited when `declare`.
    fn temporary(&mut self, declare: bool) -> NodeId {
        let name = self.f.temporary();
        if declare {
            if let Some(scope) = self.hoisted.last_mut() {
                scope.push(name);
            }
        }
        name
    }

    fn binary(&mut self, left: NodeId, operator: u16, right: NodeId) -> NodeId {
        let token = self.f.token(operator);
        self.f.make(k::BINARY_EXPRESSION, &[(F::Left, left), (F::OperatorToken, token), (F::Right, right)])
    }

    fn assign(&mut self, left: NodeId, right: NodeId) -> NodeId {
        self.binary(left, k::EQUALS_TOKEN, right)
    }

    fn void_zero(&mut self) -> NodeId {
        let zero = self.f.number("0");
        self.f.make(k::VOID_EXPRESSION, &[(F::Expression, zero)])
    }

    fn identifier(&mut self, text: &str) -> NodeId {
        self.f.identifier(&units(text))
    }

    fn call(&mut self, callee: NodeId, arguments: Vec<NodeId>) -> NodeId {
        let arguments = self.f.list(arguments);
        self.f.make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)])
    }

    fn method_call(&mut self, object: &str, name: &str, arguments: Vec<NodeId>) -> NodeId {
        let object = self.identifier(object);
        let name = self.identifier(name);
        let callee = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)]);
        self.call(callee, arguments)
    }

    fn conditional(&mut self, condition: NodeId, when_true: NodeId, when_false: NodeId) -> NodeId {
        let question = self.f.token(k::QUESTION_TOKEN);
        let colon = self.f.token(k::COLON_TOKEN);
        self.f.make(
            k::CONDITIONAL_EXPRESSION,
            &[(F::Condition, condition), (F::QuestionToken, question), (F::WhenTrue, when_true), (F::ColonToken, colon), (F::WhenFalse, when_false)],
        )
    }

    fn is_copiable(&self, n: NodeId) -> bool {
        let kind = self.kind(n);
        matches!(kind, k::IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL)
            || (k::BREAK_KEYWORD..=k::OF_KEYWORD).contains(&kind)
    }

    // ---- functions ---------------------------------------------------------------------------

    /// A function, whose temporaries are its own.
    fn function(&mut self, n: NodeId) -> NodeId {
        let kind = self.kind(n);
        let asynchronous = self.has_modifier(n, k::ASYNC_KEYWORD);
        let saved = (self.in_async, self.has_this);
        self.in_async = self.pass == Pass::Async && asynchronous;
        if kind != k::ARROW_FUNCTION {
            self.has_this = true;
        }
        self.hoisted.push(Vec::new());
        let mut new = visit_each_child(self, n);
        let hoisted = self.hoisted.pop().unwrap_or_default();
        if !hoisted.is_empty() {
            let body = self.child(new, F::Body);
            let body = if self.kind(body) == k::BLOCK { body } else { self.f.return_block(body) };
            let statements = self.elements(body, F::Statements);
            let statements = self.f.declare_variables(statements, hoisted);
            let list = self.f.tree.list(body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
            let slot = self.f.list_at(statements, list.0, list.1);
            let body = self.f.update(body, &[(F::Statements, slot)]);
            new = self.f.update(new, &[(F::Body, body)]);
        }
        let this = self.has_this;
        (self.in_async, self.has_this) = saved;
        if self.pass == Pass::Async && asynchronous && self.child(n, F::AsteriskToken) == 0 {
            new = self.awaiter(new, n, this);
        }
        new
    }

    /// `__awaiter(this, void 0, void 0, function* () { ... })`
    fn awaiter(&mut self, n: NodeId, original: NodeId, this: bool) -> NodeId {
        let simple = self.f.tree.elements(original, F::Parameters).iter().all(|&p| {
            self.kind(self.child(p, F::Name)) == k::IDENTIFIER && self.child(p, F::Initializer) == 0
        });
        if self.uses_arguments_or_super(original) {
            self.unsupported = true;
            return n;
        }
        self.f.helper(AWAITER_PRIORITY, AWAITER);
        let arrow = self.kind(n) == k::ARROW_FUNCTION;
        let body = self.child(n, F::Body);
        let inner = if self.kind(body) == k::BLOCK { body } else { self.f.return_block(body) };
        let star = self.f.token(k::ASTERISK_TOKEN);
        let parameters = self.f.list(Vec::new());
        let arrow_arguments;
        let (parameters, outer) = if simple {
            arrow_arguments = None;
            (parameters, None)
        } else {
            let (outer, names) = self.outer_parameters(n, arrow);
            arrow_arguments = Some(names);
            let inner = self.f.tree.list(n, F::Parameters).map_or((-1, -1), |l| (l.pos, l.end));
            let inner_parameters = self.elements(n, F::Parameters);
            (self.f.list_at(inner_parameters, inner.0, inner.1), Some(outer))
        };
        let generator = self.f.make(k::FUNCTION_EXPRESSION, &[(F::AsteriskToken, star), (F::Parameters, parameters), (F::Body, inner)]);
        self.f.reuse_temporaries.insert(generator);
        let first = if this { self.f.token(k::THIS_KEYWORD) } else { self.void_zero() };
        let second = match arrow_arguments {
            None => self.void_zero(),
            Some(names) if arrow => {
                let slot = self.f.list(names);
                self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, slot)])
            }
            Some(_) => self.identifier("arguments"),
        };
        let third = self.void_zero();
        let callee = self.f.helper_name("__awaiter");
        let call = self.call(callee, vec![first, second, third, generator]);
        let modifiers: Vec<NodeId> = self.elements(n, F::Modifiers).into_iter().filter(|&m| self.kind(m) != k::ASYNC_KEYWORD).collect();
        let modifiers = if modifiers.is_empty() { 0 } else { self.f.list(modifiers) };
        let new_body = if arrow {
            call
        } else {
            let statement = self.f.make(k::RETURN_STATEMENT, &[(F::Expression, call)]);
            let statements = self.f.list(vec![statement]);
            let block = self.f.make(k::BLOCK, &[(F::Statements, statements)]);
            self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
            self.f.range_of(block, body);
            block
        };
        match outer {
            None => self.f.update(n, &[(F::Modifiers, modifiers), (F::Body, new_body)]),
            Some(outer) => self.f.update(n, &[(F::Modifiers, modifiers), (F::Parameters, outer), (F::Body, new_body)]),
        }
    }

    /// The parameters left on an `async` function whose own need evaluating inside the
    /// generator, and what an arrow passes on to it.
    fn outer_parameters(&mut self, function: NodeId, arrow: bool) -> (u32, Vec<NodeId>) {
        let mut parameters = Vec::new();
        let mut names = Vec::new();
        for parameter in self.elements(function, F::Parameters) {
            let dots = self.child(parameter, F::DotDotDotToken);
            if dots != 0 || self.child(parameter, F::Initializer) != 0 {
                if arrow {
                    let name = self.f.unique_identifier(&units("args"));
                    let dots = self.f.token(k::DOT_DOT_DOT_TOKEN);
                    parameters.push(self.f.make(k::PARAMETER, &[(F::DotDotDotToken, dots), (F::Name, name)]));
                    names.push(self.f.make(k::SPREAD_ELEMENT, &[(F::Expression, name)]));
                }
                break;
            }
            let written = self.child(parameter, F::Name);
            let name = if self.kind(written) == k::IDENTIFIER {
                let base = self.f.tree.text(written).to_vec();
                self.f.unique_identifier(&base)
            } else {
                let name = self.f.temporary();
                self.f.reserved.insert(name);
                name
            };
            parameters.push(self.f.make(k::PARAMETER, &[(F::Name, name)]));
            names.push(name);
        }
        let range = self.f.tree.list(function, F::Parameters).map_or((-1, -1), |l| (l.pos, l.end));
        (self.f.list_at(parameters, range.0, range.1), names)
    }

    fn uses_arguments_or_super(&self, function: NodeId) -> bool {
        let mut stack = vec![self.child(function, F::Body)];
        while let Some(n) = stack.pop() {
            let kind = self.kind(n);
            if kind == k::SUPER_KEYWORD || kind == k::IDENTIFIER && self.f.tree.text(n) == units("arguments").as_slice() {
                return true;
            }
            if u::is_function_like_kind(kind) && kind != k::ARROW_FUNCTION {
                continue;
            }
            self.f.tree.for_each_child(n, &mut |c| {
                stack.push(c);
                false
            });
        }
        false
    }

    fn await_expression(&mut self, n: NodeId) -> NodeId {
        if !self.in_async || self.kind(n) != k::AWAIT_EXPRESSION {
            return visit_each_child(self, n);
        }
        let expression = self.child(n, F::Expression);
        let expression = self.one(expression);
        let node = self.f.make(k::YIELD_EXPRESSION, &[(F::Expression, expression)]);
        self.f.range_of(node, n);
        self.f.set_original(node, n);
        node
    }

    // ---- ES2021, ES2016 ----------------------------------------------------------------------

    /// `a ||= b` as `a || (a = b)`.
    fn logical_assignment(&mut self, n: NodeId) -> NodeId {
        if self.kind(n) != k::BINARY_EXPRESSION {
            return visit_each_child(self, n);
        }
        let operator = match self.kind(self.child(n, F::OperatorToken)) {
            k::BAR_BAR_EQUALS_TOKEN => k::BAR_BAR_TOKEN,
            k::AMPERSAND_AMPERSAND_EQUALS_TOKEN => k::AMPERSAND_AMPERSAND_TOKEN,
            k::QUESTION_QUESTION_EQUALS_TOKEN => k::QUESTION_QUESTION_TOKEN,
            _ => return visit_each_child(self, n),
        };
        let (left, right) = (self.child(n, F::Left), self.child(n, F::Right));
        let mut left = self.one(left);
        while self.kind(left) == k::PARENTHESIZED_EXPRESSION {
            left = self.child(left, F::Expression);
        }
        let mut right = self.one(right);
        while self.kind(right) == k::PARENTHESIZED_EXPRESSION {
            right = self.child(right, F::Expression);
        }
        let mut target = left;
        let kind = self.kind(left);
        if matches!(kind, k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
            let object = self.child(left, F::Expression);
            let (object_again, object_first) = if self.is_copiable(object) {
                (object, object)
            } else {
                let temporary = self.temporary(true);
                (temporary, self.assign(temporary, object))
            };
            if kind == k::PROPERTY_ACCESS_EXPRESSION {
                let name = self.child(left, F::Name);
                target = self.f.make(kind, &[(F::Expression, object_again), (F::Name, name)]);
                left = self.f.make(kind, &[(F::Expression, object_first), (F::Name, name)]);
            } else {
                let argument = self.child(left, F::ArgumentExpression);
                let (argument_again, argument_first) = if self.is_copiable(argument) {
                    (argument, argument)
                } else {
                    let temporary = self.temporary(true);
                    (temporary, self.assign(temporary, argument))
                };
                target = self.f.make(kind, &[(F::Expression, object_again), (F::ArgumentExpression, argument_again)]);
                left = self.f.make(kind, &[(F::Expression, object_first), (F::ArgumentExpression, argument_first)]);
            }
        }
        let assignment = self.assign(target, right);
        let assignment = self.f.make(k::PARENTHESIZED_EXPRESSION, &[(F::Expression, assignment)]);
        self.binary(left, operator, assignment)
    }

    /// `a ** b` as `Math.pow(a, b)`.
    fn power(&mut self, n: NodeId) -> NodeId {
        if self.kind(n) != k::BINARY_EXPRESSION {
            return visit_each_child(self, n);
        }
        let operator = self.kind(self.child(n, F::OperatorToken));
        if !matches!(operator, k::ASTERISK_ASTERISK_TOKEN | k::ASTERISK_ASTERISK_EQUALS_TOKEN) {
            return visit_each_child(self, n);
        }
        let (left, right) = (self.child(n, F::Left), self.child(n, F::Right));
        let left = self.one(left);
        let right = self.one(right);
        if operator == k::ASTERISK_ASTERISK_TOKEN {
            let call = self.method_call("Math", "pow", vec![left, right]);
            self.f.range_of(call, n);
            return call;
        }
        let (mut target, mut value) = (left, left);
        match self.kind(left) {
            k::ELEMENT_ACCESS_EXPRESSION => {
                let object = self.temporary(true);
                let argument = self.temporary(true);
                let (o, a) = (self.child(left, F::Expression), self.child(left, F::ArgumentExpression));
                let first_object = self.assign(object, o);
                self.f.range_of(first_object, o);
                let first_argument = self.assign(argument, a);
                self.f.range_of(first_argument, a);
                target = self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, first_object), (F::ArgumentExpression, first_argument)]);
                value = self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, object), (F::ArgumentExpression, argument)]);
                self.f.range_of(target, left);
                self.f.range_of(value, left);
            }
            k::PROPERTY_ACCESS_EXPRESSION => {
                let object = self.temporary(true);
                let (o, name) = (self.child(left, F::Expression), self.child(left, F::Name));
                let first = self.assign(object, o);
                self.f.range_of(first, o);
                target = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, first), (F::Name, name)]);
                value = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)]);
                self.f.range_of(target, left);
                self.f.range_of(value, left);
            }
            _ => {}
        }
        let call = self.method_call("Math", "pow", vec![value, right]);
        self.f.range_of(call, n);
        let assignment = self.assign(target, call);
        self.f.range_of(assignment, n);
        assignment
    }

    // ---- ES2018 ------------------------------------------------------------------------------

    /// `{ ...a, b }` as `Object.assign(Object.assign({}, a), { b })`.
    fn spread(&mut self, n: NodeId) -> NodeId {
        if self.kind(n) != k::OBJECT_LITERAL_EXPRESSION
            || !self.f.tree.elements(n, F::Properties).iter().any(|&p| self.kind(p) == k::SPREAD_ASSIGNMENT)
        {
            return visit_each_child(self, n);
        }
        let mut segments = Vec::new();
        let mut properties = Vec::new();
        for property in self.elements(n, F::Properties) {
            if self.kind(property) == k::SPREAD_ASSIGNMENT {
                if !properties.is_empty() {
                    segments.push(self.object(std::mem::take(&mut properties)));
                }
                let expression = self.child(property, F::Expression);
                segments.push(self.one(expression));
            } else {
                properties.push(self.one(property));
            }
        }
        if !properties.is_empty() {
            segments.push(self.object(properties));
        }
        if self.kind(segments[0]) != k::OBJECT_LITERAL_EXPRESSION {
            let empty = self.object(Vec::new());
            segments.insert(0, empty);
        }
        let mut expression = segments[0];
        for &segment in &segments[1..] {
            expression = self.method_call("Object", "assign", vec![expression, segment]);
        }
        expression
    }

    fn object(&mut self, properties: Vec<NodeId>) -> NodeId {
        let properties = self.f.list(properties);
        self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)])
    }

    // ---- ES2020 ------------------------------------------------------------------------------

    fn is_optional_chain(&self, n: NodeId) -> bool {
        matches!(self.kind(n), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::CALL_EXPRESSION)
            && self.f.tree.flags(n) & flags::OPTIONAL_CHAIN != 0
    }

    fn skip_parentheses(&self, mut n: NodeId) -> NodeId {
        while self.kind(n) == k::PARENTHESIZED_EXPRESSION {
            n = self.child(n, F::Expression);
        }
        n
    }

    /// `left !== null && right !== void 0`, or `===` and `||` when inverted.
    fn not_null(&mut self, left: NodeId, right: NodeId, invert: bool) -> NodeId {
        let equality = if invert { k::EQUALS_EQUALS_EQUALS_TOKEN } else { k::EXCLAMATION_EQUALS_EQUALS_TOKEN };
        let null = self.f.token(k::NULL_KEYWORD);
        let first = self.binary(left, equality, null);
        let zero = self.void_zero();
        let second = self.binary(right, equality, zero);
        self.binary(first, if invert { k::BAR_BAR_TOKEN } else { k::AMPERSAND_AMPERSAND_TOKEN }, second)
    }

    fn optional(&mut self, n: NodeId) -> NodeId {
        match self.kind(n) {
            k::CALL_EXPRESSION | k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION if self.is_optional_chain(n) => {
                self.optional_expression(n, false, false).0
            }
            k::CALL_EXPRESSION => {
                let callee = self.child(n, F::Expression);
                if self.kind(callee) == k::PARENTHESIZED_EXPRESSION && self.is_optional_chain(self.skip_parentheses(callee)) {
                    self.unsupported = true;
                }
                visit_each_child(self, n)
            }
            k::BINARY_EXPRESSION if self.kind(self.child(n, F::OperatorToken)) == k::QUESTION_QUESTION_TOKEN => {
                let (left, right) = (self.child(n, F::Left), self.child(n, F::Right));
                let mut left = self.one(left);
                let mut again = left;
                if !self.is_copiable(left) {
                    again = self.temporary(true);
                    left = self.assign(again, left);
                }
                let condition = self.not_null(left, again, false);
                let right = self.one(right);
                let node = self.conditional(condition, again, right);
                self.f.range_of(node, n);
                node
            }
            k::DELETE_EXPRESSION => {
                let expression = self.child(n, F::Expression);
                let inner = self.skip_parentheses(expression);
                if self.is_optional_chain(inner) {
                    let node = self.optional_expression(inner, false, true).0;
                    self.f.set_original(node, n);
                    return node;
                }
                visit_each_child(self, n)
            }
            _ => visit_each_child(self, n),
        }
    }

    /// The value of a chain's start, with what `this` is where it is then called.
    fn chain_left(&mut self, n: NodeId, capture: bool) -> (NodeId, NodeId) {
        match self.kind(n) {
            k::PARENTHESIZED_EXPRESSION => {
                let inner = self.child(n, F::Expression);
                let (value, this) = self.chain_left(inner, capture);
                (self.f.update(n, &[(F::Expression, value)]), this)
            }
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => {
                if self.is_optional_chain(n) {
                    return self.optional_expression(n, capture, false);
                }
                let object = self.child(n, F::Expression);
                let mut object = self.one(object);
                let mut this = 0;
                if capture {
                    if self.is_copiable(object) {
                        this = object;
                    } else {
                        this = self.temporary(true);
                        object = self.assign(this, object);
                    }
                }
                let new = if self.kind(n) == k::PROPERTY_ACCESS_EXPRESSION {
                    self.f.update(n, &[(F::Expression, object)])
                } else {
                    let argument = self.child(n, F::ArgumentExpression);
                    let argument = self.one(argument);
                    self.f.update(n, &[(F::Expression, object), (F::ArgumentExpression, argument)])
                };
                (new, this)
            }
            k::CALL_EXPRESSION if self.is_optional_chain(n) => self.optional_expression(n, capture, false),
            _ => (self.one(n), 0),
        }
    }

    /// `restoreOuterExpressions` for what was partially emitted around `outer`.
    fn restore_partial(&mut self, outer: NodeId, inner: NodeId) -> NodeId {
        if self.kind(outer) != k::PARTIALLY_EMITTED_EXPRESSION {
            return inner;
        }
        let within = self.child(outer, F::Expression);
        let inner = self.restore_partial(within, inner);
        self.f.update(outer, &[(F::Expression, inner)])
    }

    fn optional_expression(&mut self, n: NodeId, capture: bool, delete: bool) -> (NodeId, NodeId) {
        // The links from the one with `?.` outwards.
        let mut links = vec![n];
        let mut first = n;
        while self.child(first, F::QuestionDotToken) == 0 {
            let mut inner = self.child(first, F::Expression);
            while self.kind(inner) == k::PARTIALLY_EMITTED_EXPRESSION {
                inner = self.child(inner, F::Expression);
            }
            if !self.is_optional_chain(inner) {
                self.unsupported = true;
                return (n, 0);
            }
            first = inner;
            links.insert(0, first);
        }
        let mut expression = self.child(first, F::Expression);
        while self.kind(expression) == k::PARTIALLY_EMITTED_EXPRESSION {
            expression = self.child(expression, F::Expression);
        }
        let is_call = self.kind(links[0]) == k::CALL_EXPRESSION;
        let (left, left_this) = self.chain_left(expression, is_call);
        let left = self.restore_partial(self.child(first, F::Expression), left);
        let mut captured = left;
        let mut left_expression = left;
        if !self.is_copiable(captured) {
            captured = self.temporary(true);
            left_expression = self.assign(captured, left_expression);
        }
        let mut right = captured;
        let mut this = 0;
        for (i, &segment) in links.iter().enumerate() {
            match self.kind(segment) {
                kind @ (k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) => {
                    if i == links.len() - 1 && capture {
                        if self.is_copiable(right) {
                            this = right;
                        } else {
                            this = self.temporary(true);
                            right = self.assign(this, right);
                        }
                    }
                    right = if kind == k::PROPERTY_ACCESS_EXPRESSION {
                        let name = self.child(segment, F::Name);
                        self.f.make(kind, &[(F::Expression, right), (F::Name, name)])
                    } else {
                        let argument = self.child(segment, F::ArgumentExpression);
                        let argument = self.one(argument);
                        self.f.make(kind, &[(F::Expression, right), (F::ArgumentExpression, argument)])
                    };
                }
                _ => {
                    let mut arguments = Vec::new();
                    for argument in self.elements(segment, F::Arguments) {
                        arguments.push(self.one(argument));
                    }
                    if i == 0 && left_this != 0 {
                        let this_argument = if self.kind(left_this) == k::SUPER_KEYWORD {
                            self.f.token(k::THIS_KEYWORD)
                        } else if self.f.is_temporary(left_this) {
                            left_this
                        } else {
                            // A name of the source is passed on as a clone, which is not mapped.
                            let clone = self.f.clone_node(left_this);
                            if self.kind(clone) == k::IDENTIFIER {
                                self.f.reference_locations.insert(clone, left_this);
                            }
                            self.f.add_emit_flags(clone, ef::NO_COMMENTS);
                            clone
                        };
                        let name = self.identifier("call");
                        let callee = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, right), (F::Name, name)]);
                        arguments.insert(0, this_argument);
                        right = self.call(callee, arguments);
                    } else {
                        right = self.call(right, arguments);
                    }
                }
            }
            self.f.set_original(right, segment);
        }
        let condition = self.not_null(left_expression, captured, true);
        let target = if delete {
            let yes = self.f.token(k::TRUE_KEYWORD);
            let remove = self.f.make(k::DELETE_EXPRESSION, &[(F::Expression, right)]);
            self.conditional(condition, yes, remove)
        } else {
            let zero = self.void_zero();
            self.conditional(condition, zero, right)
        };
        self.f.range_of(target, n);
        (target, this)
    }

    // ---- class fields ------------------------------------------------------------------------

    fn is_field(&self, member: NodeId) -> bool {
        self.kind(member) == k::PROPERTY_DECLARATION
    }

    fn has_fields(&self, class: NodeId) -> bool {
        self.f.tree.elements(class, F::Members).iter().any(|&m| self.is_field(m))
    }

    /// `Object.defineProperty(object, "name", { … value })`, which is how a field is written
    /// with `useDefineForClassFields`.
    fn define_property(&mut self, object: NodeId, name: NodeId, value: NodeId) -> NodeId {
        let name = match self.kind(name) {
            k::IDENTIFIER => {
                let text = self.f.tree.text(name).to_vec();
                self.f.string(&text)
            }
            k::STRING_LITERAL | k::NUMERIC_LITERAL => name,
            _ => {
                self.unsupported = true;
                name
            }
        };
        let mut properties = Vec::new();
        for key in ["enumerable", "configurable", "writable", "value"] {
            let initializer = if key == "value" { value } else { self.f.token(k::TRUE_KEYWORD) };
            let key = self.identifier(key);
            properties.push(self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, key), (F::Initializer, initializer)]));
        }
        let properties = self.f.list(properties);
        let descriptor = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)]);
        self.f.tree.node_mut(descriptor).bits |= bits::MULTI_LINE;
        self.method_call("Object", "defineProperty", vec![object, name, descriptor])
    }

    /// The field a parameter property declares, defined to the parameter's value.
    fn parameter_statement(&mut self, field: NodeId, parameter: NodeId) -> NodeId {
        let name = self.child(field, F::Name);
        let text = self.f.tree.text(name).to_vec();
        let local = self.f.identifier(&text);
        let written = self.child(parameter, F::Name);
        let at = (self.f.tree.node(written).pos, self.f.tree.node(written).end);
        self.f.info(local).source_map_range = Some(at);
        self.f.add_emit_flags(local, ef::NO_COMMENTS);
        let this = self.f.token(k::THIS_KEYWORD);
        let call = self.define_property(this, name, local);
        let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, call)]);
        self.f.set_original(statement, parameter);
        let whole = (self.f.tree.node(parameter).pos, self.f.tree.node(parameter).end);
        self.f.info(statement).source_map_range = Some(whole);
        statement
    }

    /// `this.name = value;` or `C.name = value;`
    fn field_statement(&mut self, object: NodeId, field: NodeId, value: NodeId) -> NodeId {
        let name = self.child(field, F::Name);
        let define = self.options.use_define_for_class_fields;
        let target = match self.kind(name) {
            k::IDENTIFIER => self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)]),
            k::STRING_LITERAL | k::NUMERIC_LITERAL => {
                self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, object), (F::ArgumentExpression, name)])
            }
            _ => {
                self.unsupported = true;
                object
            }
        };
        self.f.add_emit_flags(target, ef::NO_COMMENTS | ef::NO_NESTED_SOURCE_MAPS);
        // The member is mapped to the field's name, the statement to the field past its modifiers.
        let at = (self.f.tree.node(name).pos, self.f.tree.node(name).end);
        self.f.info(target).source_map_range = Some(at);
        let past = self.f.tree.elements(field, F::Modifiers).last().map(|&m| self.f.tree.node(m).end);
        let whole = (past.unwrap_or(self.f.tree.node(field).pos), self.f.tree.node(field).end);
        let assignment = if define {
            let value = if value != 0 { value } else { self.void_zero() };
            self.define_property(object, name, value)
        } else {
            self.assign(target, value)
        };
        // After the class, not in a `static` block of it.
        if self.has_modifier(field, k::STATIC_KEYWORD) && self.kind(object) != k::THIS_KEYWORD {
            self.f.info(assignment).source_map_range = Some(at);
        }
        let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, assignment)]);
        self.f.range_of(statement, field);
        self.f.set_original(statement, field);
        self.f.info(statement).source_map_range = Some(whole);
        statement
    }

    /// Whether an initializer reads what moving it would change.
    fn reads_class(&self, value: NodeId, class_name: NodeId) -> bool {
        let name = if class_name != 0 { self.f.tree.text(class_name).to_vec() } else { Vec::new() };
        let mut stack = vec![value];
        while let Some(n) = stack.pop() {
            let kind = self.kind(n);
            if matches!(kind, k::THIS_KEYWORD | k::SUPER_KEYWORD) || kind == k::IDENTIFIER && !name.is_empty() && self.f.tree.text(n) == name.as_slice() {
                return true;
            }
            self.f.tree.for_each_child(n, &mut |c| {
                stack.push(c);
                false
            });
        }
        false
    }

    fn has_async_arrow(&self, n: NodeId) -> bool {
        self.kind(n) == k::ARROW_FUNCTION && self.has_modifier(n, k::ASYNC_KEYWORD)
            || self.f.tree.for_each_child(n, &mut |c| self.has_async_arrow(c))
    }

    fn class(&mut self, n: NodeId) -> Visited {
        if !self.has_fields(n) {
            return Visited::One(visit_each_child(self, n));
        }
        let class_name = self.child(n, F::Name);
        let members = self.elements(n, F::Members);
        let mut instance = Vec::new();
        let mut statics = Vec::new();
        // With `useDefineForClassFields`, a field without an initializer is defined too.
        let define = self.options.use_define_for_class_fields && self.options.target < 9;
        for &member in &members {
            if !self.is_field(member) {
                continue;
            }
            let (name, value) = (self.child(member, F::Name), self.child(member, F::Initializer));
            if self.has_modifier(member, k::ACCESSOR_KEYWORD)
                || !matches!(self.kind(name), k::IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL)
                || self.f.tree.elements(member, F::Modifiers).iter().any(|&m| self.kind(m) == k::DECORATOR)
            {
                self.unsupported = true;
            }
            let is_static = self.has_modifier(member, k::STATIC_KEYWORD);
            if value == 0 && (!define || is_static) {
                continue;
            }
            if self.has_modifier(member, k::STATIC_KEYWORD) {
                if self.options.target < 9 && (class_name == 0 || self.reads_class(value, class_name)) {
                    self.unsupported = true;
                }
                statics.push(member);
            } else {
                instance.push(member);
            }
        }
        // With `static` blocks, a static field stays where it is.
        let blocks = self.options.target >= 9;
        // The other members first, as they are visited.
        let mut kept = Vec::new();
        for &member in &members {
            if !self.is_field(member) {
                kept.push(self.one(member));
            } else if blocks && statics.contains(&member) {
                let value = self.child(member, F::Initializer);
                let value = self.one(value);
                let this = self.f.token(k::THIS_KEYWORD);
                let statement = self.field_statement(this, member, value);
                let statements = self.f.list(vec![statement]);
                let body = self.f.make(k::BLOCK, &[(F::Statements, statements)]);
                let block = self.f.make(k::CLASS_STATIC_BLOCK_DECLARATION, &[(F::Body, body)]);
                self.f.range_of(block, member);
                self.f.add_emit_flags(block, ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
                kept.push(block);
            }
        }
        if blocks {
            statics.clear();
        }
        if !instance.is_empty() {
            let mut assignments = Vec::new();
            for &field in &instance {
                let value = self.child(field, F::Initializer);
                let original = self.f.original(field);
                if define && self.kind(original) == k::PARAMETER {
                    let statement = self.parameter_statement(field, original);
                    self.f.info(statement).starts_on_new_line = Some(true);
                    assignments.push(statement);
                    continue;
                }
                self.hoisted.push(Vec::new());
                let was = std::mem::replace(&mut self.has_this, true);
                let value = self.one(value);
                self.has_this = was;
                if !self.hoisted.pop().unwrap_or_default().is_empty() {
                    self.unsupported = true;
                }
                let this = self.f.token(k::THIS_KEYWORD);
                let statement = self.field_statement(this, field, value);
                self.f.info(statement).starts_on_new_line = Some(true);
                assignments.push(statement);
            }
            self.add_to_constructor(n, &mut kept, assignments);
        }
        let list = self.f.tree.list(n, F::Members).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(kept, list.0, list.1);
        let mut changes = vec![(F::Members, slot)];
        let heritage = self.f.tree.slot(n, F::HeritageClauses);
        if heritage != 0 && heritage & LIST_BIT != 0 {
            let new = crate::factory::visit_list(self, heritage, |v, n| v.visit(n));
            if new != heritage {
                changes.push((F::HeritageClauses, new));
            }
        }
        let class = self.f.update(n, &changes);
        if statics.is_empty() {
            return Visited::One(class);
        }
        let mut out = vec![class];
        // An `async` arrow reads `this`, so TypeScript names the class for it: `_a = C;`.
        if statics.iter().any(|&f| self.has_async_arrow(self.child(f, F::Initializer))) {
            let alias = self.temporary(true);
            let value = self.f.identifier(&self.f.tree.text(class_name).to_vec());
            let assignment = self.assign(alias, value);
            out.push(self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, assignment)]));
        }
        for field in statics {
            let value = self.child(field, F::Initializer);
            let value = self.one(value);
            let object = self.f.identifier(&self.f.tree.text(class_name).to_vec());
            let statement = self.field_statement(object, field, value);
            out.push(statement);
        }
        Visited::Many(out)
    }

    fn add_to_constructor(&mut self, class: NodeId, members: &mut Vec<NodeId>, assignments: Vec<NodeId>) {
        let derived = self
            .f
            .tree
            .elements(class, F::HeritageClauses)
            .iter()
            .any(|&c| self.f.tree.node(c).aux as u16 == k::EXTENDS_KEYWORD);
        if let Some(at) = members.iter().position(|&m| self.kind(m) == k::CONSTRUCTOR && self.child(m, F::Body) != 0) {
            let constructor = members[at];
            let body = self.child(constructor, F::Body);
            let mut statements = self.elements(body, F::Statements);
            if self.options.use_define_for_class_fields && self.options.target < 9 {
                // The assignments of the parameter properties give way to their definitions.
                statements.retain(|&s| {
                    let original = self.f.original(s);
                    self.f.tree.kind(original) != k::PARAMETER
                });
            }
            let prologue = statements
                .iter()
                .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
                .count();
            let after_super = statements.iter().position(|&s| {
                self.kind(s) == k::EXPRESSION_STATEMENT && {
                    let e = self.skip_parentheses(self.child(s, F::Expression));
                    self.kind(e) == k::CALL_EXPRESSION && self.kind(self.child(e, F::Expression)) == k::SUPER_KEYWORD
                }
            });
            if derived && after_super.is_none() {
                self.unsupported = true;
            }
            let mut at_statement = after_super.map_or(prologue, |i| i + 1);
            // After the parameter properties.
            while at_statement < statements.len() {
                let original = self.f.original(statements[at_statement]);
                if self.kind(original) != k::PARAMETER {
                    break;
                }
                at_statement += 1;
            }
            statements.splice(at_statement..at_statement, assignments);
            let list = self.f.tree.list(body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
            let slot = self.f.list_at(statements, list.0, list.1);
            let new_body = self.f.update(body, &[(F::Statements, slot)]);
            self.f.tree.node_mut(new_body).bits |= bits::MULTI_LINE;
            members[at] = self.f.update(constructor, &[(F::Body, new_body)]);
            return;
        }
        let mut statements = Vec::new();
        if derived {
            let callee = self.f.token(k::SUPER_KEYWORD);
            let arguments = self.identifier("arguments");
            let spread = self.f.make(k::SPREAD_ELEMENT, &[(F::Expression, arguments)]);
            let call = self.call(callee, vec![spread]);
            statements.push(self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, call)]));
        }
        statements.extend(assignments);
        // The statements take the range of the class's members.
        let range = self.f.tree.list(class, F::Members).map_or((-1, -1), |l| (l.pos, l.end));
        let statements = self.f.list_at(statements, range.0, range.1);
        let body = self.f.make(k::BLOCK, &[(F::Statements, statements)]);
        self.f.tree.node_mut(body).bits |= bits::MULTI_LINE;
        let parameters = self.f.list(Vec::new());
        let constructor = self.f.make(k::CONSTRUCTOR, &[(F::Parameters, parameters), (F::Body, body)]);
        self.f.info(constructor).starts_on_new_line = Some(true);
        let at = (self.f.tree.node(class).pos, self.f.tree.node(class).end);
        self.f.info(constructor).source_map_range = Some(at);
        members.insert(0, constructor);
    }
}

const AWAITER: &str = r#"var __awaiter = (this && this.__awaiter) || function (thisArg, _arguments, P, generator) {
    function adopt(value) { return value instanceof P ? value : new P(function (resolve) { resolve(value); }); }
    return new (P || (P = Promise))(function (resolve, reject) {
        function fulfilled(value) { try { step(generator.next(value)); } catch (e) { reject(e); } }
        function rejected(value) { try { step(generator["throw"](value)); } catch (e) { reject(e); } }
        function step(result) { result.done ? resolve(result.value) : adopt(result.value).then(fulfilled, rejected); }
        step((generator = generator.apply(thisArg, _arguments || [])).next());
    });
};"#;
