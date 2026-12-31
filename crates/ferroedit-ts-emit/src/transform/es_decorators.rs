//! `transformESDecorators`: decorators as the standard has them, for targets that do not: a
//! class with any is made in a function, whose `static` blocks call what decorates it.

use ferroedit_ts_syntax::ast::{bits, flags, NodeId};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::helpers as h;
use super::Options;
use crate::factory::{visit_each_child, Factory, NameKind, Visited, Visitor};
use crate::node::{emit as ef, SYNTHESIZED};

const ESNEXT: u32 = 99;
const HELPER_PRIORITY: u8 = 2;
const UNORDERED: u8 = u8::MAX;

/// What is being visited, as `top` keeps it.
enum Frame {
    Class { info: Option<usize>, pending: Option<Vec<NodeId>> },
    Element { this: Option<usize>, superclass: Option<usize> },
    Name,
    Other { depth: u32, pending: Option<Vec<NodeId>> },
}

struct MemberInfo {
    member: NodeId,
    decorators: usize,
    initializers: Option<usize>,
    extra_initializers: Option<usize>,
    descriptor: Option<usize>,
}

#[derive(Default)]
struct ClassInfo {
    decorators: Option<usize>,
    descriptor: Option<usize>,
    extra_initializers: Option<usize>,
    this: Option<usize>,
    superclass: Option<usize>,
    metadata: usize,
    instance_method_extra: Option<usize>,
    static_method_extra: Option<usize>,
    has_static_initializers: bool,
    has_static_private_elements: bool,
    members: Vec<MemberInfo>,
    static_non_field: Vec<NodeId>,
    non_static_non_field: Vec<NodeId>,
    static_field: Vec<NodeId>,
    non_static_field: Vec<NodeId>,
    pending_static: Vec<NodeId>,
    pending_instance: Vec<NodeId>,
}

/// `getLocalName` of a class that may have no name of its own.
enum Reference {
    Text(Vec<u16>),
    Numbered(usize),
}

/// What `partialTransformClassElement` makes of a member.
struct Element {
    modifiers: u32,
    name: NodeId,
    initializers: Option<usize>,
    extra_initializers: Option<usize>,
    descriptor: Option<usize>,
    this: Option<usize>,
}

struct Decorators<'a> {
    f: &'a mut Factory,
    target: u32,
    stack: Vec<Frame>,
    infos: Vec<ClassInfo>,
    info: Option<usize>,
    this: Option<usize>,
    superclass: Option<usize>,
    pending: Option<Vec<NodeId>>,
    /// What each function or file being visited declares.
    hoisted: Vec<Vec<NodeId>>,
    unsupported: bool,
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Whether the file was transformed as far as it asks: `false` where a construct is not ported.
pub fn transform(f: &mut Factory, options: &Options) -> bool {
    let root = f.tree.root;
    if options.experimental_decorators
        || options.target >= ESNEXT && options.use_define_for_class_fields
        || f.tree.is_declaration_file
        || !holds_decorator(f, root)
    {
        return true;
    }
    let mut t = Decorators {
        f,
        target: options.target,
        stack: Vec::new(),
        infos: Vec::new(),
        info: None,
        this: None,
        superclass: None,
        pending: None,
        hoisted: vec![Vec::new()],
        unsupported: false,
    };
    let new = visit_each_child(&mut t, root);
    t.f.tree.root = new;
    let hoisted = t.hoisted.pop().unwrap_or_default();
    if !hoisted.is_empty() {
        let statements = t.elements(new, F::Statements);
        let statements = t.f.declare_variables(statements, hoisted);
        let list = t.list_range(new, F::Statements);
        let slot = t.f.list_at(statements, list.0, list.1);
        t.f.tree.root = t.f.update(new, &[(F::Statements, slot)]);
    }
    !t.unsupported
}

fn holds_decorator(f: &Factory, node: NodeId) -> bool {
    f.tree.kind(node) == k::DECORATOR || f.tree.for_each_child(node, &mut |child| holds_decorator(f, child))
}

impl Visitor for Decorators<'_> {
    fn factory(&mut self) -> &mut Factory {
        self.f
    }

    fn visit(&mut self, n: NodeId) -> Visited {
        match self.kind(n) {
            k::DECORATOR => Visited::Removed,
            k::CLASS_DECLARATION => self.class_declaration(n),
            k::CLASS_EXPRESSION => Visited::One(self.class_expression(n)),
            k::CONSTRUCTOR | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION => {
                self.enter_other();
                let new = self.function(n);
                self.exit_other();
                Visited::One(new)
            }
            k::ARROW_FUNCTION => Visited::One(self.function(n)),
            k::PARAMETER => Visited::One(self.parameter(n)),
            k::BINARY_EXPRESSION => Visited::One(self.binary(n, false)),
            k::PROPERTY_ASSIGNMENT | k::VARIABLE_DECLARATION | k::BINDING_ELEMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT | k::EXPORT_ASSIGNMENT => {
                let n = self.named_evaluation(n);
                Visited::One(visit_each_child(self, n))
            }
            k::THIS_KEYWORD => Visited::One(match self.this {
                Some(this) => self.id(this),
                None => n,
            }),
            k::FOR_STATEMENT => {
                let mut changes = Vec::new();
                for (field, discards) in [(F::Initializer, true), (F::Condition, false), (F::Incrementor, true), (F::Statement, false)] {
                    let value = self.child(n, field);
                    if value == 0 {
                        continue;
                    }
                    let new = if discards && self.kind(value) != k::VARIABLE_DECLARATION_LIST { self.discarded(value) } else { self.one(value) };
                    changes.push((field, new));
                }
                Visited::One(self.f.update(n, &changes))
            }
            k::EXPRESSION_STATEMENT => {
                let expression = self.child(n, F::Expression);
                let new = self.discarded(expression);
                Visited::One(self.f.update(n, &[(F::Expression, new)]))
            }
            k::CALL_EXPRESSION => Visited::One(self.call_expression(n)),
            k::TAGGED_TEMPLATE_EXPRESSION => Visited::One(self.tagged(n)),
            k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION => Visited::One(self.unary(n, false)),
            k::PROPERTY_ACCESS_EXPRESSION => Visited::One(self.property_access_expression(n)),
            k::ELEMENT_ACCESS_EXPRESSION => Visited::One(self.element_access_expression(n)),
            k::COMPUTED_PROPERTY_NAME => Visited::One(self.computed_property_name(n)),
            _ => Visited::One(visit_each_child(self, n)),
        }
    }
}

impl Decorators<'_> {
    // ---- small things ------------------------------------------------------------------------

    fn kind(&self, n: NodeId) -> u16 {
        self.f.tree.kind(n)
    }

    fn child(&self, n: NodeId, field: F) -> NodeId {
        self.f.tree.child(n, field)
    }

    fn elements(&self, n: NodeId, field: F) -> Vec<NodeId> {
        self.f.tree.elements(n, field).to_vec()
    }

    fn text(&self, n: NodeId) -> Vec<u16> {
        self.f.tree.text(n).to_vec()
    }

    fn list_range(&self, n: NodeId, field: F) -> (i32, i32) {
        self.f.tree.list(n, field).map_or((-1, -1), |l| (l.pos, l.end))
    }

    fn range(&self, n: NodeId) -> (u32, u32) {
        let node = self.f.tree.node(n);
        (node.pos, node.end)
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

    fn visit_nodes(&mut self, slot: u32) -> u32 {
        crate::factory::visit_list(self, slot, |t, n| t.visit(n))
    }

    fn skip_outer(&self, mut n: NodeId) -> NodeId {
        while matches!(self.kind(n), k::PARENTHESIZED_EXPRESSION | k::PARTIALLY_EMITTED_EXPRESSION) {
            n = self.child(n, F::Expression);
        }
        n
    }

    fn name(&mut self, base: &str, kind: NameKind) -> usize {
        self.f.named(base, kind)
    }

    fn id(&mut self, name: usize) -> NodeId {
        self.f.ordered_identifier(name)
    }

    fn ident(&mut self, text: &str) -> NodeId {
        self.f.identifier(&units(text))
    }

    fn string(&mut self, text: &str) -> NodeId {
        self.f.string(&units(text))
    }

    fn null(&mut self) -> NodeId {
        self.f.token(k::NULL_KEYWORD)
    }

    fn this_token(&mut self) -> NodeId {
        self.f.token(k::THIS_KEYWORD)
    }

    fn void_zero(&mut self) -> NodeId {
        let zero = self.f.number("0");
        self.f.make(k::VOID_EXPRESSION, &[(F::Expression, zero)])
    }

    fn binary_of(&mut self, left: NodeId, operator: u16, right: NodeId) -> NodeId {
        let operator = self.f.token(operator);
        self.f.make(k::BINARY_EXPRESSION, &[(F::Left, left), (F::OperatorToken, operator), (F::Right, right)])
    }

    fn assign(&mut self, left: NodeId, right: NodeId) -> NodeId {
        self.binary_of(left, k::EQUALS_TOKEN, right)
    }

    fn comma(&mut self, left: NodeId, right: NodeId) -> NodeId {
        self.binary_of(left, k::COMMA_TOKEN, right)
    }

    fn inline_expressions(&mut self, expressions: Vec<NodeId>) -> NodeId {
        let mut expressions = expressions.into_iter();
        let mut result = expressions.next().unwrap_or(0);
        for next in expressions {
            result = self.comma(result, next);
        }
        result
    }

    fn call(&mut self, callee: NodeId, arguments: Vec<NodeId>) -> NodeId {
        let arguments = self.f.list(arguments);
        self.f.make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)])
    }

    fn access(&mut self, expression: NodeId, name: NodeId) -> NodeId {
        self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, expression), (F::Name, name)])
    }

    fn access_named(&mut self, expression: NodeId, name: &str) -> NodeId {
        let name = self.ident(name);
        self.access(expression, name)
    }

    fn element(&mut self, expression: NodeId, argument: NodeId) -> NodeId {
        self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, expression), (F::ArgumentExpression, argument)])
    }

    fn method_call(&mut self, target: NodeId, name: &str, arguments: Vec<NodeId>) -> NodeId {
        let callee = self.access_named(target, name);
        self.call(callee, arguments)
    }

    fn reflect(&mut self, name: &str, arguments: Vec<NodeId>) -> NodeId {
        let reflect = self.ident("Reflect");
        self.method_call(reflect, name, arguments)
    }

    fn statement(&mut self, expression: NodeId) -> NodeId {
        self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, expression)])
    }

    fn return_of(&mut self, expression: NodeId) -> NodeId {
        self.f.make(k::RETURN_STATEMENT, &[(F::Expression, expression)])
    }

    fn block(&mut self, statements: Vec<NodeId>, multi_line: bool) -> NodeId {
        let statements = self.f.list(statements);
        let block = self.f.make(k::BLOCK, &[(F::Statements, statements)]);
        if multi_line {
            self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
        }
        block
    }

    fn object(&mut self, properties: Vec<NodeId>, multi_line: bool) -> NodeId {
        let properties = self.f.list(properties);
        let object = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)]);
        if multi_line {
            self.f.tree.node_mut(object).bits |= bits::MULTI_LINE;
        }
        object
    }

    fn property(&mut self, name: &str, value: NodeId) -> NodeId {
        let name = self.ident(name);
        self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, name), (F::Initializer, value)])
    }

    fn arrow(&mut self, parameters: Vec<NodeId>, body: NodeId) -> NodeId {
        let parameters = self.f.list(parameters);
        let arrow = self.f.token(k::EQUALS_GREATER_THAN_TOKEN);
        self.f.make(k::ARROW_FUNCTION, &[(F::Parameters, parameters), (F::EqualsGreaterThanToken, arrow), (F::Body, body)])
    }

    fn parameter_named(&mut self, name: &str) -> NodeId {
        let name = self.ident(name);
        self.f.make(k::PARAMETER, &[(F::Name, name)])
    }

    /// `let name = initializer;`
    fn declaration(&mut self, name: NodeId, initializer: NodeId, list_flags: u32) -> NodeId {
        let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name), (F::Initializer, initializer)]);
        let declarations = self.f.list(vec![declaration]);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        self.f.tree.node_mut(list).flags |= list_flags;
        list
    }

    fn variable(&mut self, name: NodeId, initializer: NodeId, list_flags: u32) -> NodeId {
        let list = self.declaration(name, initializer, list_flags);
        self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)])
    }

    fn let_of(&mut self, name: usize, initializer: NodeId) -> NodeId {
        let name = self.id(name);
        self.variable(name, initializer, flags::LET)
    }

    fn empty_array(&mut self) -> NodeId {
        let elements = self.f.list(Vec::new());
        self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, elements)])
    }

    fn helper_call(&mut self, name: &str, priority: u8, text: &'static str, arguments: Vec<NodeId>) -> NodeId {
        self.f.helper(priority, text);
        let callee = self.f.helper_name(name);
        self.call(callee, arguments)
    }

    fn run_initializers(&mut self, this: NodeId, initializers: usize, value: Option<NodeId>) -> NodeId {
        let initializers = self.id(initializers);
        let mut arguments = vec![this, initializers];
        arguments.extend(value);
        self.helper_call("__runInitializers", HELPER_PRIORITY, h::RUN_INITIALIZERS, arguments)
    }

    fn set_function_name(&mut self, function: NodeId, name: NodeId, prefix: Option<&str>) -> NodeId {
        let mut arguments = vec![function, name];
        if let Some(prefix) = prefix {
            arguments.push(self.string(prefix));
        }
        self.helper_call("__setFunctionName", UNORDERED, h::SET_FUNCTION_NAME, arguments)
    }

    fn prop_key(&mut self, expression: NodeId) -> NodeId {
        self.helper_call("__propKey", UNORDERED, h::PROP_KEY, vec![expression])
    }

    fn map_to(&mut self, n: NodeId, range: (u32, u32)) {
        self.f.info(n).source_map_range = Some(range);
    }

    fn comments_of(&mut self, n: NodeId, range: (u32, u32)) {
        self.f.info(n).comment_range = Some(range);
    }

    /// `moveRangePastDecorators`
    fn past_decorators(&self, n: NodeId) -> (u32, u32) {
        let (pos, end) = self.range(n);
        let last = self.f.tree.elements(n, F::Modifiers).iter().rev().find(|&&m| self.kind(m) == k::DECORATOR);
        match last.map(|&m| self.f.tree.node(m).end).filter(|&e| e != SYNTHESIZED) {
            Some(last) => (last, end),
            None => (pos, end),
        }
    }

    /// `moveRangePastModifiers`
    fn past_modifiers(&self, n: NodeId) -> (u32, u32) {
        let end = self.range(n).1;
        if matches!(self.kind(n), k::PROPERTY_DECLARATION | k::METHOD_DECLARATION) {
            return (self.range(self.child(n, F::Name)).0, end);
        }
        let last = self.f.tree.elements(n, F::Modifiers).last().map(|&m| self.f.tree.node(m).end);
        match last.filter(|&e| e != SYNTHESIZED) {
            Some(last) => (last, end),
            None => self.past_decorators(n),
        }
    }

    // ---- what is being visited ---------------------------------------------------------------

    fn update_state(&mut self) {
        self.info = None;
        self.this = None;
        self.superclass = None;
        let n = self.stack.len();
        let class_of = |stack: &[Frame], at: usize| match stack.get(at) {
            Some(Frame::Class { info, .. }) => *info,
            _ => None,
        };
        match self.stack.last() {
            Some(Frame::Class { info, .. }) => self.info = *info,
            Some(Frame::Element { this, superclass }) => {
                (self.this, self.superclass) = (*this, *superclass);
                self.info = class_of(&self.stack, n.wrapping_sub(2));
            }
            Some(Frame::Name) if n >= 4 => {
                if let Some(Frame::Element { this, superclass }) = self.stack.get(n - 4) {
                    (self.this, self.superclass) = (*this, *superclass);
                    self.info = class_of(&self.stack, n.wrapping_sub(5));
                }
            }
            _ => {}
        }
    }

    fn enter_class(&mut self, info: Option<usize>) {
        let pending = self.pending.take();
        self.stack.push(Frame::Class { info, pending });
        self.update_state();
    }

    fn exit_class(&mut self) {
        if let Some(Frame::Class { pending, .. }) = self.stack.pop() {
            self.pending = pending;
        }
        self.update_state();
    }

    fn enter_element(&mut self, node: NodeId) {
        let kind = self.kind(node);
        let is_static = kind == k::CLASS_STATIC_BLOCK_DECLARATION || kind == k::PROPERTY_DECLARATION && self.has_modifier(node, k::STATIC_KEYWORD);
        let info = match self.stack.last() {
            Some(Frame::Class { info, .. }) => *info,
            _ => None,
        };
        let (this, superclass) = match info.filter(|_| is_static) {
            Some(i) => (self.infos[i].this, self.infos[i].superclass),
            None => (None, None),
        };
        self.stack.push(Frame::Element { this, superclass });
        self.update_state();
    }

    fn exit(&mut self) {
        self.stack.pop();
        self.update_state();
    }

    fn enter_name(&mut self) {
        self.stack.push(Frame::Name);
        self.update_state();
    }

    fn enter_other(&mut self) {
        if let Some(Frame::Other { depth, .. }) = self.stack.last_mut() {
            *depth += 1;
            return;
        }
        let pending = self.pending.take();
        self.stack.push(Frame::Other { depth: 0, pending });
        self.update_state();
    }

    fn exit_other(&mut self) {
        match self.stack.last_mut() {
            Some(Frame::Other { depth, .. }) if *depth > 0 => *depth -= 1,
            _ => {
                if let Some(Frame::Other { pending, .. }) = self.stack.pop() {
                    self.pending = pending;
                }
                self.update_state();
            }
        }
    }

    fn hoist(&mut self, name: NodeId) {
        if let Some(scope) = self.hoisted.last_mut() {
            scope.push(name);
        }
    }

    fn temporary(&mut self) -> NodeId {
        let name = self.f.temporary();
        self.hoist(name);
        name
    }

    /// The temporary that keeps a computed name, which the functions inside do not reuse
    /// (`getGeneratedNameForNode`).
    fn computed_cache(&mut self) -> NodeId {
        let name = self.temporary();
        self.f.reserved.insert(name);
        name
    }

    /// A function, with what its parts declare written at the start of its body.
    fn function(&mut self, n: NodeId) -> NodeId {
        self.hoisted.push(Vec::new());
        let new = visit_each_child(self, n);
        let hoisted = self.hoisted.pop().unwrap_or_default();
        if hoisted.is_empty() {
            return new;
        }
        let mut body = self.child(new, F::Body);
        if self.kind(body) != k::BLOCK {
            body = self.f.return_block(body);
        }
        let statements = self.elements(body, F::Statements);
        let statements = self.f.declare_variables(statements, hoisted);
        let list = self.list_range(body, F::Statements);
        let slot = self.f.list_at(statements, list.0, list.1);
        let body = self.f.update(body, &[(F::Statements, slot)]);
        self.f.update(new, &[(F::Body, body)])
    }

    /// A `static` block, which declares what its statements ask for itself.
    fn function_like_block(&mut self, n: NodeId) -> NodeId {
        self.hoisted.push(Vec::new());
        let new = visit_each_child(self, n);
        let hoisted = self.hoisted.pop().unwrap_or_default();
        if hoisted.is_empty() {
            return new;
        }
        let body = self.child(new, F::Body);
        let statements = self.elements(body, F::Statements);
        let statements = self.f.declare_variables(statements, hoisted);
        let list = self.list_range(body, F::Statements);
        let slot = self.f.list_at(statements, list.0, list.1);
        let body = self.f.update(body, &[(F::Statements, slot)]);
        self.f.update(new, &[(F::Body, body)])
    }

    // ---- what a class holds ------------------------------------------------------------------

    fn is_decorated(&self, n: NodeId) -> bool {
        self.has_modifier(n, k::DECORATOR)
    }

    fn member_is_decorated(&self, member: NodeId) -> bool {
        match self.kind(member) {
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => self.child(member, F::Body) != 0 && self.is_decorated(member),
            k::PROPERTY_DECLARATION => {
                !self.has_modifier(member, k::ABSTRACT_KEYWORD) && !self.has_modifier(member, k::DECLARE_KEYWORD) && self.is_decorated(member)
            }
            _ => false,
        }
    }

    fn is_decorated_class(&self, class: NodeId) -> bool {
        matches!(self.kind(class), k::CLASS_DECLARATION | k::CLASS_EXPRESSION)
            && (self.is_decorated(class) || self.f.tree.elements(class, F::Members).iter().any(|&m| self.member_is_decorated(m)))
    }

    fn is_private(&self, member: NodeId) -> bool {
        let name = self.child(member, F::Name);
        name != 0 && self.kind(name) == k::PRIVATE_IDENTIFIER
    }

    fn is_auto_accessor(&self, member: NodeId) -> bool {
        self.kind(member) == k::PROPERTY_DECLARATION && self.has_modifier(member, k::ACCESSOR_KEYWORD)
    }

    fn constructor(&self, class: NodeId) -> NodeId {
        self.f
            .tree
            .elements(class, F::Members)
            .iter()
            .copied()
            .find(|&m| self.kind(m) == k::CONSTRUCTOR && self.child(m, F::Body) != 0)
            .unwrap_or(0)
    }

    fn extends(&self, class: NodeId) -> Option<(NodeId, NodeId)> {
        let clause = self.f.tree.elements(class, F::HeritageClauses).iter().copied().find(|&c| self.f.tree.node(c).aux as u16 == k::EXTENDS_KEYWORD)?;
        let base = self.f.tree.elements(clause, F::Types).first().copied()?;
        Some((clause, base))
    }

    // ---- names taken from where a class is written -------------------------------------------

    fn is_anonymous_decorated_class(&self, value: NodeId) -> bool {
        self.kind(value) == k::CLASS_EXPRESSION && self.child(value, F::Name) == 0 && self.is_decorated_class(value)
    }

    /// `isNamedEvaluation`: the field holding a class that is named by what `n` writes it to.
    fn evaluation_field(&self, n: NodeId) -> Option<F> {
        let field = match self.kind(n) {
            k::PROPERTY_ASSIGNMENT => {
                let name = self.child(n, F::Name);
                if matches!(self.kind(name), k::IDENTIFIER | k::STRING_LITERAL) && self.f.id_text(name) == units("__proto__") {
                    return None;
                }
                F::Initializer
            }
            k::SHORTHAND_PROPERTY_ASSIGNMENT => F::ObjectAssignmentInitializer,
            k::VARIABLE_DECLARATION => {
                if self.kind(self.child(n, F::Name)) != k::IDENTIFIER {
                    return None;
                }
                F::Initializer
            }
            k::PARAMETER | k::BINDING_ELEMENT => {
                if self.kind(self.child(n, F::Name)) != k::IDENTIFIER || self.child(n, F::DotDotDotToken) != 0 {
                    return None;
                }
                F::Initializer
            }
            k::PROPERTY_DECLARATION => F::Initializer,
            k::BINARY_EXPRESSION => {
                let operator = self.kind(self.child(n, F::OperatorToken));
                let named = matches!(
                    operator,
                    k::EQUALS_TOKEN | k::AMPERSAND_AMPERSAND_EQUALS_TOKEN | k::BAR_BAR_EQUALS_TOKEN | k::QUESTION_QUESTION_EQUALS_TOKEN
                );
                if !named || self.kind(self.child(n, F::Left)) != k::IDENTIFIER {
                    return None;
                }
                F::Right
            }
            k::EXPORT_ASSIGNMENT => F::Expression,
            _ => return None,
        };
        let value = self.child(n, field);
        (value != 0 && self.is_anonymous_decorated_class(self.skip_outer(value))).then_some(field)
    }

    /// `transformNamedEvaluation`: the class that `n` names is given the name.
    fn named_evaluation(&mut self, n: NodeId) -> NodeId {
        let Some(field) = self.evaluation_field(n) else { return n };
        let value = self.child(n, field);
        let inner = self.skip_outer(value);
        let ignore_empty = !self.is_decorated(inner);
        let mut updated = n;
        let assigned = match self.kind(n) {
            k::EXPORT_ASSIGNMENT => {
                let equals = self.f.tree.node(n).bits & bits::EXPORT_EQUALS != 0;
                self.string(if equals { "" } else { "default" })
            }
            k::PROPERTY_ASSIGNMENT | k::PROPERTY_DECLARATION => {
                let name = self.child(n, F::Name);
                match self.kind(name) {
                    k::IDENTIFIER | k::PRIVATE_IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL => {
                        let text = self.f.id_text(name);
                        self.f.string(&text)
                    }
                    _ => {
                        let expression = self.child(name, F::Expression);
                        if matches!(self.kind(expression), k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL) {
                            let text = self.text(expression);
                            self.f.string(&text)
                        } else {
                            let cache = self.computed_cache();
                            let key = self.prop_key(expression);
                            let assignment = self.assign(cache, key);
                            let name = self.f.update(name, &[(F::Expression, assignment)]);
                            updated = self.f.update(n, &[(F::Name, name)]);
                            cache
                        }
                    }
                }
            }
            _ => {
                let name = self.child(n, if field == F::Right { F::Left } else { F::Name });
                // An anonymous default class keeps the name it was exported by.
                let original = self.f.original(inner);
                let anonymous_default = self.kind(original) == k::CLASS_DECLARATION
                    && self.child(original, F::Name) == 0
                    && self.has_modifier(original, k::DEFAULT_KEYWORD);
                let text = if anonymous_default { units("default") } else { self.f.id_text(name) };
                self.f.string(&text)
            }
        };
        if ignore_empty && self.kind(assigned) == k::STRING_LITERAL && self.f.tree.text(assigned).is_empty() {
            return updated;
        }
        let class = self.inject_named_evaluation(inner, assigned);
        let value = self.restore_outer(value, class);
        self.f.update(updated, &[(field, value)])
    }

    fn restore_outer(&mut self, outer: NodeId, inner: NodeId) -> NodeId {
        if !matches!(self.kind(outer), k::PARENTHESIZED_EXPRESSION | k::PARTIALLY_EMITTED_EXPRESSION) {
            return inner;
        }
        let child = self.child(outer, F::Expression);
        let restored = self.restore_outer(child, inner);
        self.f.update(outer, &[(F::Expression, restored)])
    }

    fn is_named_evaluation_block(&self, member: NodeId) -> bool {
        self.kind(member) == k::CLASS_STATIC_BLOCK_DECLARATION && self.f.nodes.get(&member).is_some_and(|e| e.assigned_name != 0)
    }

    fn is_class_this_block(&self, member: NodeId) -> bool {
        self.kind(member) == k::CLASS_STATIC_BLOCK_DECLARATION && self.f.nodes.get(&member).is_some_and(|e| e.class_this != 0)
    }

    /// `static { __setFunctionName(this, name); }`, ahead of everything but what reads the
    /// class into `_classThis`.
    fn inject_named_evaluation(&mut self, class: NodeId, assigned: NodeId) -> NodeId {
        let members = self.elements(class, F::Members);
        if members.iter().any(|&m| self.is_named_evaluation_block(m)) {
            return class;
        }
        let this = self.this_token();
        let call = self.set_function_name(this, assigned, None);
        let statement = self.statement(call);
        let name = self.child(class, F::Name);
        if name != 0 {
            let range = self.range(name);
            self.map_to(statement, range);
        }
        let body = self.block(vec![statement], false);
        let block = self.f.make(k::CLASS_STATIC_BLOCK_DECLARATION, &[(F::Body, body)]);
        self.f.info(block).assigned_name = assigned;
        let at = members.iter().position(|&m| self.is_class_this_block(m)).map_or(0, |i| i + 1);
        let mut new = members;
        new.insert(at, block);
        let list = self.list_range(class, F::Members);
        let slot = self.f.list_at(new, list.0, list.1);
        let updated = self.f.update(class, &[(F::Members, slot)]);
        self.f.info(updated).assigned_name = assigned;
        updated
    }

    /// `static { _classThis = this; }`, ahead of the members.
    fn inject_class_this(&mut self, class: NodeId, class_this: usize) -> NodeId {
        let this_name = self.id(class_this);
        let this = self.this_token();
        let assignment = self.assign(this_name, this);
        let statement = self.statement(assignment);
        let name = self.child(class, F::Name);
        if name != 0 {
            let range = self.range(name);
            self.map_to(statement, range);
        }
        let body = self.block(vec![statement], false);
        let block = self.f.make(k::CLASS_STATIC_BLOCK_DECLARATION, &[(F::Body, body)]);
        self.f.info(block).class_this = this_name;
        let mut members = vec![block];
        members.extend(self.elements(class, F::Members));
        let list = self.list_range(class, F::Members);
        let slot = self.f.list_at(members, list.0, list.1);
        let updated = self.f.update(class, &[(F::Members, slot)]);
        self.f.info(updated).class_this = this_name;
        updated
    }

    // ---- the class ---------------------------------------------------------------------------

    fn create_info(&mut self, class: NodeId) -> usize {
        let mut info = ClassInfo { metadata: self.name("_metadata", NameKind::OfTheFile), ..ClassInfo::default() };
        let members = self.elements(class, F::Members);
        if self.is_decorated(class) {
            let unique = members
                .iter()
                .any(|&m| (self.is_private(m) || self.is_auto_accessor(m)) && self.has_modifier(m, k::STATIC_KEYWORD));
            info.this = Some(self.name("_classThis", if unique { NameKind::OfTheScope } else { NameKind::OfTheFile }));
        }
        for &member in &members {
            let kind = self.kind(member);
            let is_static = self.has_modifier(member, k::STATIC_KEYWORD);
            if matches!(kind, k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR) && self.member_is_decorated(member) {
                let existing = if is_static { info.static_method_extra } else { info.instance_method_extra };
                if existing.is_none() {
                    let base = if is_static { "_staticExtraInitializers" } else { "_instanceExtraInitializers" };
                    let name = self.name(base, NameKind::OfTheFile);
                    let this = match info.this.filter(|_| is_static) {
                        Some(this) => self.id(this),
                        None => self.this_token(),
                    };
                    let initializer = self.run_initializers(this, name, None);
                    let written = self.child(class, F::Name);
                    let range = if written != 0 { self.range(written) } else { self.past_decorators(class) };
                    self.map_to(initializer, range);
                    if is_static {
                        info.static_method_extra = Some(name);
                        info.pending_static.push(initializer);
                    } else {
                        info.instance_method_extra = Some(name);
                        info.pending_instance.push(initializer);
                    }
                }
            }
            if kind == k::CLASS_STATIC_BLOCK_DECLARATION {
                if !self.is_named_evaluation_block(member) {
                    info.has_static_initializers = true;
                }
            } else if kind == k::PROPERTY_DECLARATION && is_static {
                info.has_static_initializers |= self.child(member, F::Initializer) != 0 || self.is_decorated(member);
            }
            if (self.is_private(member) || self.is_auto_accessor(member)) && is_static {
                info.has_static_private_elements = true;
            }
        }
        self.infos.push(info);
        self.infos.len() - 1
    }

    /// The function that makes a decorated class, called where it stands.
    fn class_like(&mut self, class: NodeId) -> NodeId {
        let original_class = class;
        let mut class = class;
        self.hoisted.push(Vec::new());
        let named = self.child(class, F::Name) != 0 || self.elements(class, F::Members).iter().any(|&m| self.is_named_evaluation_block(m));
        if !named && self.is_decorated(class) {
            let empty = self.string("");
            class = self.inject_named_evaluation(class, empty);
        }
        let written = self.child(class, F::Name);
        let index = self.create_info(class);
        let mut definition = Vec::new();
        let decorators = self.elements(class, F::Modifiers).into_iter().filter(|&m| self.kind(m) == k::DECORATOR).collect::<Vec<_>>();
        let class_decorators: Vec<NodeId> = decorators.into_iter().map(|d| self.decorator(d)).collect();
        let decorated = !class_decorators.is_empty();
        // What the statements around the class name it by, where it is decorated itself.
        let reference = if !decorated {
            Reference::Text(Vec::new())
        } else if written != 0 {
            Reference::Text(self.text(written))
        } else if self.has_modifier(class, k::DEFAULT_KEYWORD) {
            Reference::Text(self.f.default_name(class))
        } else {
            Reference::Numbered(self.name("class", NameKind::Numbered))
        };
        if decorated {
            let names = self.name("_classDecorators", NameKind::OfTheFile);
            let descriptor = self.name("_classDescriptor", NameKind::OfTheFile);
            let extra = self.name("_classExtraInitializers", NameKind::OfTheFile);
            self.infos[index].decorators = Some(names);
            self.infos[index].descriptor = Some(descriptor);
            self.infos[index].extra_initializers = Some(extra);
            let elements = self.f.list(class_decorators);
            let array = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, elements)]);
            definition.push(self.let_of(names, array));
            definition.push(self.let_of(descriptor, 0));
            let empty = self.empty_array();
            definition.push(self.let_of(extra, empty));
            if let Some(this) = self.infos[index].this {
                definition.push(self.let_of(this, 0));
            }
        }
        let mut heritage = self.f.tree.slot(class, F::HeritageClauses);
        if let Some((clause, base)) = self.extends(class) {
            let expression = self.child(base, F::Expression);
            let expression = self.one(expression);
            let name = self.name("_classSuper", NameKind::OfTheFile);
            self.infos[index].superclass = Some(name);
            let unwrapped = self.skip_outer(expression);
            let anonymous = matches!(self.kind(unwrapped), k::CLASS_EXPRESSION | k::FUNCTION_EXPRESSION) && self.child(unwrapped, F::Name) == 0
                || self.kind(unwrapped) == k::ARROW_FUNCTION;
            let safe = if anonymous {
                let zero = self.f.number("0");
                self.comma(zero, expression)
            } else {
                expression
            };
            definition.push(self.let_of(name, safe));
            let reference = self.id(name);
            let base = self.f.update(base, &[(F::Expression, reference), (F::TypeArguments, 0)]);
            let list = self.list_range(clause, F::Types);
            let types = self.f.list_at(vec![base], list.0, list.1);
            let clause = self.f.update(clause, &[(F::Types, types)]);
            heritage = self.f.list(vec![clause]);
        } else if heritage != 0 {
            heritage = self.visit_nodes(heritage);
        }
        self.enter_class(Some(index));
        let metadata = self.metadata(index);
        let mut leading = vec![metadata];
        let trailing_members = self.elements(class, F::Members);
        let mut members: Vec<NodeId> = Vec::with_capacity(trailing_members.len());
        let mut slots: Vec<Vec<NodeId>> = vec![Vec::new(); trailing_members.len()];
        for constructors in [false, true] {
            for (i, &member) in trailing_members.iter().enumerate() {
                if (self.kind(member) == k::CONSTRUCTOR) != constructors {
                    continue;
                }
                match self.class_element(member) {
                    Visited::One(new) => slots[i].push(new),
                    Visited::Many(new) => slots[i].extend(new),
                    Visited::Removed => {}
                }
            }
        }
        members.extend(slots.into_iter().flatten());
        if let Some(pending) = self.pending.take() {
            let mut outer_this = None;
            for expression in pending {
                let expression = self.replace_this(expression, &mut outer_this);
                leading.push(self.statement(expression));
            }
            if let Some(name) = outer_this {
                let this = self.this_token();
                let statement = self.let_of(name, this);
                definition.insert(0, statement);
            }
        }
        self.exit_class();
        let mut synthetic_constructor = None;
        if !self.infos[index].pending_instance.is_empty() && self.constructor(class) == 0 {
            if let Some(initializers) = self.prepare_constructor(index) {
                let derived = self.extends(original_class).is_some_and(|(_, base)| {
                    let expression = self.skip_outer(self.child(base, F::Expression));
                    self.kind(expression) != k::NULL_KEYWORD
                });
                let mut statements = Vec::new();
                if derived {
                    let arguments = self.ident("arguments");
                    let spread = self.f.make(k::SPREAD_ELEMENT, &[(F::Expression, arguments)]);
                    let callee = self.f.token(k::SUPER_KEYWORD);
                    let call = self.call(callee, vec![spread]);
                    statements.push(self.statement(call));
                }
                statements.extend(initializers);
                let body = self.block(statements, true);
                let parameters = self.f.list(Vec::new());
                synthetic_constructor = Some(self.f.make(k::CONSTRUCTOR, &[(F::Parameters, parameters), (F::Body, body)]));
            }
        }
        for name in [self.infos[index].static_method_extra, self.infos[index].instance_method_extra].into_iter().flatten() {
            let empty = self.empty_array();
            definition.push(self.let_of(name, empty));
        }
        let members_info = std::mem::take(&mut self.infos[index].members);
        for is_static in [true, false] {
            for member in &members_info {
                if self.has_modifier(member.member, k::STATIC_KEYWORD) != is_static {
                    continue;
                }
                definition.push(self.let_of(member.decorators, 0));
                for name in [member.initializers, member.extra_initializers].into_iter().flatten() {
                    let empty = self.empty_array();
                    definition.push(self.let_of(name, empty));
                }
                if let Some(name) = member.descriptor {
                    definition.push(self.let_of(name, 0));
                }
            }
        }
        let info = &mut self.infos[index];
        leading.append(&mut info.static_non_field);
        leading.append(&mut info.non_static_non_field);
        leading.append(&mut info.static_field);
        leading.append(&mut info.non_static_field);
        let (this, descriptor, names, extra, metadata) = (info.this, info.descriptor, info.decorators, info.extra_initializers, info.metadata);
        if let (Some(descriptor), Some(names), Some(extra), Some(this)) = (descriptor, names, extra, this) {
            let value = self.id(this);
            let value = self.property("value", value);
            let object = self.object(vec![value], false);
            let descriptor_name = self.id(descriptor);
            let assignment = self.assign(descriptor_name, object);
            let target = self.id(this);
            let name = self.access_named(target, "name");
            let kind = self.string("class");
            let kind = self.property("kind", kind);
            let name = self.property("name", name);
            let reference_metadata = self.id(metadata);
            let reference_metadata = self.property("metadata", reference_metadata);
            let context = self.object(vec![kind, name, reference_metadata], false);
            let null = self.null();
            let null_again = self.null();
            let names = self.id(names);
            let extra = self.id(extra);
            let call = self.helper_call("__esDecorate", HELPER_PRIORITY, h::ES_DECORATE, vec![null, assignment, names, context, null_again, extra]);
            let statement = self.statement(call);
            let range = self.past_decorators(original_class);
            self.map_to(statement, range);
            leading.push(statement);
            let descriptor_name = self.id(descriptor);
            let value = self.access_named(descriptor_name, "value");
            let this = self.id(this);
            let assignment = self.assign(this, value);
            let reference_name = self.reference(&reference);
            let assignment = self.assign(reference_name, assignment);
            leading.push(self.statement(assignment));
        }
        leading.push(self.symbol_metadata(this, metadata));
        let mut trailing = Vec::new();
        for initializer in std::mem::take(&mut self.infos[index].pending_static) {
            trailing.push(self.initializer_statement(initializer));
        }
        if let Some(extra) = self.infos[index].extra_initializers {
            let target = self.renamed_this(this);
            let call = self.run_initializers(target, extra, None);
            let statement = self.statement(call);
            let written = self.child(original_class, F::Name);
            let range = if written != 0 { self.range(written) } else { self.past_decorators(original_class) };
            self.map_to(statement, range);
            trailing.push(statement);
        }
        if !self.infos[index].has_static_initializers {
            leading.append(&mut trailing);
        }
        let body = self.block(leading, true);
        let leading_block = self.f.make(k::CLASS_STATIC_BLOCK_DECLARATION, &[(F::Body, body)]);
        let after = members.iter().position(|&m| self.is_named_evaluation_block(m)).map_or(0, |i| i + 1);
        members.insert(after, leading_block);
        members.extend(synthetic_constructor);
        if !trailing.is_empty() {
            let body = self.block(trailing, true);
            members.push(self.f.make(k::CLASS_STATIC_BLOCK_DECLARATION, &[(F::Body, body)]));
        }
        let list = self.list_range(class, F::Members);
        let members = self.f.list_at(members, list.0, list.1);
        let hoisted = self.hoisted.pop().unwrap_or_default();
        let expression = if decorated {
            let mut expression = self.f.make(k::CLASS_EXPRESSION, &[(F::HeritageClauses, heritage), (F::Members, members)]);
            if let Some(assigned) = self.f.nodes.get(&class).map(|e| e.assigned_name).filter(|&a| a != 0) {
                self.f.info(expression).assigned_name = assigned;
            }
            if let Some(this) = this {
                expression = self.inject_class_this(expression, this);
            }
            // The private static members of such a class are written another way even where
            // the target has them, which leaves the class to be given its name in a block.
            let private_statics = self.infos[index].has_static_private_elements;
            if private_statics && self.target >= 9 && written != 0 {
                let text = self.text(written);
                let name = self.f.string(&text);
                expression = self.inject_named_evaluation(expression, name);
            }
            self.f.set_original(expression, original_class);
            if private_statics {
                self.f.info(expression).private_statics = true;
            }
            let name = self.reference(&reference);
            definition.push(self.variable(name, expression, 0));
            let name = self.reference(&reference);
            let result = match this {
                Some(this) => {
                    let this = self.id(this);
                    self.assign(name, this)
                }
                None => name,
            };
            definition.push(self.return_of(result));
            expression
        } else {
            let expression = self.f.make(k::CLASS_EXPRESSION, &[(F::Name, written), (F::HeritageClauses, heritage), (F::Members, members)]);
            if let Some(assigned) = self.f.nodes.get(&class).map(|e| e.assigned_name).filter(|&a| a != 0) {
                self.f.info(expression).assigned_name = assigned;
            }
            self.f.set_original(expression, original_class);
            definition.push(self.return_of(expression));
            expression
        };
        let _ = expression;
        if !hoisted.is_empty() {
            definition = self.f.declare_variables(definition, hoisted);
        }
        let body = self.block(definition, true);
        let function = self.arrow(Vec::new(), body);
        self.call(function, Vec::new())
    }

    fn reference(&mut self, reference: &Reference) -> NodeId {
        match reference {
            Reference::Text(text) => self.f.identifier(text),
            Reference::Numbered(name) => self.id(*name),
        }
    }

    fn renamed_this(&mut self, this: Option<usize>) -> NodeId {
        match this {
            Some(this) => self.id(this),
            None => self.this_token(),
        }
    }

    fn initializer_statement(&mut self, initializer: NodeId) -> NodeId {
        let statement = self.statement(initializer);
        let range = self.f.nodes.get(&initializer).and_then(|e| e.source_map_range);
        if let Some(range) = range {
            self.map_to(statement, range);
        }
        statement
    }

    fn replace_this(&mut self, n: NodeId, outer: &mut Option<usize>) -> NodeId {
        struct Outer<'a> {
            f: &'a mut Factory,
            name: &'a mut Option<usize>,
        }
        impl Visitor for Outer<'_> {
            fn factory(&mut self) -> &mut Factory {
                self.f
            }
            fn visit(&mut self, n: NodeId) -> Visited {
                if self.f.tree.kind(n) == k::THIS_KEYWORD {
                    let name = *self.name.get_or_insert_with(|| self.f.named("_outerThis", NameKind::OfTheScope));
                    return Visited::One(self.f.ordered_identifier(name));
                }
                Visited::One(visit_each_child(self, n))
            }
        }
        let mut visitor = Outer { f: self.f, name: outer };
        match visitor.visit(n) {
            Visited::One(new) => new,
            _ => n,
        }
    }

    /// `const _metadata = typeof Symbol === "function" && Symbol.metadata ? ... : void 0;`
    fn metadata(&mut self, index: usize) -> NodeId {
        let (name, superclass) = (self.infos[index].metadata, self.infos[index].superclass);
        let symbol = self.ident("Symbol");
        let kind = self.f.make(k::TYPE_OF_EXPRESSION, &[(F::Expression, symbol)]);
        let function = self.string("function");
        let check = self.binary_of(kind, k::EQUALS_EQUALS_EQUALS_TOKEN, function);
        let symbol = self.ident("Symbol");
        let has = self.access_named(symbol, "metadata");
        let condition = self.binary_of(check, k::AMPERSAND_AMPERSAND_TOKEN, has);
        let object = self.ident("Object");
        let parent = match superclass {
            Some(superclass) => {
                let superclass = self.id(superclass);
                let symbol = self.ident("Symbol");
                let key = self.access_named(symbol, "metadata");
                let read = self.element(superclass, key);
                let null = self.null();
                self.binary_of(read, k::QUESTION_QUESTION_TOKEN, null)
            }
            None => self.null(),
        };
        let create = self.method_call(object, "create", vec![parent]);
        let question = self.f.token(k::QUESTION_TOKEN);
        let colon = self.f.token(k::COLON_TOKEN);
        let nothing = self.void_zero();
        let value = self.f.make(
            k::CONDITIONAL_EXPRESSION,
            &[(F::Condition, condition), (F::QuestionToken, question), (F::WhenTrue, create), (F::ColonToken, colon), (F::WhenFalse, nothing)],
        );
        let name = self.id(name);
        self.variable(name, value, flags::CONST)
    }

    /// `if (_metadata) Object.defineProperty(target, Symbol.metadata, { ... });`
    fn symbol_metadata(&mut self, this: Option<usize>, metadata: usize) -> NodeId {
        let target = self.renamed_this(this);
        let symbol = self.ident("Symbol");
        let key = self.access_named(symbol, "metadata");
        let mut properties = Vec::new();
        for name in ["enumerable", "configurable", "writable"] {
            let value = self.f.token(k::TRUE_KEYWORD);
            properties.push(self.property(name, value));
        }
        let value = self.id(metadata);
        properties.push(self.property("value", value));
        let descriptor = self.object(properties, false);
        let object = self.ident("Object");
        let call = self.method_call(object, "defineProperty", vec![target, key, descriptor]);
        let then = self.statement(call);
        let condition = self.id(metadata);
        let statement = self.f.make(k::IF_STATEMENT, &[(F::Expression, condition), (F::ThenStatement, then)]);
        self.f.add_emit_flags(statement, ef::SINGLE_LINE);
        statement
    }

    fn class_declaration(&mut self, n: NodeId) -> Visited {
        if !self.is_decorated_class(n) {
            return Visited::One(self.plain_class(n));
        }
        let mut class = n;
        let name = self.child(n, F::Name);
        let export = self.has_modifier(n, k::EXPORT_KEYWORD);
        let default = self.has_modifier(n, k::DEFAULT_KEYWORD);
        if name == 0 {
            let assigned = self.string("default");
            class = self.inject_named_evaluation(class, assigned);
        }
        let whole = self.range(n);
        let past = self.past_decorators(n);
        let iife = self.class_like(class);
        let mut statements = Vec::new();
        if export && default {
            if name != 0 {
                let declared = self.local_name(name, false);
                let statement = self.variable(declared, iife, flags::LET);
                self.f.set_original(statement, n);
                statements.push(statement);
                let text = self.text(name);
                let reference = self.f.identifier(&text);
                statements.push(self.export_default(reference, n, whole, past));
            } else {
                statements.push(self.export_default(iife, n, whole, past));
            }
        } else {
            let text = if name != 0 { self.text(name) } else { self.f.default_name(n) };
            let declared = if name != 0 { self.local_name(name, true) } else { self.f.identifier(&text) };
            let list = self.declaration(declared, iife, flags::LET);
            let kept: Vec<NodeId> =
                self.elements(n, F::Modifiers).into_iter().filter(|&m| !matches!(self.kind(m), k::DECORATOR | k::EXPORT_KEYWORD | k::DEFAULT_KEYWORD)).collect();
            let kept = if kept.is_empty() { 0 } else { self.f.list(kept) };
            let statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::Modifiers, kept), (F::DeclarationList, list)]);
            self.f.set_original(statement, n);
            self.comments_of(statement, whole);
            statements.push(statement);
            if export {
                let reference = if name != 0 { declared } else { self.f.identifier(&text) };
                let specifier = self.f.make(k::EXPORT_SPECIFIER, &[(F::Name, reference)]);
                let elements = self.f.list(vec![specifier]);
                let exports = self.f.make(k::NAMED_EXPORTS, &[(F::Elements, elements)]);
                let declaration = self.f.make(k::EXPORT_DECLARATION, &[(F::ExportClause, exports)]);
                self.f.set_original(declaration, n);
                self.f.reference_locations.insert(reference, n);
                statements.push(declaration);
            }
        }
        Visited::Many(statements)
    }

    /// `getLocalName`: the name where it is written, mapped to it or not.
    fn local_name(&mut self, name: NodeId, mapped: bool) -> NodeId {
        let text = self.text(name);
        let new = self.f.identifier(&text);
        self.f.range_of(new, name);
        let mut flags = ef::NO_COMMENTS;
        if !mapped {
            flags |= ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP;
        }
        self.f.add_emit_flags(new, flags);
        new
    }

    fn export_default(&mut self, value: NodeId, class: NodeId, comments: (u32, u32), mapped: (u32, u32)) -> NodeId {
        let statement = self.f.make(k::EXPORT_ASSIGNMENT, &[(F::Expression, value)]);
        self.f.set_original(statement, class);
        self.comments_of(statement, comments);
        self.map_to(statement, mapped);
        statement
    }

    fn class_expression(&mut self, n: NodeId) -> NodeId {
        if !self.is_decorated_class(n) {
            return self.plain_class(n);
        }
        let iife = self.class_like(n);
        self.f.set_original(iife, n);
        iife
    }

    /// A class with nothing decorated, whose members may hold classes that have.
    fn plain_class(&mut self, n: NodeId) -> NodeId {
        let modifiers = self.f.tree.slot(n, F::Modifiers);
        let modifiers = self.visit_nodes(modifiers);
        let heritage = self.f.tree.slot(n, F::HeritageClauses);
        let heritage = self.visit_nodes(heritage);
        self.enter_class(None);
        let members = self.f.tree.slot(n, F::Members);
        let members = crate::factory::visit_list(self, members, |t, m| t.class_element(m));
        self.exit_class();
        self.f.update(n, &[(F::Modifiers, modifiers), (F::HeritageClauses, heritage), (F::Members, members)])
    }

    fn class_element(&mut self, n: NodeId) -> Visited {
        match self.kind(n) {
            k::CONSTRUCTOR => Visited::One(self.constructor_declaration(n)),
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => Visited::One(self.method(n)),
            k::PROPERTY_DECLARATION => self.property_declaration(n),
            k::CLASS_STATIC_BLOCK_DECLARATION => self.static_block(n),
            _ => self.visit(n),
        }
    }

    fn prepare_constructor(&mut self, index: usize) -> Option<Vec<NodeId>> {
        let pending = std::mem::take(&mut self.infos[index].pending_instance);
        if pending.is_empty() {
            return None;
        }
        let expression = self.inline_expressions(pending);
        Some(vec![self.statement(expression)])
    }

    /// The statements of a constructor, with `initializers` after what calls `super`.
    fn super_statements(&mut self, out: &mut Vec<NodeId>, statements: &[NodeId], offset: usize, path: &[usize], initializers: Vec<NodeId>) {
        let at = path[0];
        let found = statements[at];
        for &statement in &statements[offset..at] {
            self.visit_into(statement, out);
        }
        if self.kind(found) == k::TRY_STATEMENT {
            let block = self.child(found, F::TryBlock);
            let inner = self.elements(block, F::Statements);
            let mut new = Vec::new();
            self.super_statements(&mut new, &inner, 0, &path[1..], initializers);
            // The compiler gives the block the statements as a list of its own, with no range.
            let new = self.f.list(new);
            let block = self.f.update(block, &[(F::Statements, new)]);
            let catch = self.child(found, F::CatchClause);
            let catch = self.one(catch);
            let finally = self.child(found, F::FinallyBlock);
            let finally = self.one(finally);
            out.push(self.f.update(found, &[(F::TryBlock, block), (F::CatchClause, catch), (F::FinallyBlock, finally)]));
        } else {
            self.visit_into(found, out);
            out.extend(initializers);
        }
        for &statement in &statements[at + 1..] {
            self.visit_into(statement, out);
        }
    }

    fn visit_into(&mut self, statement: NodeId, out: &mut Vec<NodeId>) {
        match self.visit(statement) {
            Visited::One(new) => out.push(new),
            Visited::Many(new) => out.extend(new),
            Visited::Removed => {}
        }
    }

    fn super_path(&self, statements: &[NodeId], start: usize, out: &mut Vec<usize>) -> bool {
        for (i, &statement) in statements.iter().enumerate().skip(start) {
            let call = self.kind(statement) == k::EXPRESSION_STATEMENT && {
                let mut e = self.child(statement, F::Expression);
                while self.kind(e) == k::PARENTHESIZED_EXPRESSION {
                    e = self.child(e, F::Expression);
                }
                self.kind(e) == k::CALL_EXPRESSION && self.kind(self.child(e, F::Expression)) == k::SUPER_KEYWORD
            };
            if call {
                out.insert(0, i);
                return true;
            }
            if self.kind(statement) == k::TRY_STATEMENT {
                let block = self.child(statement, F::TryBlock);
                if self.super_path(self.f.tree.elements(block, F::Statements), 0, out) {
                    out.insert(0, i);
                    return true;
                }
            }
        }
        false
    }

    fn constructor_declaration(&mut self, n: NodeId) -> NodeId {
        self.enter_element(n);
        self.hoisted.push(Vec::new());
        let modifiers = self.f.tree.slot(n, F::Modifiers);
        let modifiers = self.visit_nodes(modifiers);
        let parameters = self.f.tree.slot(n, F::Parameters);
        let parameters = self.visit_nodes(parameters);
        let written = self.child(n, F::Body);
        let mut body = None;
        if written != 0 {
            if let Some(index) = self.info {
                if let Some(initializers) = self.prepare_constructor(index) {
                    let source = self.elements(written, F::Statements);
                    let mut statements = Vec::new();
                    let prologue = source
                        .iter()
                        .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
                        .count();
                    statements.extend_from_slice(&source[..prologue]);
                    let mut path = Vec::new();
                    if self.super_path(&source, prologue, &mut path) {
                        self.super_statements(&mut statements, &source, prologue, &path, initializers);
                    } else {
                        statements.extend(initializers);
                        for &statement in &source[prologue..] {
                            self.visit_into(statement, &mut statements);
                        }
                    }
                    let new = self.block(statements, true);
                    self.f.set_original(new, written);
                    self.f.range_of(new, written);
                    body = Some(new);
                }
            }
        }
        let mut body = match body {
            Some(body) => body,
            None => self.one(written),
        };
        let hoisted = self.hoisted.pop().unwrap_or_default();
        if !hoisted.is_empty() && body != 0 {
            let statements = self.elements(body, F::Statements);
            let statements = self.f.declare_variables(statements, hoisted);
            let list = self.list_range(body, F::Statements);
            let slot = self.f.list_at(statements, list.0, list.1);
            body = self.f.update(body, &[(F::Statements, slot)]);
        }
        self.exit();
        self.f.update(n, &[(F::Modifiers, modifiers), (F::Parameters, parameters), (F::Body, body)])
    }

    /// `finishClassElement`
    fn finish(&mut self, updated: NodeId, original: NodeId) -> NodeId {
        if updated != original {
            let range = self.range(original);
            self.comments_of(updated, range);
            let range = self.past_decorators(original);
            self.map_to(updated, range);
        }
        updated
    }

    fn without_decorators(&mut self, n: NodeId) -> u32 {
        let slot = self.f.tree.slot(n, F::Modifiers);
        if !self.is_decorated(n) {
            return slot;
        }
        let kept: Vec<NodeId> = self.elements(n, F::Modifiers).into_iter().filter(|&m| self.kind(m) != k::DECORATOR).collect();
        if kept.is_empty() {
            0
        } else {
            self.f.list(kept)
        }
    }

    /// `_static_private_get_x_suffix`
    fn member_variable(&mut self, member: NodeId, suffix: &str) -> usize {
        let name = self.child(member, F::Name);
        let mut base = match self.kind(name) {
            k::IDENTIFIER => String::from_utf16_lossy(&self.f.id_text(name)),
            k::PRIVATE_IDENTIFIER => String::from_utf16_lossy(&self.text(name)[1..]),
            k::STRING_LITERAL => {
                let text = String::from_utf16_lossy(&self.text(name));
                if is_identifier_text(&text) {
                    text
                } else {
                    "member".to_string()
                }
            }
            _ => "member".to_string(),
        };
        match self.kind(member) {
            k::GET_ACCESSOR => base = format!("get_{base}"),
            k::SET_ACCESSOR => base = format!("set_{base}"),
            _ => {}
        }
        if self.kind(name) == k::PRIVATE_IDENTIFIER {
            base = format!("private_{base}");
        }
        if self.has_modifier(member, k::STATIC_KEYWORD) {
            base = format!("static_{base}");
        }
        self.name(&format!("_{base}_{suffix}"), NameKind::OfTheScope)
    }

    fn partial(&mut self, member: NodeId) -> Element {
        let kind = self.kind(member);
        let modifiers = self.without_decorators(member);
        let mut element = Element { modifiers, name: 0, initializers: None, extra_initializers: None, descriptor: None, this: None };
        let written = self.child(member, F::Name);
        let Some(index) = self.info else {
            self.enter_name();
            element.name = self.property_name(written);
            self.exit();
            return element;
        };
        let decorators = if self.member_is_decorated(member) {
            self.elements(member, F::Modifiers).into_iter().filter(|&m| self.kind(m) == k::DECORATOR).collect()
        } else {
            Vec::new()
        };
        let decorators: Vec<NodeId> = decorators.into_iter().map(|d| self.decorator(d)).collect();
        if !decorators.is_empty() {
            let decorators_name = self.member_variable(member, "decorators");
            let elements = self.f.list(decorators);
            let array = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, elements)]);
            let target = self.id(decorators_name);
            let assignment = self.assign(target, array);
            self.pending.get_or_insert_with(Vec::new).push(assignment);
            let mut info = MemberInfo { member, decorators: decorators_name, initializers: None, extra_initializers: None, descriptor: None };
            let is_static = self.has_modifier(member, k::STATIC_KEYWORD);
            let auto = self.is_auto_accessor(member);
            let private = self.kind(written) == k::PRIVATE_IDENTIFIER;
            let kind_name = match kind {
                k::GET_ACCESSOR => "getter",
                k::SET_ACCESSOR => "setter",
                k::METHOD_DECLARATION => "method",
                _ if auto => "accessor",
                _ => "field",
            };
            // The name as the context object has it, and whether it is read with brackets.
            let (computed, referenced) = match self.kind(written) {
                k::IDENTIFIER | k::PRIVATE_IDENTIFIER => (false, written),
                k::STRING_LITERAL | k::NUMERIC_LITERAL => {
                    let text = self.text(written);
                    (true, self.f.string(&text))
                }
                _ => {
                    let expression = self.child(written, F::Expression);
                    if matches!(self.kind(expression), k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL) {
                        let text = self.text(expression);
                        (true, self.f.string(&text))
                    } else {
                        self.enter_name();
                        let (referenced, name) = self.referenced_property_name(written);
                        element.name = name;
                        self.exit();
                        (true, referenced)
                    }
                }
            };
            let has_get = matches!(kind, k::PROPERTY_DECLARATION | k::GET_ACCESSOR | k::METHOD_DECLARATION);
            let has_set = matches!(kind, k::PROPERTY_DECLARATION | k::SET_ACCESSOR);
            let kind_value = self.string(kind_name);
            let kind_value = self.property("kind", kind_value);
            let name_value = if computed {
                referenced
            } else {
                let text = self.f.id_text(written);
                self.f.string(&text)
            };
            let name_value = self.property("name", name_value);
            let value = self.f.token(if is_static { k::TRUE_KEYWORD } else { k::FALSE_KEYWORD });
            let static_value = self.property("static", value);
            let value = self.f.token(if private { k::TRUE_KEYWORD } else { k::FALSE_KEYWORD });
            let private_value = self.property("private", value);
            let access = self.access_object(computed, referenced, has_get, has_set);
            let access = self.property("access", access);
            let metadata = self.infos[index].metadata;
            let metadata = self.id(metadata);
            let metadata = self.property("metadata", metadata);
            let context = self.object(vec![kind_value, name_value, static_value, private_value, access, metadata], false);
            let range = self.past_decorators(member);
            let call = if matches!(kind, k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR) {
                let extra = if is_static { self.infos[index].static_method_extra } else { self.infos[index].instance_method_extra };
                let mut descriptor = None;
                if private {
                    let object = self.descriptor_object(member, None);
                    let name = self.member_variable(member, "descriptor");
                    info.descriptor = Some(name);
                    element.descriptor = Some(name);
                    let target = self.id(name);
                    descriptor = Some(self.assign(target, object));
                }
                let this = self.this_token();
                let descriptor = descriptor.unwrap_or_else(|| self.null());
                let decorators = self.id(decorators_name);
                let initializers = self.null();
                let extra = match extra {
                    Some(extra) => self.id(extra),
                    None => self.void_zero(),
                };
                self.helper_call("__esDecorate", HELPER_PRIORITY, h::ES_DECORATE, vec![this, descriptor, decorators, context, initializers, extra])
            } else {
                let initializers = self.member_variable(member, "initializers");
                let extra = self.member_variable(member, "extraInitializers");
                info.initializers = Some(initializers);
                info.extra_initializers = Some(extra);
                element.initializers = Some(initializers);
                element.extra_initializers = Some(extra);
                if is_static {
                    element.this = self.infos[index].this;
                }
                let mut descriptor = None;
                if private && auto {
                    let storage = self.accessor_storage(member);
                    let object = self.descriptor_object(member, Some(storage));
                    let name = self.member_variable(member, "descriptor");
                    info.descriptor = Some(name);
                    element.descriptor = Some(name);
                    let target = self.id(name);
                    descriptor = Some(self.assign(target, object));
                }
                let constructor = if auto { self.this_token() } else { self.null() };
                let descriptor = descriptor.unwrap_or_else(|| self.null());
                let decorators = self.id(decorators_name);
                let initializers = self.id(initializers);
                let extra = self.id(extra);
                self.helper_call("__esDecorate", HELPER_PRIORITY, h::ES_DECORATE, vec![constructor, descriptor, decorators, context, initializers, extra])
            };
            let statement = self.statement(call);
            self.map_to(statement, range);
            let info_of_class = &mut self.infos[index];
            info_of_class.members.push(info);
            let statements = if kind != k::PROPERTY_DECLARATION || auto {
                if is_static {
                    &mut info_of_class.static_non_field
                } else {
                    &mut info_of_class.non_static_non_field
                }
            } else if is_static {
                &mut info_of_class.static_field
            } else {
                &mut info_of_class.non_static_field
            };
            statements.push(statement);
        }
        if element.name == 0 {
            self.enter_name();
            element.name = self.property_name(written);
            self.exit();
        }
        if element.modifiers == 0 && matches!(kind, k::METHOD_DECLARATION | k::PROPERTY_DECLARATION) {
            self.f.add_emit_flags(element.name, ef::NO_LEADING_COMMENTS);
        }
        element
    }

    fn access_object(&mut self, computed: bool, name: NodeId, get: bool, set: bool) -> NodeId {
        let key = if computed {
            name
        } else if self.kind(name) == k::IDENTIFIER {
            let text = self.f.id_text(name);
            self.f.string(&text)
        } else {
            name
        };
        let object = self.ident("obj");
        let has = self.binary_of(key, k::IN_KEYWORD, object);
        let parameter = self.parameter_named("obj");
        let has = self.arrow(vec![parameter], has);
        let mut properties = vec![self.property("has", has)];
        if get {
            let read = self.read_from_obj(computed, name);
            let parameter = self.parameter_named("obj");
            let arrow = self.arrow(vec![parameter], read);
            properties.push(self.property("get", arrow));
        }
        if set {
            let read = self.read_from_obj(computed, name);
            let value = self.ident("value");
            let assignment = self.assign(read, value);
            let statement = self.statement(assignment);
            let body = self.block(vec![statement], false);
            let object = self.parameter_named("obj");
            let value = self.parameter_named("value");
            let arrow = self.arrow(vec![object, value], body);
            properties.push(self.property("set", arrow));
        }
        self.object(properties, false)
    }

    fn read_from_obj(&mut self, computed: bool, name: NodeId) -> NodeId {
        let object = self.ident("obj");
        if computed {
            self.element(object, name)
        } else {
            self.access(object, name)
        }
    }

    /// The private name of what holds the value of an `accessor` with a private name.
    fn accessor_storage(&mut self, member: NodeId) -> Vec<u16> {
        let name = self.child(member, F::Name);
        let base = String::from_utf16_lossy(&self.text(name)[1..]);
        let mut text = units(&format!("#{base}_accessor_storage"));
        let mut i = 1;
        while self.f.tree.atoms.find(&text).is_some() && !self.f.accessor_storage.values().any(|t| *t == text) {
            text = units(&format!("#{base}_{i}_accessor_storage"));
            i += 1;
        }
        let original = self.f.original(member);
        self.f.accessor_storage.insert(original, text.clone());
        text
    }

    /// The object a private member is decorated through: its functions, or for an `accessor`
    /// those that read and write `storage`.
    fn descriptor_object(&mut self, member: NodeId, storage: Option<Vec<u16>>) -> NodeId {
        let asynchronous: Vec<NodeId> = self.elements(member, F::Modifiers).into_iter().filter(|&m| self.kind(m) == k::ASYNC_KEYWORD).collect();
        let properties = match self.kind(member) {
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => {
                let parameters = self.f.tree.slot(member, F::Parameters);
                let body = self.child(member, F::Body);
                self.enter_other();
                self.hoisted.push(Vec::new());
                let parameters = self.visit_nodes(parameters);
                let body = self.one(body);
                let hoisted = self.hoisted.pop().unwrap_or_default();
                self.exit_other();
                if !hoisted.is_empty() {
                    self.unsupported = true;
                }
                let kind = match self.kind(member) {
                    k::GET_ACCESSOR => "get",
                    k::SET_ACCESSOR => "set",
                    _ => "value",
                };
                let asterisk = self.child(member, F::AsteriskToken);
                vec![self.descriptor_method(member, &asynchronous, asterisk, kind, parameters, body)]
            }
            _ => {
                let storage = storage.unwrap_or_default();
                let name = self.f.identifier(&storage);
                self.f.tree.node_mut(name).kind = k::PRIVATE_IDENTIFIER;
                let this = self.this_token();
                let read = self.access(this, name);
                let statement = self.return_of(read);
                let body = self.block(vec![statement], false);
                let none = self.f.list(Vec::new());
                let get = self.descriptor_method(member, &asynchronous, 0, "get", none, body);
                let name = self.f.identifier(&storage);
                self.f.tree.node_mut(name).kind = k::PRIVATE_IDENTIFIER;
                let this = self.this_token();
                let write = self.access(this, name);
                let value = self.ident("value");
                let assignment = self.assign(write, value);
                let statement = self.statement(assignment);
                let body = self.block(vec![statement], false);
                let value = self.parameter_named("value");
                let parameters = self.f.list(vec![value]);
                let set = self.descriptor_method(member, &asynchronous, 0, "set", parameters, body);
                vec![get, set]
            }
        };
        self.object(properties, false)
    }

    fn descriptor_method(&mut self, original: NodeId, modifiers: &[NodeId], asterisk: NodeId, kind: &str, parameters: u32, body: NodeId) -> NodeId {
        let modifiers = if modifiers.is_empty() { 0 } else { self.f.list(modifiers.to_vec()) };
        let body = if body == 0 { self.block(Vec::new(), false) } else { body };
        let function = self.f.make(
            k::FUNCTION_EXPRESSION,
            &[(F::Modifiers, modifiers), (F::AsteriskToken, asterisk), (F::Parameters, parameters), (F::Body, body)],
        );
        self.f.set_original(function, original);
        let range = self.past_decorators(original);
        self.map_to(function, range);
        self.f.add_emit_flags(function, ef::NO_COMMENTS);
        let name = self.child(original, F::Name);
        let text = self.f.id_text(name);
        let name = self.f.string(&text);
        let prefix = matches!(kind, "get" | "set").then_some(kind);
        let named = self.set_function_name(function, name, prefix);
        let method = self.property(kind, named);
        self.f.set_original(method, original);
        self.map_to(method, range);
        self.f.add_emit_flags(method, ef::NO_COMMENTS);
        method
    }

    /// What stands for a private member among the members: a getter or setter that reads it
    /// from its descriptor.
    fn forwarder(&mut self, member: NodeId, modifiers: u32, name: NodeId, descriptor: usize, setter: bool) -> NodeId {
        let kept: Vec<NodeId> = if modifiers == 0 {
            Vec::new()
        } else {
            self.f.tree.list_of(modifiers).nodes.clone().into_iter().filter(|&m| self.kind(m) == k::STATIC_KEYWORD).collect()
        };
        let modifiers = if kept.is_empty() { 0 } else { self.f.list(kept) };
        let descriptor = self.id(descriptor);
        let original = self.f.original(member);
        let kind = self.kind(original);
        let value = if kind == k::METHOD_DECLARATION {
            self.access_named(descriptor, "value")
        } else {
            let read = self.access_named(descriptor, if setter { "set" } else { "get" });
            let mut arguments = vec![self.this_token()];
            if setter {
                arguments.push(self.ident("value"));
            }
            self.method_call(read, "call", arguments)
        };
        let statement = self.return_of(value);
        let body = self.block(vec![statement], false);
        let parameters = if setter {
            let value = self.parameter_named("value");
            self.f.list(vec![value])
        } else {
            self.f.list(Vec::new())
        };
        let kind = if setter { k::SET_ACCESSOR } else { k::GET_ACCESSOR };
        self.f.make(kind, &[(F::Modifiers, modifiers), (F::Name, name), (F::Parameters, parameters), (F::Body, body)])
    }

    fn method(&mut self, n: NodeId) -> NodeId {
        self.enter_element(n);
        let element = self.partial(n);
        if let Some(descriptor) = element.descriptor {
            self.exit();
            let setter = self.kind(n) == k::SET_ACCESSOR;
            let forwarder = self.forwarder(n, element.modifiers, element.name, descriptor, setter);
            return self.finish(forwarder, n);
        }
        self.hoisted.push(Vec::new());
        let parameters = self.f.tree.slot(n, F::Parameters);
        let parameters = self.visit_nodes(parameters);
        let written = self.child(n, F::Body);
        let mut body = self.one(written);
        let hoisted = self.hoisted.pop().unwrap_or_default();
        if !hoisted.is_empty() && body != 0 {
            let statements = self.elements(body, F::Statements);
            let statements = self.f.declare_variables(statements, hoisted);
            let list = self.list_range(body, F::Statements);
            let slot = self.f.list_at(statements, list.0, list.1);
            body = self.f.update(body, &[(F::Statements, slot)]);
        }
        self.exit();
        let updated = self.f.update(n, &[(F::Modifiers, element.modifiers), (F::Name, element.name), (F::Parameters, parameters), (F::Body, body)]);
        self.finish(updated, n)
    }

    fn static_block(&mut self, n: NodeId) -> Visited {
        self.enter_element(n);
        let result = if self.is_named_evaluation_block(n) {
            Visited::One(visit_each_child(self, n))
        } else if self.is_class_this_block(n) {
            let this = self.this.take();
            let new = visit_each_child(self, n);
            self.this = this;
            Visited::One(new)
        } else {
            let new = self.function_like_block(n);
            let mut result = Visited::One(new);
            if let Some(index) = self.info {
                self.infos[index].has_static_initializers = true;
                let pending = std::mem::take(&mut self.infos[index].pending_static);
                if !pending.is_empty() {
                    let statements: Vec<NodeId> = pending.into_iter().map(|i| self.initializer_statement(i)).collect();
                    let body = self.block(statements, true);
                    let block = self.f.make(k::CLASS_STATIC_BLOCK_DECLARATION, &[(F::Body, body)]);
                    result = Visited::Many(vec![block, new]);
                }
            }
            result
        };
        self.exit();
        result
    }

    /// `injectPendingInitializers` and `injectPendingExpressions`
    fn inject(&mut self, mut pending: Vec<NodeId>, expression: NodeId) -> NodeId {
        if expression == 0 {
            return self.inline_expressions(pending);
        }
        if self.kind(expression) == k::PARENTHESIZED_EXPRESSION {
            pending.push(self.child(expression, F::Expression));
            let inner = self.inline_expressions(pending);
            return self.f.update(expression, &[(F::Expression, inner)]);
        }
        pending.push(expression);
        self.inline_expressions(pending)
    }

    fn inject_pending(&mut self, expression: NodeId) -> NodeId {
        match self.pending.take() {
            Some(pending) if !pending.is_empty() => self.inject(pending, expression),
            _ => expression,
        }
    }

    fn property_declaration(&mut self, n: NodeId) -> Visited {
        let n = self.named_evaluation(n);
        self.enter_element(n);
        let element = self.partial(n);
        self.hoisted.push(Vec::new());
        let written = self.child(n, F::Initializer);
        let mut initializer = self.one(written);
        if let Some(initializers) = element.initializers {
            let this = self.renamed_this(element.this);
            let value = if initializer != 0 { initializer } else { self.void_zero() };
            initializer = self.run_initializers(this, initializers, Some(value));
        }
        let is_static = self.has_modifier(n, k::STATIC_KEYWORD);
        if let Some(index) = self.info {
            if is_static && initializer != 0 {
                self.infos[index].has_static_initializers = true;
            }
        }
        let hoisted = self.hoisted.pop().unwrap_or_default();
        if !hoisted.is_empty() {
            let returned = self.return_of(initializer);
            let statements = self.f.declare_variables(vec![returned], hoisted);
            let body = self.block(statements, true);
            let function = self.arrow(Vec::new(), body);
            initializer = self.call(function, Vec::new());
        }
        if let Some(index) = self.info {
            let info = &mut self.infos[index];
            let pending = std::mem::take(if is_static { &mut info.pending_static } else { &mut info.pending_instance });
            if !pending.is_empty() {
                initializer = self.inject(pending, initializer);
            }
            if let Some(extra) = element.extra_initializers {
                let this = self.infos[index].this.filter(|_| is_static);
                let this = self.renamed_this(this);
                let run = self.run_initializers(this, extra, None);
                let info = &mut self.infos[index];
                if is_static {
                    info.pending_static.push(run);
                } else {
                    info.pending_instance.push(run);
                }
            }
        }
        self.exit();
        if let (true, Some(descriptor)) = (self.has_modifier(n, k::ACCESSOR_KEYWORD), element.descriptor) {
            return Visited::Many(self.decorated_accessor(n, element.modifiers, initializer, descriptor));
        }
        let updated = self.f.update(n, &[(F::Modifiers, element.modifiers), (F::Name, element.name), (F::Initializer, initializer)]);
        Visited::One(self.finish(updated, n))
    }

    /// An `accessor` with a private name and decorators: a private field, and a getter and
    /// setter that go through its descriptor.
    fn decorated_accessor(&mut self, n: NodeId, modifiers: u32, initializer: NodeId, descriptor: usize) -> Vec<NodeId> {
        let comments = self.range(n);
        // What the compiler reads before the member is finished: the whole of it.
        let mapped = comments;
        let name = self.child(n, F::Name);
        let kept: Vec<NodeId> = if modifiers == 0 {
            Vec::new()
        } else {
            self.f.tree.list_of(modifiers).nodes.clone().into_iter().filter(|&m| self.kind(m) != k::ACCESSOR_KEYWORD).collect()
        };
        let again: Vec<u16> = kept.iter().map(|&m| self.kind(m)).collect();
        let modifiers = if kept.is_empty() { 0 } else { self.f.list(kept) };
        let storage = self.f.accessor_storage.get(&self.f.original(n)).cloned().unwrap_or_default();
        let storage = self.f.identifier(&storage);
        self.f.tree.node_mut(storage).kind = k::PRIVATE_IDENTIFIER;
        let written = self.range(name);
        self.map_to(storage, written);
        let backing = self.f.update(n, &[(F::Modifiers, modifiers), (F::Name, storage), (F::Initializer, initializer)]);
        self.f.set_original(backing, n);
        self.f.add_emit_flags(backing, ef::NO_COMMENTS);
        self.map_to(backing, mapped);
        let getter = self.forwarder(n, modifiers, name, descriptor, false);
        self.f.set_original(getter, n);
        self.comments_of(getter, comments);
        self.map_to(getter, mapped);
        let modifiers = if again.is_empty() {
            0
        } else {
            let tokens: Vec<NodeId> = again.iter().map(|&m| self.f.token(m)).collect();
            self.f.list(tokens)
        };
        let setter = self.forwarder(n, modifiers, name, descriptor, true);
        self.f.set_original(setter, n);
        self.f.add_emit_flags(setter, ef::NO_COMMENTS);
        self.map_to(setter, mapped);
        vec![backing, getter, setter]
    }

    // ---- names of members --------------------------------------------------------------------

    fn property_name(&mut self, name: NodeId) -> NodeId {
        if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            self.computed_property_name(name)
        } else {
            self.one(name)
        }
    }

    fn is_simple_inlineable(&self, n: NodeId) -> bool {
        let kind = self.kind(n);
        matches!(kind, k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL) || (k::BREAK_KEYWORD..=k::OF_KEYWORD).contains(&kind)
    }

    fn computed_property_name(&mut self, name: NodeId) -> NodeId {
        let written = self.child(name, F::Expression);
        let mut expression = self.one(written);
        if !self.is_simple_inlineable(expression) {
            expression = self.inject_pending(expression);
        }
        self.f.update(name, &[(F::Expression, expression)])
    }

    /// A computed name whose value the context object reads: what it is read by, and the name.
    fn referenced_property_name(&mut self, name: NodeId) -> (NodeId, NodeId) {
        let expression = self.child(name, F::Expression);
        let cache = self.computed_cache();
        let expression = self.one(expression);
        let key = self.prop_key(expression);
        let assignment = self.assign(cache, key);
        let injected = self.inject_pending(assignment);
        let updated = self.f.update(name, &[(F::Expression, injected)]);
        (cache, updated)
    }

    // ---- expressions -------------------------------------------------------------------------

    /// What a decorator calls: bound to its object where it is read from one.
    fn decorator(&mut self, decorator: NodeId) -> NodeId {
        let written = self.child(decorator, F::Expression);
        let expression = self.one(written);
        self.f.add_emit_flags(expression, ef::NO_COMMENTS);
        let callee = self.skip_outer(expression);
        let kind = self.kind(callee);
        if !matches!(kind, k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
            return expression;
        }
        let object = self.child(callee, F::Expression);
        let (this, target) = if self.kind(object) == k::SUPER_KEYWORD {
            (self.this_token(), callee)
        } else {
            let mut inner = object;
            while self.kind(inner) == k::PARENTHESIZED_EXPRESSION {
                inner = self.child(inner, F::Expression);
            }
            let capture = match self.kind(inner) {
                k::THIS_KEYWORD | k::NUMERIC_LITERAL | k::BIG_INT_LITERAL | k::STRING_LITERAL => false,
                k::ARRAY_LITERAL_EXPRESSION => !self.f.tree.elements(inner, F::Elements).is_empty(),
                k::OBJECT_LITERAL_EXPRESSION => !self.f.tree.elements(inner, F::Properties).is_empty(),
                _ => true,
            };
            if capture {
                let this = self.temporary();
                let assignment = self.assign(this, object);
                self.f.range_of(assignment, object);
                let target = if kind == k::PROPERTY_ACCESS_EXPRESSION {
                    let name = self.child(callee, F::Name);
                    self.access(assignment, name)
                } else {
                    let argument = self.child(callee, F::ArgumentExpression);
                    self.element(assignment, argument)
                };
                self.f.set_original(target, callee);
                self.f.range_of(target, callee);
                (this, target)
            } else {
                (object, callee)
            }
        };
        let bound = self.method_call(target, "bind", vec![this]);
        self.restore_outer(expression, bound)
    }

    fn parameter(&mut self, n: NodeId) -> NodeId {
        let n = self.named_evaluation(n);
        let new = visit_each_child(self, n);
        if new != n {
            let range = self.range(n);
            self.comments_of(new, range);
            let past = self.past_modifiers(n);
            self.f.set_range(new, past.0, past.1);
            self.map_to(new, past);
            let name = self.child(new, F::Name);
            self.f.add_emit_flags(name, ef::NO_TRAILING_SOURCE_MAP);
        }
        new
    }

    fn is_super_member(&self, n: NodeId) -> bool {
        matches!(self.kind(n), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) && self.kind(self.child(n, F::Expression)) == k::SUPER_KEYWORD
    }

    fn replaces_super(&self, n: NodeId) -> bool {
        self.this.is_some() && self.superclass.is_some() && self.is_super_member(n)
    }

    /// What `super.x` or `super[x]` reads, as `Reflect` takes it.
    fn super_key(&mut self, n: NodeId) -> Option<NodeId> {
        if self.kind(n) == k::ELEMENT_ACCESS_EXPRESSION {
            let argument = self.child(n, F::ArgumentExpression);
            return Some(self.one(argument));
        }
        let name = self.child(n, F::Name);
        if self.kind(name) != k::IDENTIFIER {
            return None;
        }
        let text = self.f.id_text(name);
        Some(self.f.string(&text))
    }

    fn class_reference(&mut self) -> (NodeId, NodeId) {
        let superclass = self.superclass.unwrap_or(0);
        let this = self.this.unwrap_or(0);
        (self.id(superclass), self.id(this))
    }

    fn reflect_get(&mut self, key: NodeId, original: NodeId) -> NodeId {
        let (superclass, this) = self.class_reference();
        let read = self.reflect("get", vec![superclass, key, this]);
        self.f.set_original(read, original);
        self.f.range_of(read, original);
        read
    }

    fn reflect_set(&mut self, key: NodeId, value: NodeId) -> NodeId {
        let (superclass, this) = self.class_reference();
        self.reflect("set", vec![superclass, key, value, this])
    }

    fn call_expression(&mut self, n: NodeId) -> NodeId {
        let callee = self.child(n, F::Expression);
        if let (Some(this), true) = (self.this, self.is_super_member(callee)) {
            let callee = self.one(callee);
            let mut arguments = vec![self.id(this)];
            for argument in self.elements(n, F::Arguments) {
                arguments.push(self.one(argument));
            }
            let call = self.method_call(callee, "call", arguments);
            self.f.set_original(call, n);
            self.f.range_of(call, n);
            return call;
        }
        visit_each_child(self, n)
    }

    fn tagged(&mut self, n: NodeId) -> NodeId {
        let tag = self.child(n, F::Tag);
        if let (Some(this), true) = (self.this, self.is_super_member(tag)) {
            let tag = self.one(tag);
            let this = self.id(this);
            let bound = self.method_call(tag, "bind", vec![this]);
            self.f.set_original(bound, n);
            self.f.range_of(bound, n);
            let template = self.child(n, F::Template);
            let template = self.one(template);
            return self.f.update(n, &[(F::Tag, bound), (F::TypeArguments, 0), (F::Template, template)]);
        }
        visit_each_child(self, n)
    }

    fn property_access_expression(&mut self, n: NodeId) -> NodeId {
        let name = self.child(n, F::Name);
        if self.replaces_super(n) && self.kind(name) == k::IDENTIFIER {
            let text = self.f.id_text(name);
            let key = self.f.string(&text);
            let base = self.child(n, F::Expression);
            return self.reflect_get(key, base);
        }
        visit_each_child(self, n)
    }

    fn element_access_expression(&mut self, n: NodeId) -> NodeId {
        if self.replaces_super(n) {
            let argument = self.child(n, F::ArgumentExpression);
            let key = self.one(argument);
            let base = self.child(n, F::Expression);
            return self.reflect_get(key, base);
        }
        visit_each_child(self, n)
    }

    fn discarded(&mut self, n: NodeId) -> NodeId {
        match self.kind(n) {
            k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION => self.unary(n, true),
            k::BINARY_EXPRESSION => self.binary(n, true),
            k::PARENTHESIZED_EXPRESSION => {
                let expression = self.child(n, F::Expression);
                let new = self.discarded(expression);
                self.f.update(n, &[(F::Expression, new)])
            }
            _ => self.one(n),
        }
    }

    fn binary(&mut self, n: NodeId, discarded: bool) -> NodeId {
        let operator = self.kind(self.child(n, F::OperatorToken));
        let left = self.child(n, F::Left);
        let right = self.child(n, F::Right);
        if operator == k::EQUALS_TOKEN && matches!(self.kind(left), k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION) {
            if self.this.is_some() && self.superclass.is_some() {
                let new = self.assignment_pattern(left);
                let value = self.one(right);
                return self.f.update(n, &[(F::Left, new), (F::Right, value)]);
            }
            return visit_each_child(self, n);
        }
        let assigns = (k::EQUALS_TOKEN..=k::CARET_EQUALS_TOKEN).contains(&operator);
        if assigns {
            if self.evaluation_field(n).is_some() {
                let n = self.named_evaluation(n);
                return visit_each_child(self, n);
            }
            if self.replaces_super(left) {
                if let Some(mut setter) = self.super_key(left) {
                    let mut value = self.one(right);
                    if operator != k::EQUALS_TOKEN {
                        let mut getter = setter;
                        if !self.is_simple_inlineable(setter) {
                            getter = self.temporary();
                            setter = self.assign(getter, setter);
                        }
                        let read = self.reflect_get(getter, left);
                        value = self.binary_of(read, super::downlevel::class_fields::non_assignment_operator(operator), value);
                        self.f.range_of(value, n);
                    }
                    let temporary = (!discarded).then(|| self.temporary());
                    if let Some(temporary) = temporary {
                        value = self.assign(temporary, value);
                        self.f.range_of(temporary, n);
                    }
                    let mut result = self.reflect_set(setter, value);
                    self.f.set_original(result, n);
                    self.f.range_of(result, n);
                    if let Some(temporary) = temporary {
                        result = self.comma(result, temporary);
                        self.f.range_of(result, n);
                    }
                    return result;
                }
            }
        }
        if operator == k::COMMA_TOKEN {
            let left = self.discarded(left);
            let right = if discarded { self.discarded(right) } else { self.one(right) };
            return self.f.update(n, &[(F::Left, left), (F::Right, right)]);
        }
        visit_each_child(self, n)
    }

    // ---- destructuring into `super` ------------------------------------------------------------

    fn is_target(&self, n: NodeId) -> bool {
        matches!(
            self.kind(self.skip_outer(n)),
            k::IDENTIFIER
                | k::PROPERTY_ACCESS_EXPRESSION
                | k::ELEMENT_ACCESS_EXPRESSION
                | k::OBJECT_LITERAL_EXPRESSION
                | k::ARRAY_LITERAL_EXPRESSION
                | k::CALL_EXPRESSION
        )
    }

    fn is_default(&self, n: NodeId) -> bool {
        self.kind(n) == k::BINARY_EXPRESSION && self.kind(self.child(n, F::OperatorToken)) == k::EQUALS_TOKEN
    }

    fn assignment_pattern(&mut self, n: NodeId) -> NodeId {
        if self.kind(n) == k::ARRAY_LITERAL_EXPRESSION {
            let slot = self.f.tree.slot(n, F::Elements);
            let elements = crate::factory::visit_list(self, slot, |t, e| Visited::One(t.array_element(e)));
            return self.f.update(n, &[(F::Elements, elements)]);
        }
        let slot = self.f.tree.slot(n, F::Properties);
        let properties = crate::factory::visit_list(self, slot, |t, p| Visited::One(t.object_element(p)));
        self.f.update(n, &[(F::Properties, properties)])
    }

    fn array_element(&mut self, n: NodeId) -> NodeId {
        match self.kind(n) {
            k::SPREAD_ELEMENT => {
                let expression = self.child(n, F::Expression);
                let new = self.assignment_target(expression);
                self.f.update(n, &[(F::Expression, new)])
            }
            k::OMITTED_EXPRESSION => n,
            _ => self.assignment_element(n),
        }
    }

    fn object_element(&mut self, n: NodeId) -> NodeId {
        match self.kind(n) {
            k::SPREAD_ASSIGNMENT => {
                let expression = self.child(n, F::Expression);
                let new = self.assignment_target(expression);
                self.f.update(n, &[(F::Expression, new)])
            }
            k::PROPERTY_ASSIGNMENT => {
                let name = self.child(n, F::Name);
                let name = self.one(name);
                let initializer = self.child(n, F::Initializer);
                let new = if self.is_default(initializer) {
                    self.assignment_element(initializer)
                } else if self.is_target(initializer) {
                    self.assignment_target(initializer)
                } else {
                    self.one(initializer)
                };
                self.f.update(n, &[(F::Name, name), (F::Initializer, new)])
            }
            _ => self.one(n),
        }
    }

    fn assignment_element(&mut self, n: NodeId) -> NodeId {
        if !self.is_default(n) {
            return self.assignment_target(n);
        }
        let n = self.named_evaluation(n);
        let left = self.child(n, F::Left);
        let left = self.assignment_target(left);
        let right = self.child(n, F::Right);
        let right = self.one(right);
        self.f.update(n, &[(F::Left, left), (F::Right, right)])
    }

    fn assignment_target(&mut self, n: NodeId) -> NodeId {
        if matches!(self.kind(n), k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION) {
            return self.assignment_pattern(n);
        }
        if !self.replaces_super(n) {
            return self.one(n);
        }
        let Some(key) = self.super_key(n) else { return self.one(n) };
        // `({ set value(_a) { Reflect.set(...); } }).value`
        let parameter = self.f.temporary();
        let set = self.reflect_set(key, parameter);
        let statement = self.statement(set);
        let body = self.block(vec![statement], false);
        let parameter = self.f.make(k::PARAMETER, &[(F::Name, parameter)]);
        let parameters = self.f.list(vec![parameter]);
        let name = self.ident("value");
        let setter = self.f.make(k::SET_ACCESSOR, &[(F::Name, name), (F::Parameters, parameters), (F::Body, body)]);
        let object = self.object(vec![setter], false);
        let wrapped = self.f.make(k::PARENTHESIZED_EXPRESSION, &[(F::Expression, object)]);
        let value = self.access_named(wrapped, "value");
        self.f.set_original(value, n);
        self.f.range_of(value, n);
        value
    }

    fn unary(&mut self, n: NodeId, discarded: bool) -> NodeId {
        let operator = self.f.tree.node(n).aux as u16;
        if !matches!(operator, k::PLUS_PLUS_TOKEN | k::MINUS_MINUS_TOKEN) {
            return visit_each_child(self, n);
        }
        let mut operand = self.child(n, F::Operand);
        while self.kind(operand) == k::PARENTHESIZED_EXPRESSION {
            operand = self.child(operand, F::Expression);
        }
        if !self.replaces_super(operand) {
            return visit_each_child(self, n);
        }
        let Some(mut setter) = self.super_key(operand) else { return visit_each_child(self, n) };
        let mut getter = setter;
        if !self.is_simple_inlineable(setter) {
            getter = self.temporary();
            setter = self.assign(getter, setter);
        }
        let read = self.reflect_get(getter, n);
        let result = (!discarded).then(|| self.temporary());
        let expression = self.expand_increment(n, read, result);
        let mut expression = self.reflect_set(setter, expression);
        self.f.set_original(expression, n);
        self.f.range_of(expression, n);
        if let Some(result) = result {
            expression = self.comma(expression, result);
            self.f.range_of(expression, n);
        }
        expression
    }

    /// `expandPreOrPostfixIncrementOrDecrementExpression`
    fn expand_increment(&mut self, node: NodeId, expression: NodeId, result: Option<NodeId>) -> NodeId {
        let operator = self.f.tree.node(node).aux;
        let temporary = self.temporary();
        let operand = self.child(node, F::Operand);
        let mut expression = self.assign(temporary, expression);
        self.f.range_of(expression, operand);
        let kind = self.kind(node);
        let mut operation = self.f.make(kind, &[(F::Operand, temporary)]);
        self.f.tree.node_mut(operation).aux = operator;
        self.f.range_of(operation, node);
        if let Some(result) = result {
            operation = self.assign(result, operation);
            self.f.range_of(operation, node);
        }
        expression = self.comma(expression, operation);
        self.f.range_of(expression, node);
        if kind == k::POSTFIX_UNARY_EXPRESSION {
            expression = self.comma(expression, temporary);
            self.f.range_of(expression, node);
        }
        expression
    }
}

fn is_identifier_text(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '$' || c == '_') && chars.all(|c| c.is_alphanumeric() || c == '$' || c == '_')
}
