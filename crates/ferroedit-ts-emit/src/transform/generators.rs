//! `transformGenerators`: generator functions as state machines that `__generator` runs, for
//! ES5 and before.

use ferroedit_ts_syntax::ast::{bits, NodeId};
use ferroedit_ts_syntax::hash::{HashMap, HashSet};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::helpers;
use crate::factory::{visit_each_child, visit_list, Factory, NameKind, Visited, Visitor};
use crate::node::emit as ef;

/// `CodeBlock`
enum Block {
    Exception { state: u8, start: u32, catch: Option<u32>, finally: Option<u32>, end: u32 },
    With { expression: NodeId, end: u32 },
    Switch { break_label: i64 },
    Loop { break_label: i64, continue_label: i64 },
    Labeled { text: Vec<u16>, break_label: i64 },
}

/// `OpCode`, with its arguments and where it came from.
#[derive(Clone, Copy)]
enum Operation {
    Nop,
    Statement(NodeId),
    Assign(NodeId, NodeId),
    Break(u32),
    BreakWhenTrue(u32, NodeId),
    BreakWhenFalse(u32, NodeId),
    Yield(NodeId),
    YieldStar(NodeId),
    Return(NodeId),
    Throw(NodeId),
    Endfinally,
}

/// What is kept for the generator function being written.
#[derive(Default)]
struct Body {
    blocks: Vec<Block>,
    /// Each opening and closing of a block: whether it closes, where, and of which.
    actions: Vec<(bool, usize, usize)>,
    stack: Vec<usize>,
    /// Where each label stands among the operations, from label 1.
    offsets: Vec<usize>,
    expressions: HashMap<u32, Vec<NodeId>>,
    operations: Vec<(Operation, Option<(u32, u32)>)>,
    state: NodeId,
}

/// The state of writing the operations out as the cases of a `switch`.
#[derive(Default)]
struct Build {
    block: usize,
    label: usize,
    labels: HashMap<usize, Vec<u32>>,
    abrupt: bool,
    completion: bool,
    clauses: Vec<NodeId>,
    statements: Option<Vec<NodeId>>,
    exceptions: Vec<Option<usize>>,
    exception: Option<usize>,
    withs: Vec<usize>,
}

/// What the substitution writes for a `catch` variable that became a local of the function.
#[derive(Default)]
pub struct Catches {
    /// The names of renamed variables.
    pub renamed: HashSet<Vec<u16>>,
    /// The name each renamed declaration has now.
    pub names: HashMap<NodeId, usize>,
}

struct Generators<'a> {
    f: &'a mut Factory,
    body: Option<Box<Body>>,
    in_statement_with_yield: bool,
    /// The variables and functions to declare in each function being visited.
    hoisted: Vec<(Vec<NodeId>, Vec<NodeId>)>,
    catches: Catches,
    asked: u32,
}

pub fn transform(f: &mut Factory) -> Catches {
    let mut t = Generators { f, body: None, in_statement_with_yield: false, hoisted: Vec::new(), catches: Catches::default(), asked: 0 };
    let root = t.f.tree.root;
    if !t.f.tree.is_declaration_file && t.holds_generator(root) {
        t.f.tree.root = visit_each_child(&mut t, root);
    }
    t.catches
}

impl Visitor for Generators<'_> {
    fn factory(&mut self) -> &mut Factory {
        self.f
    }

    fn visit(&mut self, n: NodeId) -> Visited {
        if self.in_statement_with_yield {
            match self.kind(n) {
                k::DO_STATEMENT | k::WHILE_STATEMENT => return Visited::One(self.script_loop(n)),
                k::SWITCH_STATEMENT => {
                    self.begin_block(Block::Switch { break_label: -1 });
                    let new = self.each(n);
                    self.end_block();
                    return Visited::One(new);
                }
                k::LABELED_STATEMENT => {
                    let label = self.child(n, F::Label);
                    let text = self.f.id_text(label);
                    self.begin_block(Block::Labeled { text, break_label: -1 });
                    let new = self.each(n);
                    self.end_block();
                    return Visited::One(new);
                }
                _ => return self.in_body(n),
            }
        }
        if self.body.is_some() {
            return self.in_body(n);
        }
        let kind = self.kind(n);
        if matches!(kind, k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION) && self.child(n, F::AsteriskToken) != 0 {
            return if kind == k::FUNCTION_DECLARATION { self.function_declaration(n) } else { Visited::One(self.function_expression(n)) };
        }
        if u::is_function_like_kind(kind) && self.child(n, F::Body) != 0 {
            return Visited::One(self.plain_function(n));
        }
        Visited::One(self.each(n))
    }
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

impl Generators<'_> {
    // ---- the pieces --------------------------------------------------------------------------

    fn kind(&self, n: NodeId) -> u16 {
        self.f.tree.kind(n)
    }

    fn child(&self, n: NodeId, field: F) -> NodeId {
        self.f.tree.child(n, field)
    }

    fn elements(&self, n: NodeId, field: F) -> Vec<NodeId> {
        self.f.tree.elements(n, field).to_vec()
    }

    fn range(&self, n: NodeId) -> (u32, u32) {
        (self.f.tree.node(n).pos, self.f.tree.node(n).end)
    }

    fn holds_generator(&self, n: NodeId) -> bool {
        matches!(self.kind(n), k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION) && self.child(n, F::AsteriskToken) != 0
            || self.f.tree.for_each_child(n, &mut |c| self.holds_generator(c))
    }

    fn contains_yield(&self, n: NodeId) -> bool {
        if n == 0 {
            return false;
        }
        match self.kind(n) {
            k::YIELD_EXPRESSION => true,
            kind if u::is_function_like_kind(kind) => false,
            _ => self.f.tree.for_each_child(n, &mut |c| self.contains_yield(c)),
        }
    }

    fn each(&mut self, n: NodeId) -> NodeId {
        visit_each_child(self, n)
    }

    fn one(&mut self, n: NodeId) -> NodeId {
        if n == 0 {
            return 0;
        }
        match self.visit(n) {
            Visited::One(e) => e,
            Visited::Many(mut e) => {
                if e.len() == 1 {
                    e.remove(0)
                } else {
                    let list = self.f.list(e);
                    self.f.make(k::BLOCK, &[(F::Statements, list)])
                }
            }
            Visited::Removed => 0,
        }
    }

    fn call(&mut self, callee: NodeId, arguments: Vec<NodeId>) -> NodeId {
        let arguments = self.f.list(arguments);
        self.f.make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)])
    }

    fn member(&mut self, object: NodeId, name: &str) -> NodeId {
        let name = self.f.identifier(&units(name));
        self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)])
    }

    fn method(&mut self, object: NodeId, name: &str, arguments: Vec<NodeId>) -> NodeId {
        let callee = self.member(object, name);
        self.call(callee, arguments)
    }

    fn element(&mut self, object: NodeId, index: NodeId) -> NodeId {
        self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, object), (F::ArgumentExpression, index)])
    }

    fn binary(&mut self, left: NodeId, operator: u16, right: NodeId) -> NodeId {
        let token = self.f.token(operator);
        self.f.make(k::BINARY_EXPRESSION, &[(F::Left, left), (F::OperatorToken, token), (F::Right, right)])
    }

    fn assign(&mut self, left: NodeId, right: NodeId) -> NodeId {
        self.binary(left, k::EQUALS_TOKEN, right)
    }

    fn inline_all(&mut self, expressions: Vec<NodeId>) -> NodeId {
        if expressions.len() > 10 {
            let list = self.f.list(expressions);
            return self.f.make(k::COMMA_LIST_EXPRESSION, &[(F::Elements, list)]);
        }
        let mut joined = 0;
        for expression in expressions {
            joined = if joined == 0 { expression } else { self.binary(joined, k::COMMA_TOKEN, expression) };
        }
        joined
    }

    fn expression_statement(&mut self, expression: NodeId) -> NodeId {
        self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, expression)])
    }

    fn array(&mut self, elements: Vec<NodeId>, multi_line: bool) -> NodeId {
        let list = self.f.list(elements);
        let array = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, list)]);
        if multi_line {
            self.f.tree.node_mut(array).bits |= bits::MULTI_LINE;
        }
        array
    }

    fn state(&mut self) -> NodeId {
        self.body.as_ref().map_or(0, |b| b.state)
    }

    fn hoist(&mut self, name: NodeId) {
        if let Some(scope) = self.hoisted.last_mut() {
            scope.0.push(name);
        }
    }

    fn temporary(&mut self) -> NodeId {
        let name = self.f.temporary();
        self.hoist(name);
        name
    }

    // ---- functions ---------------------------------------------------------------------------

    /// A function that is not a generator, which starts over.
    fn plain_function(&mut self, n: NodeId) -> NodeId {
        let saved = (self.body.take(), std::mem::replace(&mut self.in_statement_with_yield, false));
        self.hoisted.push(Default::default());
        let mut new = self.each(n);
        let (variables, functions) = self.hoisted.pop().unwrap_or_default();
        if !variables.is_empty() || !functions.is_empty() {
            let body = self.child(new, F::Body);
            let mut statements = self.elements(body, F::Statements);
            self.after_directives(&mut statements, variables, functions);
            let (pos, end) = self.f.tree.list(body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
            let list = self.f.list_at(statements, pos, end);
            let body = self.f.update(body, &[(F::Statements, list)]);
            new = self.f.update(new, &[(F::Body, body)]);
        }
        (self.body, self.in_statement_with_yield) = saved;
        new
    }

    /// The hoisted functions and variables, after the directives of `statements`.
    fn after_directives(&mut self, statements: &mut Vec<NodeId>, variables: Vec<NodeId>, functions: Vec<NodeId>) {
        let mut declared = functions;
        if !variables.is_empty() {
            declared.extend(self.f.declare_variables(Vec::new(), variables));
        }
        let at = statements
            .iter()
            .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
            .count();
        statements.splice(at..at, declared);
    }

    fn function_declaration(&mut self, n: NodeId) -> Visited {
        let new = if self.child(n, F::AsteriskToken) != 0 {
            self.hoisted.push(Default::default());
            let parameters = self.f.tree.slot(n, F::Parameters);
            let parameters = visit_list(self, parameters, |t, c| t.visit(c));
            let body = self.child(n, F::Body);
            let body = self.generator_body(body, 0);
            let modifiers = self.f.tree.slot(n, F::Modifiers);
            let name = self.child(n, F::Name);
            let new = self.f.make(k::FUNCTION_DECLARATION, &[(F::Modifiers, modifiers), (F::Name, name), (F::Parameters, parameters), (F::Body, body)]);
            self.f.range_of(new, n);
            self.f.set_original(new, n);
            new
        } else {
            self.plain_function(n)
        };
        if self.body.is_some() {
            if let Some(scope) = self.hoisted.last_mut() {
                scope.1.push(new);
            }
            Visited::Removed
        } else {
            Visited::One(new)
        }
    }

    fn function_expression(&mut self, n: NodeId) -> NodeId {
        if self.child(n, F::AsteriskToken) == 0 {
            return self.plain_function(n);
        }
        self.hoisted.push(Default::default());
        let parameters = self.f.tree.slot(n, F::Parameters);
        let parameters = visit_list(self, parameters, |t, c| t.visit(c));
        let body = self.child(n, F::Body);
        let original = self.f.original(n);
        let this = self.f.static_this.get(&original).copied().unwrap_or(0);
        let body = self.generator_body(body, this);
        let name = self.child(n, F::Name);
        let new = self.f.make(k::FUNCTION_EXPRESSION, &[(F::Name, name), (F::Parameters, parameters), (F::Body, body)]);
        self.f.range_of(new, n);
        self.f.set_original(new, n);
        new
    }

    /// `transformGeneratorFunctionBody`, whose variables the caller has started to collect.
    fn generator_body(&mut self, body: NodeId, this: NodeId) -> NodeId {
        let saved_body = self.body.take();
        let saved_yield = std::mem::replace(&mut self.in_statement_with_yield, false);
        let state = self.f.temporary();
        self.body = Some(Box::new(Body { state, offsets: vec![0], ..Body::default() }));
        let source = self.elements(body, F::Statements);
        let mut statements = Vec::new();
        let prologue = source
            .iter()
            .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
            .count();
        statements.extend_from_slice(&source[..prologue]);
        let mut at = prologue;
        while at < source.len() && (self.f.custom_prologue.contains(&source[at]) || self.f.emit_flags(source[at]) & ef::CUSTOM_PROLOGUE != 0) {
            match self.visit(source[at]) {
                Visited::One(e) => statements.push(e),
                Visited::Many(e) => statements.extend(e),
                Visited::Removed => {}
            }
            at += 1;
        }
        for &statement in &source[at..] {
            self.emit_statements_of(statement);
        }
        let built = self.build(this);
        let (variables, functions) = self.hoisted.pop().unwrap_or_default();
        self.after_directives(&mut statements, variables, functions);
        statements.push(self.f.make(k::RETURN_STATEMENT, &[(F::Expression, built)]));
        self.body = saved_body;
        self.in_statement_with_yield = saved_yield;
        let list = self.f.list(statements);
        let block = self.f.make(k::BLOCK, &[(F::Statements, list)]);
        if self.f.tree.node(body).bits & bits::MULTI_LINE != 0 {
            self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
        }
        self.f.range_of(block, body);
        block
    }

    // ---- inside a generator --------------------------------------------------------------------

    fn in_body(&mut self, n: NodeId) -> Visited {
        match self.kind(n) {
            k::FUNCTION_DECLARATION => return self.function_declaration(n),
            k::FUNCTION_EXPRESSION => return Visited::One(self.function_expression(n)),
            k::GET_ACCESSOR | k::SET_ACCESSOR => return Visited::One(self.plain_function(n)),
            k::VARIABLE_STATEMENT => return self.variable_statement(n),
            k::FOR_STATEMENT => return Visited::One(self.for_statement(n)),
            k::FOR_IN_STATEMENT => return Visited::One(self.for_in_statement(n)),
            k::BREAK_STATEMENT | k::CONTINUE_STATEMENT => return Visited::One(self.inline_jump(n)),
            k::RETURN_STATEMENT => {
                let expression = self.child(n, F::Expression);
                let expression = self.one(expression);
                return Visited::One(self.inline_return(expression, n));
            }
            _ => {}
        }
        if !self.contains_yield(n) {
            return Visited::One(self.each(n));
        }
        Visited::One(match self.kind(n) {
            k::BINARY_EXPRESSION => self.binary_expression(n),
            k::COMMA_LIST_EXPRESSION => self.comma_list(n),
            k::CONDITIONAL_EXPRESSION => self.conditional_expression(n),
            k::YIELD_EXPRESSION => self.yield_expression(n),
            k::ARRAY_LITERAL_EXPRESSION => {
                let elements = self.elements(n, F::Elements);
                let multi_line = self.f.tree.node(n).bits & bits::MULTI_LINE != 0;
                self.visit_elements(&elements, 0, multi_line)
            }
            k::OBJECT_LITERAL_EXPRESSION => self.object_literal(n),
            k::ELEMENT_ACCESS_EXPRESSION => self.element_access(n),
            k::CALL_EXPRESSION => self.call_expression(n),
            k::NEW_EXPRESSION => self.new_expression(n),
            _ => self.each(n),
        })
    }

    fn variable_statement(&mut self, n: NodeId) -> Visited {
        if self.contains_yield(n) {
            let list = self.child(n, F::DeclarationList);
            self.emit_declaration_list(list);
            return Visited::Removed;
        }
        if self.f.emit_flags(n) & ef::CUSTOM_PROLOGUE != 0 || self.f.custom_prologue.contains(&n) {
            return Visited::One(n);
        }
        let list = self.child(n, F::DeclarationList);
        let declarations = self.elements(list, F::Declarations);
        for &declaration in &declarations {
            let name = self.child(declaration, F::Name);
            self.hoist(name);
        }
        let initialized: Vec<NodeId> = declarations.into_iter().filter(|&d| self.child(d, F::Initializer) != 0).collect();
        if initialized.is_empty() {
            return Visited::Removed;
        }
        let assignments = initialized.into_iter().map(|d| self.initialized_variable(d)).collect();
        let expression = self.inline_all(assignments);
        let statement = self.expression_statement(expression);
        self.f.info(statement).source_map_range = Some(self.range(n));
        Visited::One(statement)
    }

    fn initialized_variable(&mut self, declaration: NodeId) -> NodeId {
        let name = self.child(declaration, F::Name);
        let written = self.f.clone_node(name);
        self.f.info(written).source_map_range = Some(self.range(name));
        let initializer = self.child(declaration, F::Initializer);
        let value = self.one(initializer);
        let assignment = self.assign(written, value);
        self.f.info(assignment).source_map_range = Some(self.range(declaration));
        assignment
    }

    fn binary_expression(&mut self, n: NodeId) -> NodeId {
        let operator = self.kind(self.child(n, F::OperatorToken));
        let (left, right) = (self.child(n, F::Left), self.child(n, F::Right));
        let right_associative = operator == k::ASTERISK_ASTERISK_TOKEN || (k::EQUALS_TOKEN..=k::CARET_EQUALS_TOKEN).contains(&operator);
        if right_associative {
            if !self.contains_yield(right) {
                return self.each(n);
            }
            let target = match self.kind(left) {
                k::PROPERTY_ACCESS_EXPRESSION => {
                    let object = self.child(left, F::Expression);
                    let object = self.one(object);
                    let object = self.cache(object);
                    self.f.update(left, &[(F::Expression, object)])
                }
                k::ELEMENT_ACCESS_EXPRESSION => {
                    let object = self.child(left, F::Expression);
                    let object = self.one(object);
                    let object = self.cache(object);
                    let index = self.child(left, F::ArgumentExpression);
                    let index = self.one(index);
                    let index = self.cache(index);
                    self.f.update(left, &[(F::Expression, object), (F::ArgumentExpression, index)])
                }
                _ => self.one(left),
            };
            if (k::PLUS_EQUALS_TOKEN..=k::CARET_EQUALS_TOKEN).contains(&operator) {
                let current = self.cache(target);
                let value = self.one(right);
                let value = self.binary(current, non_assignment_operator(operator), value);
                self.f.range_of(value, n);
                let assignment = self.assign(target, value);
                self.f.range_of(assignment, n);
                return assignment;
            }
            let value = self.one(right);
            return self.f.update(n, &[(F::Left, target), (F::Right, value)]);
        }
        if !self.contains_yield(right) {
            return self.each(n);
        }
        if matches!(operator, k::AMPERSAND_AMPERSAND_TOKEN | k::BAR_BAR_TOKEN) {
            return self.logical_expression(n, operator);
        }
        if operator == k::COMMA_TOKEN {
            let mut pending = Vec::new();
            self.comma_parts(n, &mut pending);
            return self.inline_all(pending);
        }
        let first = self.one(left);
        let first = self.cache(first);
        let second = self.one(right);
        self.f.update(n, &[(F::Left, first), (F::Right, second)])
    }

    fn comma_parts(&mut self, n: NodeId, pending: &mut Vec<NodeId>) {
        if self.kind(n) == k::BINARY_EXPRESSION && self.kind(self.child(n, F::OperatorToken)) == k::COMMA_TOKEN {
            let (left, right) = (self.child(n, F::Left), self.child(n, F::Right));
            self.comma_parts(left, pending);
            self.comma_parts(right, pending);
        } else {
            self.flush_before_yield(n, pending);
            let visited = self.one(n);
            pending.push(visited);
        }
    }

    fn flush_before_yield(&mut self, next: NodeId, pending: &mut Vec<NodeId>) {
        if self.contains_yield(next) && !pending.is_empty() {
            let expression = self.inline_all(std::mem::take(pending));
            let statement = self.expression_statement(expression);
            self.emit(Operation::Statement(statement), None);
        }
    }

    fn comma_list(&mut self, n: NodeId) -> NodeId {
        let mut pending = Vec::new();
        for element in self.elements(n, F::Elements) {
            if self.kind(element) == k::BINARY_EXPRESSION && self.kind(self.child(element, F::OperatorToken)) == k::COMMA_TOKEN {
                let mut parts = Vec::new();
                self.comma_parts(element, &mut parts);
                pending.push(self.inline_all(parts));
            } else {
                self.flush_before_yield(element, &mut pending);
                let visited = self.one(element);
                pending.push(visited);
            }
        }
        self.inline_all(pending)
    }

    fn logical_expression(&mut self, n: NodeId, operator: u16) -> NodeId {
        let result_label = self.define_label();
        let result = self.temporary();
        let (left, right) = (self.child(n, F::Left), self.child(n, F::Right));
        let value = self.one(left);
        self.emit(Operation::Assign(result, value), Some(self.range(left)));
        let jump = if operator == k::AMPERSAND_AMPERSAND_TOKEN {
            Operation::BreakWhenFalse(result_label, result)
        } else {
            Operation::BreakWhenTrue(result_label, result)
        };
        self.emit(jump, Some(self.range(left)));
        let value = self.one(right);
        self.emit(Operation::Assign(result, value), Some(self.range(right)));
        self.mark_label(result_label);
        result
    }

    fn conditional_expression(&mut self, n: NodeId) -> NodeId {
        let (condition, when_true, when_false) = (self.child(n, F::Condition), self.child(n, F::WhenTrue), self.child(n, F::WhenFalse));
        if !self.contains_yield(when_true) && !self.contains_yield(when_false) {
            return self.each(n);
        }
        let other = self.define_label();
        let done = self.define_label();
        let result = self.temporary();
        let test = self.one(condition);
        self.emit(Operation::BreakWhenFalse(other, test), Some(self.range(condition)));
        let value = self.one(when_true);
        self.emit(Operation::Assign(result, value), Some(self.range(when_true)));
        self.emit(Operation::Break(done), None);
        self.mark_label(other);
        let value = self.one(when_false);
        self.emit(Operation::Assign(result, value), Some(self.range(when_false)));
        self.mark_label(done);
        result
    }

    fn yield_expression(&mut self, n: NodeId) -> NodeId {
        let resume = self.define_label();
        let operand = self.child(n, F::Expression);
        let delegated = self.child(n, F::AsteriskToken) != 0;
        let iterator = operand != 0 && self.f.emit_flags(operand) & ef::ITERATOR != 0;
        let value = self.one(operand);
        let range = self.range(n);
        if delegated {
            let value = if iterator {
                value
            } else {
                self.asked += 1;
                self.f.helper_at((2 << 30) + self.asked, helpers::VALUES);
                let callee = self.f.helper_name("__values");
                let values = self.call(callee, vec![value]);
                self.f.range_of(values, n);
                values
            };
            self.emit(Operation::YieldStar(value), Some(range));
        } else {
            self.emit(Operation::Yield(value), Some(range));
        }
        self.mark_label(resume);
        let state = self.state();
        let sent = self.method(state, "sent", Vec::new());
        self.f.range_of(sent, n);
        sent
    }

    /// `visitElements`: an array built up in a local where `yield` interrupts it.
    fn visit_elements(&mut self, elements: &[NodeId], mut leading: NodeId, multi_line: bool) -> NodeId {
        let initial = elements.iter().position(|&e| self.contains_yield(e)).unwrap_or(0);
        let mut temp = 0;
        if initial > 0 {
            temp = self.temporary();
            let mut first: Vec<NodeId> = if leading != 0 { vec![leading] } else { Vec::new() };
            for &element in &elements[..initial] {
                let visited = self.one(element);
                first.push(visited);
            }
            let array = self.array(first, false);
            self.emit(Operation::Assign(temp, array), None);
            leading = 0;
        }
        let mut pending: Vec<NodeId> = Vec::new();
        for &element in &elements[initial..] {
            if self.contains_yield(element) && !pending.is_empty() {
                let assigned = temp != 0;
                if temp == 0 {
                    temp = self.temporary();
                }
                let taken = std::mem::take(&mut pending);
                let value = if assigned {
                    let array = self.array(taken, multi_line);
                    self.method(temp, "concat", vec![array])
                } else {
                    let mut all = if leading != 0 { vec![leading] } else { Vec::new() };
                    all.extend(taken);
                    self.array(all, multi_line)
                };
                self.emit(Operation::Assign(temp, value), None);
                leading = 0;
            }
            let visited = self.one(element);
            pending.push(visited);
        }
        if temp != 0 {
            let array = self.array(pending, multi_line);
            self.method(temp, "concat", vec![array])
        } else {
            let mut all = if leading != 0 { vec![leading] } else { Vec::new() };
            all.extend(pending);
            self.array(all, multi_line)
        }
    }

    fn object_literal(&mut self, n: NodeId) -> NodeId {
        let properties = self.elements(n, F::Properties);
        let multi_line = self.f.tree.node(n).bits & bits::MULTI_LINE != 0;
        let initial = properties.iter().position(|&p| self.contains_yield(p)).unwrap_or(0);
        let temp = self.temporary();
        let mut first = Vec::new();
        for &property in &properties[..initial] {
            let visited = self.one(property);
            first.push(visited);
        }
        let first = self.f.list(first);
        let literal = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, first)]);
        if multi_line {
            self.f.tree.node_mut(literal).bits |= bits::MULTI_LINE;
        }
        self.emit(Operation::Assign(temp, literal), None);
        let mut pending: Vec<NodeId> = Vec::new();
        for &property in &properties[initial..] {
            if self.contains_yield(property) && !pending.is_empty() {
                let expression = self.inline_all(std::mem::take(&mut pending));
                let statement = self.expression_statement(expression);
                self.emit(Operation::Statement(statement), None);
            }
            let kind = self.kind(property);
            if !matches!(kind, k::PROPERTY_ASSIGNMENT | k::SHORTHAND_PROPERTY_ASSIGNMENT) {
                continue;
            }
            let name = self.child(property, F::Name);
            let target = if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
                let expression = self.child(name, F::Expression);
                let target = self.element(temp, expression);
                self.f.range_of(target, property);
                target
            } else {
                let target = if self.kind(name) == k::IDENTIFIER {
                    self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, temp), (F::Name, name)])
                } else {
                    self.element(temp, name)
                };
                self.f.range_of(target, name);
                self.f.add_emit_flags(target, ef::NO_NESTED_SOURCE_MAPS);
                target
            };
            let value = if kind == k::PROPERTY_ASSIGNMENT { self.child(property, F::Initializer) } else { self.f.clone_node(name) };
            let assignment = self.assign(target, value);
            self.f.range_of(assignment, property);
            let visited = self.one(assignment);
            if multi_line {
                self.f.info(visited).starts_on_new_line = Some(true);
            }
            pending.push(visited);
        }
        if multi_line {
            self.f.info(temp).starts_on_new_line = Some(true);
        }
        pending.push(temp);
        self.inline_all(pending)
    }

    fn element_access(&mut self, n: NodeId) -> NodeId {
        let index = self.child(n, F::ArgumentExpression);
        if !self.contains_yield(index) {
            return self.each(n);
        }
        let object = self.child(n, F::Expression);
        let object = self.one(object);
        let object = self.cache(object);
        let index = self.one(index);
        self.f.update(n, &[(F::Expression, object), (F::ArgumentExpression, index)])
    }

    /// `createCallBinding`, where identifiers are kept in temporaries too.
    fn call_binding(&mut self, callee: NodeId, keep_names: bool) -> (NodeId, NodeId) {
        let mut inner = callee;
        while matches!(self.kind(inner), k::PARENTHESIZED_EXPRESSION | k::PARTIALLY_EMITTED_EXPRESSION) {
            inner = self.child(inner, F::Expression);
        }
        if matches!(self.kind(inner), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
            let object = self.child(inner, F::Expression);
            let mut skipped = object;
            while self.kind(skipped) == k::PARENTHESIZED_EXPRESSION {
                skipped = self.child(skipped, F::Expression);
            }
            let capture = match self.kind(skipped) {
                k::IDENTIFIER => keep_names,
                k::THIS_KEYWORD | k::NUMERIC_LITERAL | k::BIG_INT_LITERAL | k::STRING_LITERAL => false,
                k::ARRAY_LITERAL_EXPRESSION => !self.f.tree.elements(skipped, F::Elements).is_empty(),
                k::OBJECT_LITERAL_EXPRESSION => !self.f.tree.elements(skipped, F::Properties).is_empty(),
                _ => true,
            };
            if !capture {
                return (inner, object);
            }
            let this = self.temporary();
            let assignment = self.assign(this, object);
            self.f.range_of(assignment, object);
            let target = if self.kind(inner) == k::PROPERTY_ACCESS_EXPRESSION {
                let name = self.child(inner, F::Name);
                self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, assignment), (F::Name, name)])
            } else {
                let argument = self.child(inner, F::ArgumentExpression);
                self.element(assignment, argument)
            };
            self.f.range_of(target, inner);
            return (target, this);
        }
        let zero = self.f.number("0");
        let nothing = self.f.make(k::VOID_EXPRESSION, &[(F::Expression, zero)]);
        (callee, nothing)
    }

    fn call_expression(&mut self, n: NodeId) -> NodeId {
        let callee = self.child(n, F::Expression);
        let arguments = self.elements(n, F::Arguments);
        if self.kind(callee) == k::IMPORT_KEYWORD || !arguments.iter().any(|&a| self.contains_yield(a)) {
            return self.each(n);
        }
        let (target, this) = self.call_binding(callee, true);
        let target = self.one(target);
        let target = self.cache(target);
        let arguments = self.visit_elements(&arguments, 0, false);
        let applied = self.method(target, "apply", vec![this, arguments]);
        self.f.range_of(applied, n);
        self.f.set_original(applied, n);
        applied
    }

    fn new_expression(&mut self, n: NodeId) -> NodeId {
        let arguments = self.elements(n, F::Arguments);
        if !arguments.iter().any(|&a| self.contains_yield(a)) {
            return self.each(n);
        }
        let expression = self.child(n, F::Expression);
        let bind = self.member(expression, "bind");
        let (target, this) = self.call_binding(bind, false);
        let target = self.one(target);
        let target = self.cache(target);
        let zero = self.f.number("0");
        let nothing = self.f.make(k::VOID_EXPRESSION, &[(F::Expression, zero)]);
        let arguments = self.visit_elements(&arguments, nothing, false);
        let applied = self.method(target, "apply", vec![this, arguments]);
        let empty = self.f.list(Vec::new());
        let new = self.f.make(k::NEW_EXPRESSION, &[(F::Expression, applied), (F::Arguments, empty)]);
        self.f.range_of(new, n);
        self.f.set_original(new, n);
        new
    }

    /// `cacheExpression`
    fn cache(&mut self, n: NodeId) -> NodeId {
        if self.f.is_generated(n) || self.f.emit_flags(n) & ef::HELPER_NAME != 0 || self.f.helper_references.contains(&n) {
            return n;
        }
        let temp = self.temporary();
        self.emit(Operation::Assign(temp, n), Some(self.range(n)));
        temp
    }

    // ---- statements ----------------------------------------------------------------------------

    fn emit_statements_of(&mut self, n: NodeId) {
        let saved = self.in_statement_with_yield;
        if !saved {
            self.in_statement_with_yield = self.contains_yield(n);
        }
        self.emit_statement(n);
        self.in_statement_with_yield = saved;
    }

    fn emit_embedded(&mut self, n: NodeId) {
        if self.kind(n) == k::BLOCK {
            for statement in self.elements(n, F::Statements) {
                self.emit_statements_of(statement);
            }
        } else {
            self.emit_statements_of(n);
        }
    }

    fn emit_visited(&mut self, n: NodeId) {
        match self.visit(n) {
            Visited::One(e) => self.emit_node(e),
            Visited::Many(e) => {
                let list = self.f.list(e);
                let block = self.f.make(k::BLOCK, &[(F::Statements, list)]);
                self.emit_node(block);
            }
            Visited::Removed => self.emit(Operation::Nop, None),
        }
    }

    fn emit_node(&mut self, n: NodeId) {
        let operation = if n == 0 { Operation::Nop } else { Operation::Statement(n) };
        self.emit(operation, None);
    }

    fn emit_statement(&mut self, n: NodeId) {
        match self.kind(n) {
            k::BLOCK if self.contains_yield(n) => {
                for statement in self.elements(n, F::Statements) {
                    self.emit_statements_of(statement);
                }
            }
            k::IF_STATEMENT => self.emit_if(n),
            k::DO_STATEMENT if self.contains_yield(n) => {
                let condition_label = self.define_label();
                let loop_label = self.define_label();
                self.begin_loop(i64::from(condition_label));
                self.mark_label(loop_label);
                let statement = self.child(n, F::Statement);
                self.emit_embedded(statement);
                self.mark_label(condition_label);
                let condition = self.child(n, F::Expression);
                let test = self.one(condition);
                self.emit(Operation::BreakWhenTrue(loop_label, test), None);
                self.end_block();
            }
            k::WHILE_STATEMENT if self.contains_yield(n) => {
                let loop_label = self.define_label();
                let end = self.begin_loop(i64::from(loop_label));
                self.mark_label(loop_label);
                let condition = self.child(n, F::Expression);
                let test = self.one(condition);
                self.emit(Operation::BreakWhenFalse(end, test), None);
                let statement = self.child(n, F::Statement);
                self.emit_embedded(statement);
                self.emit(Operation::Break(loop_label), None);
                self.end_block();
            }
            k::FOR_STATEMENT if self.contains_yield(n) => self.emit_for(n),
            k::FOR_IN_STATEMENT if self.contains_yield(n) => self.emit_for_in(n),
            k::BREAK_STATEMENT | k::CONTINUE_STATEMENT => {
                let label = self.child(n, F::Label);
                let text = (label != 0).then(|| self.f.id_text(label));
                let target = self.jump_target(self.kind(n) == k::BREAK_STATEMENT, text.as_deref());
                if target > 0 {
                    self.emit(Operation::Break(target as u32), Some(self.range(n)));
                } else {
                    self.emit(Operation::Statement(n), None);
                }
            }
            k::RETURN_STATEMENT => {
                let expression = self.child(n, F::Expression);
                let expression = self.one(expression);
                self.emit(Operation::Return(expression), Some(self.range(n)));
            }
            k::WITH_STATEMENT if self.contains_yield(n) => {
                let expression = self.child(n, F::Expression);
                let expression = self.one(expression);
                let expression = self.cache(expression);
                let start = self.define_label();
                let end = self.define_label();
                self.mark_label(start);
                self.begin_block(Block::With { expression, end });
                let statement = self.child(n, F::Statement);
                self.emit_embedded(statement);
                self.end_block();
            }
            k::SWITCH_STATEMENT => self.emit_switch(n),
            k::LABELED_STATEMENT if self.contains_yield(n) => {
                let label = self.child(n, F::Label);
                let text = self.f.id_text(label);
                let break_label = self.define_label();
                self.begin_block(Block::Labeled { text, break_label: i64::from(break_label) });
                let statement = self.child(n, F::Statement);
                self.emit_embedded(statement);
                self.end_block();
            }
            k::THROW_STATEMENT => {
                let expression = self.child(n, F::Expression);
                let value = if expression != 0 {
                    self.one(expression)
                } else {
                    let zero = self.f.number("0");
                    self.f.make(k::VOID_EXPRESSION, &[(F::Expression, zero)])
                };
                self.emit(Operation::Throw(value), Some(self.range(n)));
            }
            k::TRY_STATEMENT => self.emit_try(n),
            _ => self.emit_visited(n),
        }
    }

    fn emit_declaration_list(&mut self, list: NodeId) {
        let declarations = self.elements(list, F::Declarations);
        for &declaration in &declarations {
            let name = self.child(declaration, F::Name);
            let clone = self.f.clone_node(name);
            self.f.range_of(clone, name);
            self.hoist(clone);
        }
        let initialized: Vec<NodeId> = declarations.into_iter().filter(|&d| self.child(d, F::Initializer) != 0).collect();
        let mut written = 0;
        while written < initialized.len() {
            let mut pending = Vec::new();
            for &declaration in &initialized[written..] {
                let initializer = self.child(declaration, F::Initializer);
                if self.contains_yield(initializer) && !pending.is_empty() {
                    break;
                }
                pending.push(self.initialized_variable(declaration));
            }
            written += pending.len();
            let expression = self.inline_all(pending);
            let statement = self.expression_statement(expression);
            self.emit(Operation::Statement(statement), None);
        }
    }

    fn emit_if(&mut self, n: NodeId) {
        let (condition, then, other) = (self.child(n, F::Expression), self.child(n, F::ThenStatement), self.child(n, F::ElseStatement));
        if !self.contains_yield(n) || !self.contains_yield(then) && !self.contains_yield(other) {
            return self.emit_visited(n);
        }
        let end = self.define_label();
        let else_label = if other != 0 { self.define_label() } else { end };
        let test = self.one(condition);
        self.emit(Operation::BreakWhenFalse(else_label, test), Some(self.range(condition)));
        self.emit_embedded(then);
        if other != 0 {
            self.emit(Operation::Break(end), None);
            self.mark_label(else_label);
            self.emit_embedded(other);
        }
        self.mark_label(end);
    }

    fn statement_at(&mut self, expression: NodeId, from: NodeId) {
        let visited = self.one(expression);
        let statement = self.expression_statement(visited);
        self.f.range_of(statement, from);
        self.emit(Operation::Statement(statement), None);
    }

    fn emit_for(&mut self, n: NodeId) {
        let condition_label = self.define_label();
        let increment_label = self.define_label();
        let end = self.begin_loop(i64::from(increment_label));
        let initializer = self.child(n, F::Initializer);
        if initializer != 0 {
            if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
                self.emit_declaration_list(initializer);
            } else {
                self.statement_at(initializer, initializer);
            }
        }
        self.mark_label(condition_label);
        let condition = self.child(n, F::Condition);
        if condition != 0 {
            let test = self.one(condition);
            self.emit(Operation::BreakWhenFalse(end, test), None);
        }
        let statement = self.child(n, F::Statement);
        self.emit_embedded(statement);
        self.mark_label(increment_label);
        let incrementor = self.child(n, F::Incrementor);
        if incrementor != 0 {
            self.statement_at(incrementor, incrementor);
        }
        self.emit(Operation::Break(condition_label), None);
        self.end_block();
    }

    fn emit_for_in(&mut self, n: NodeId) {
        let object = self.temporary();
        let keys = self.temporary();
        let key = self.temporary();
        let index = self.f.loop_variable();
        let initializer = self.child(n, F::Initializer);
        self.hoist(index);
        let expression = self.child(n, F::Expression);
        let value = self.one(expression);
        self.emit(Operation::Assign(object, value), None);
        let empty = self.array(Vec::new(), false);
        self.emit(Operation::Assign(keys, empty), None);
        let push = self.method(keys, "push", vec![key]);
        let push = self.expression_statement(push);
        let gather = self.f.make(k::FOR_IN_STATEMENT, &[(F::Initializer, key), (F::Expression, object), (F::Statement, push)]);
        self.emit(Operation::Statement(gather), None);
        let zero = self.f.number("0");
        self.emit(Operation::Assign(index, zero), None);
        let condition_label = self.define_label();
        let increment_label = self.define_label();
        let end = self.begin_loop(i64::from(increment_label));
        self.mark_label(condition_label);
        let length = self.member(keys, "length");
        let test = self.binary(index, k::LESS_THAN_TOKEN, length);
        self.emit(Operation::BreakWhenFalse(end, test), None);
        let taken = self.element(keys, index);
        self.emit(Operation::Assign(key, taken), None);
        let present = self.binary(key, k::IN_KEYWORD, object);
        self.emit(Operation::BreakWhenFalse(increment_label, present), None);
        let variable = if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
            let declarations = self.elements(initializer, F::Declarations);
            for &declaration in &declarations {
                let name = self.child(declaration, F::Name);
                self.hoist(name);
            }
            let name = self.child(declarations[0], F::Name);
            self.f.clone_node(name)
        } else {
            self.one(initializer)
        };
        self.emit(Operation::Assign(variable, key), None);
        let statement = self.child(n, F::Statement);
        self.emit_embedded(statement);
        self.mark_label(increment_label);
        let increment = self.f.make(k::POSTFIX_UNARY_EXPRESSION, &[(F::Operand, index)]);
        self.f.tree.node_mut(increment).aux = u32::from(k::PLUS_PLUS_TOKEN);
        let increment = self.expression_statement(increment);
        self.emit(Operation::Statement(increment), None);
        self.emit(Operation::Break(condition_label), None);
        self.end_block();
    }

    fn emit_switch(&mut self, n: NodeId) {
        let case_block = self.child(n, F::CaseBlock);
        if !self.contains_yield(case_block) {
            return self.emit_visited(n);
        }
        let clauses = self.elements(case_block, F::Clauses);
        let end = self.define_label();
        self.begin_block(Block::Switch { break_label: i64::from(end) });
        let expression = self.child(n, F::Expression);
        let expression = self.one(expression);
        let expression = self.cache(expression);
        let mut labels = Vec::new();
        let mut default = None;
        for (i, &clause) in clauses.iter().enumerate() {
            labels.push(self.define_label());
            if self.kind(clause) == k::DEFAULT_CLAUSE && default.is_none() {
                default = Some(i);
            }
        }
        let mut written = 0;
        while written < clauses.len() {
            let mut skipped = 0;
            let mut pending = Vec::new();
            for i in written..clauses.len() {
                let clause = clauses[i];
                if self.kind(clause) == k::CASE_CLAUSE {
                    let tested = self.child(clause, F::Expression);
                    if self.contains_yield(tested) && !pending.is_empty() {
                        break;
                    }
                    let test = self.one(tested);
                    let jump = self.inline_break(labels[i], tested);
                    let statements = self.f.list(vec![jump]);
                    pending.push(self.f.make(k::CASE_CLAUSE, &[(F::Expression, test), (F::Statements, statements)]));
                } else {
                    skipped += 1;
                }
            }
            if !pending.is_empty() {
                written += pending.len();
                let list = self.f.list(pending);
                let block = self.f.make(k::CASE_BLOCK, &[(F::Clauses, list)]);
                let switch = self.f.make(k::SWITCH_STATEMENT, &[(F::Expression, expression), (F::CaseBlock, block)]);
                self.emit(Operation::Statement(switch), None);
            }
            written += skipped;
        }
        let other = default.map_or(end, |i| labels[i]);
        self.emit(Operation::Break(other), None);
        for (i, &clause) in clauses.iter().enumerate() {
            self.mark_label(labels[i]);
            for statement in self.elements(clause, F::Statements) {
                self.emit_statements_of(statement);
            }
        }
        self.end_block();
    }

    fn emit_try(&mut self, n: NodeId) {
        if !self.contains_yield(n) {
            let new = self.each(n);
            return self.emit_node(new);
        }
        let start = self.define_label();
        let end = self.define_label();
        self.mark_label(start);
        let block = self.begin_block(Block::Exception { state: 0, start, catch: None, finally: None, end });
        self.emit(Operation::Nop, None);
        let try_block = self.child(n, F::TryBlock);
        self.emit_embedded(try_block);
        let clause = self.child(n, F::CatchClause);
        if clause != 0 {
            let declaration = self.child(clause, F::VariableDeclaration);
            self.begin_catch(block, declaration);
            let body = self.child(clause, F::Block);
            self.emit_embedded(body);
        }
        let finally = self.child(n, F::FinallyBlock);
        if finally != 0 {
            self.emit(Operation::Break(end), None);
            let label = self.define_label();
            self.mark_label(label);
            if let Block::Exception { state, finally, .. } = &mut self.body.as_mut().unwrap().blocks[block] {
                *state = 2;
                *finally = Some(label);
            }
            let finally = self.child(n, F::FinallyBlock);
            self.emit_embedded(finally);
        }
        self.end_block();
        let ended = matches!(self.body.as_ref().unwrap().blocks[block], Block::Exception { state, .. } if state < 2);
        self.emit(if ended { Operation::Break(end) } else { Operation::Endfinally }, None);
        self.mark_label(end);
        self.emit(Operation::Nop, None);
        if let Block::Exception { state, .. } = &mut self.body.as_mut().unwrap().blocks[block] {
            *state = 3;
        }
    }

    fn begin_catch(&mut self, block: usize, declaration: NodeId) {
        let written = self.child(declaration, F::Name);
        let name = if self.f.is_generated(written) {
            self.hoist(written);
            written
        } else {
            let text = self.f.id_text(written);
            let base = String::from_utf16_lossy(&text);
            let id = self.f.named(&base, NameKind::Numbered);
            let name = self.f.ordered_identifier(id);
            self.hoist(name);
            self.catches.renamed.insert(text);
            let original = self.f.original(declaration);
            self.catches.names.insert(original, id);
            self.f.ordered_identifier(id)
        };
        let Block::Exception { end, .. } = self.body.as_ref().unwrap().blocks[block] else { return };
        self.emit(Operation::Break(end), None);
        let label = self.define_label();
        self.mark_label(label);
        if let Block::Exception { state, catch, .. } = &mut self.body.as_mut().unwrap().blocks[block] {
            *state = 1;
            *catch = Some(label);
        }
        let state = self.state();
        let sent = self.method(state, "sent", Vec::new());
        self.emit(Operation::Assign(name, sent), None);
        self.emit(Operation::Nop, None);
    }

    // ---- loops that hold no yield, inside statements that do -----------------------------------

    fn script_loop(&mut self, n: NodeId) -> NodeId {
        self.begin_block(Block::Loop { break_label: -1, continue_label: -1 });
        let new = self.each(n);
        self.end_block();
        new
    }

    fn for_statement(&mut self, n: NodeId) -> NodeId {
        let script = self.in_statement_with_yield;
        if script {
            self.begin_block(Block::Loop { break_label: -1, continue_label: -1 });
        }
        let initializer = self.child(n, F::Initializer);
        let new = if initializer != 0 && self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
            let declarations = self.elements(initializer, F::Declarations);
            for &declaration in &declarations {
                let name = self.child(declaration, F::Name);
                self.hoist(name);
            }
            let initialized: Vec<NodeId> = declarations.into_iter().filter(|&d| self.child(d, F::Initializer) != 0).collect();
            let first = if initialized.is_empty() {
                0
            } else {
                let assignments = initialized.into_iter().map(|d| self.initialized_variable(d)).collect();
                self.inline_all(assignments)
            };
            let condition = self.child(n, F::Condition);
            let condition = self.one(condition);
            let incrementor = self.child(n, F::Incrementor);
            let incrementor = self.one(incrementor);
            let statement = self.child(n, F::Statement);
            let statement = self.one(statement);
            self.f.update(n, &[(F::Initializer, first), (F::Condition, condition), (F::Incrementor, incrementor), (F::Statement, statement)])
        } else {
            self.each(n)
        };
        if script {
            self.end_block();
        }
        new
    }

    fn for_in_statement(&mut self, n: NodeId) -> NodeId {
        let script = self.in_statement_with_yield;
        if script {
            self.begin_block(Block::Loop { break_label: -1, continue_label: -1 });
        }
        let initializer = self.child(n, F::Initializer);
        let new = if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
            let declarations = self.elements(initializer, F::Declarations);
            for &declaration in &declarations {
                let name = self.child(declaration, F::Name);
                self.hoist(name);
            }
            let name = self.child(declarations[0], F::Name);
            let expression = self.child(n, F::Expression);
            let expression = self.one(expression);
            let statement = self.child(n, F::Statement);
            let statement = self.one(statement);
            self.f.update(n, &[(F::Initializer, name), (F::Expression, expression), (F::Statement, statement)])
        } else {
            self.each(n)
        };
        if script {
            self.end_block();
        }
        new
    }

    fn inline_jump(&mut self, n: NodeId) -> NodeId {
        if self.in_statement_with_yield {
            let label = self.child(n, F::Label);
            let text = (label != 0).then(|| self.f.id_text(label));
            let target = self.jump_target(self.kind(n) == k::BREAK_STATEMENT, text.as_deref());
            if target > 0 {
                return self.inline_break(target as u32, n);
            }
        }
        self.each(n)
    }

    // ---- blocks and labels ---------------------------------------------------------------------

    fn begin_block(&mut self, block: Block) -> usize {
        let Some(body) = self.body.as_mut() else { return 0 };
        let index = body.blocks.len();
        body.blocks.push(block);
        body.actions.push((false, body.operations.len(), index));
        body.stack.push(index);
        index
    }

    fn end_block(&mut self) -> Option<usize> {
        let body = self.body.as_mut()?;
        let index = body.stack.pop()?;
        body.actions.push((true, body.operations.len(), index));
        // What follows the block is where a `break` out of it goes.
        let after = match body.blocks[index] {
            Block::Loop { break_label, .. } | Block::Switch { break_label } | Block::Labeled { break_label, .. } => break_label,
            Block::With { end, .. } => i64::from(end),
            Block::Exception { .. } => 0,
        };
        if after > 0 {
            self.mark_label(after as u32);
        }
        Some(index)
    }

    fn begin_loop(&mut self, continue_label: i64) -> u32 {
        let break_label = self.define_label();
        self.begin_block(Block::Loop { break_label: i64::from(break_label), continue_label });
        break_label
    }

    fn jump_target(&self, is_break: bool, label: Option<&[u16]>) -> i64 {
        let Some(body) = &self.body else { return 0 };
        let stack = &body.stack;
        let labeled_within = |start: usize, text: &[u16]| {
            for &index in stack[..start].iter().rev() {
                match &body.blocks[index] {
                    Block::Labeled { text: other, .. } => {
                        if other == text {
                            return true;
                        }
                    }
                    _ => break,
                }
            }
            false
        };
        for i in (0..stack.len()).rev() {
            let block = &body.blocks[stack[i]];
            match (label, block) {
                (Some(text), Block::Labeled { text: other, break_label, .. }) if is_break && other == text => return *break_label,
                (Some(text), Block::Switch { break_label, .. }) if is_break && labeled_within(i, text) => return *break_label,
                (Some(text), Block::Loop { break_label, .. }) if is_break && labeled_within(i, text) => return *break_label,
                (Some(text), Block::Loop { continue_label, .. }) if !is_break && labeled_within(i, text) => return *continue_label,
                (None, Block::Switch { break_label, .. }) if is_break => return *break_label,
                (None, Block::Loop { break_label, .. }) if is_break => return *break_label,
                (None, Block::Loop { continue_label, .. }) if !is_break => return *continue_label,
                _ => {}
            }
        }
        0
    }

    fn define_label(&mut self) -> u32 {
        let Some(body) = self.body.as_mut() else { return 0 };
        body.offsets.push(usize::MAX);
        (body.offsets.len() - 1) as u32
    }

    fn mark_label(&mut self, label: u32) {
        if let Some(body) = self.body.as_mut() {
            body.offsets[label as usize] = body.operations.len();
        }
    }

    fn emit(&mut self, operation: Operation, location: Option<(u32, u32)>) {
        let Some(body) = self.body.as_mut() else { return };
        // The first operation starts the first label.
        if body.offsets.len() == 1 {
            body.offsets.push(body.operations.len());
        }
        body.operations.push((operation, location));
    }

    // ---- writing the state machine out ---------------------------------------------------------

    /// A numeric literal that is given the number of the case the label ends up at.
    fn label_expression(&mut self, label: Option<u32>) -> NodeId {
        match label {
            Some(label) if label > 0 => {
                let expression = self.f.number("9007199254740991");
                if let Some(body) = self.body.as_mut() {
                    body.expressions.entry(label).or_default().push(expression);
                }
                expression
            }
            _ => self.f.make(k::OMITTED_EXPRESSION, &[]),
        }
    }

    fn instruction(&mut self, code: u8) -> NodeId {
        let literal = self.f.number(&code.to_string());
        let name = match code {
            2 => "return",
            3 => "break",
            4 => "yield",
            5 => "yield*",
            _ => "endfinally",
        };
        self.f.info(literal).trailing_comments.push(units(name));
        literal
    }

    /// `return [code, operand];`
    fn instruction_return(&mut self, code: u8, operand: NodeId) -> NodeId {
        let mut elements = vec![self.instruction(code)];
        if operand != 0 {
            elements.push(operand);
        }
        let array = self.array(elements, false);
        self.f.make(k::RETURN_STATEMENT, &[(F::Expression, array)])
    }

    fn inline_break(&mut self, label: u32, location: NodeId) -> NodeId {
        let target = self.label_expression(Some(label));
        let statement = self.instruction_return(3, target);
        self.f.range_of(statement, location);
        statement
    }

    fn inline_return(&mut self, expression: NodeId, location: NodeId) -> NodeId {
        let statement = self.instruction_return(2, expression);
        self.f.range_of(statement, location);
        statement
    }

    fn located(&mut self, n: NodeId, location: Option<(u32, u32)>) -> NodeId {
        if let Some((pos, end)) = location {
            self.f.set_range(n, pos, end);
        }
        n
    }

    fn write(&mut self, build: &mut Build, statement: NodeId) {
        if statement != 0 {
            build.statements.get_or_insert_with(Vec::new).push(statement);
        }
    }

    fn write_break(&mut self, label: u32, location: Option<(u32, u32)>) -> NodeId {
        let target = self.label_expression(Some(label));
        let statement = self.instruction_return(3, target);
        let statement = self.located(statement, location);
        self.f.add_emit_flags(statement, ef::NO_TOKEN_LEADING_SOURCE_MAPS | ef::NO_TOKEN_TRAILING_SOURCE_MAPS);
        statement
    }

    fn write_return(&mut self, build: &mut Build, code: u8, operand: NodeId, location: Option<(u32, u32)>) {
        build.abrupt = true;
        if code != 4 && code != 5 {
            build.completion = true;
        }
        let statement = self.instruction_return(code, operand);
        let statement = self.located(statement, location);
        self.f.add_emit_flags(statement, ef::NO_TOKEN_LEADING_SOURCE_MAPS | ef::NO_TOKEN_TRAILING_SOURCE_MAPS);
        self.write(build, statement);
    }

    /// `__generator(this, function (_a) { switch (_a.label) { … } })`
    fn build(&mut self, mut this: NodeId) -> NodeId {
        let mut build = Build::default();
        let operations = self.body.as_ref().map(|b| b.operations.clone()).unwrap_or_default();
        for (at, &(operation, location)) in operations.iter().enumerate() {
            self.write_operation(&mut build, at, operation, location);
        }
        self.flush_final_label(&mut build, operations.len());
        let state = self.state();
        let statements = if !build.clauses.is_empty() {
            let label = self.member(state, "label");
            let clauses = self.f.list(std::mem::take(&mut build.clauses));
            let block = self.f.make(k::CASE_BLOCK, &[(F::Clauses, clauses)]);
            let switch = self.f.make(k::SWITCH_STATEMENT, &[(F::Expression, label), (F::CaseBlock, block)]);
            self.f.info(switch).starts_on_new_line = Some(true);
            vec![switch]
        } else {
            build.statements.take().unwrap_or_default()
        };
        let multi_line = !statements.is_empty();
        let list = self.f.list(statements);
        let body = self.f.make(k::BLOCK, &[(F::Statements, list)]);
        if multi_line {
            self.f.tree.node_mut(body).bits |= bits::MULTI_LINE;
        }
        let parameter = self.f.make(k::PARAMETER, &[(F::Name, state)]);
        let parameters = self.f.list(vec![parameter]);
        let function = self.f.make(k::FUNCTION_EXPRESSION, &[(F::Parameters, parameters), (F::Body, body)]);
        self.f.add_emit_flags(function, ef::REUSE_TEMP_VARIABLE_SCOPE);
        self.f.reuse_temporaries.insert(function);
        self.f.helper(helpers::GENERATOR_PRIORITY, helpers::GENERATOR);
        let callee = self.f.helper_name("__generator");
        if this == 0 {
            this = self.f.token(k::THIS_KEYWORD);
        }
        self.call(callee, vec![this, function])
    }

    fn flush_label(&mut self, build: &mut Build) {
        if build.statements.is_none() {
            return;
        }
        self.append_label(build, !build.abrupt);
        build.abrupt = false;
        build.completion = false;
        build.label += 1;
    }

    fn flush_final_label(&mut self, build: &mut Build, at: usize) {
        let reachable = !build.completion
            || self.body.as_ref().is_some_and(|b| b.offsets.iter().enumerate().skip(1).any(|(label, &offset)| offset == at && b.expressions.contains_key(&(label as u32))));
        if reachable {
            self.enter_label(build, at);
            build.withs.clear();
            self.write_return(build, 2, 0, None);
        }
        if build.statements.is_some() && !build.clauses.is_empty() {
            self.append_label(build, false);
        }
        // The literals that stand for labels take the numbers of their cases.
        let Some(body) = self.body.as_ref() else { return };
        let mut numbered = Vec::new();
        for (&number, labels) in &build.labels {
            for label in labels {
                if let Some(expressions) = body.expressions.get(label) {
                    numbered.extend(expressions.iter().map(|&e| (e, number)));
                }
            }
        }
        for (expression, number) in numbered {
            let atom = self.f.tree.atoms.intern(&units(&number.to_string()));
            self.f.tree.node_mut(expression).text = atom;
        }
    }

    fn append_label(&mut self, build: &mut Build, mark_end: bool) {
        if let Some(mut statements) = build.statements.take() {
            for i in (0..build.withs.len()).rev() {
                let Block::With { expression, .. } = self.body.as_ref().unwrap().blocks[build.withs[i]] else { continue };
                let list = self.f.list(statements);
                let block = self.f.make(k::BLOCK, &[(F::Statements, list)]);
                statements = vec![self.f.make(k::WITH_STATEMENT, &[(F::Expression, expression), (F::Statement, block)])];
            }
            if let Some(current) = build.exception.take() {
                if let Block::Exception { start, catch, finally, end, .. } = self.body.as_ref().unwrap().blocks[current] {
                    let elements = vec![
                        self.label_expression(Some(start)),
                        self.label_expression(catch),
                        self.label_expression(finally),
                        self.label_expression(Some(end)),
                    ];
                    let array = self.array(elements, false);
                    let state = self.state();
                    let trys = self.member(state, "trys");
                    let push = self.method(trys, "push", vec![array]);
                    let statement = self.expression_statement(push);
                    statements.insert(0, statement);
                }
            }
            if mark_end {
                let state = self.state();
                let label = self.member(state, "label");
                let next = self.f.number(&(build.label + 1).to_string());
                let assignment = self.assign(label, next);
                statements.push(self.expression_statement(assignment));
            }
            build.statements = Some(statements);
        }
        let number = self.f.number(&build.label.to_string());
        let statements = self.f.list(build.statements.take().unwrap_or_default());
        build.clauses.push(self.f.make(k::CASE_CLAUSE, &[(F::Expression, number), (F::Statements, statements)]));
    }

    fn enter_label(&mut self, build: &mut Build, at: usize) {
        let labels: Vec<u32> = self
            .body
            .as_ref()
            .map(|b| b.offsets.iter().enumerate().skip(1).filter(|(_, &offset)| offset == at).map(|(label, _)| label as u32).collect())
            .unwrap_or_default();
        for label in labels {
            self.flush_label(build);
            build.labels.entry(build.label).or_default().push(label);
        }
    }

    fn enter_or_leave_block(&mut self, build: &mut Build, at: usize) {
        let Some(body) = self.body.as_ref() else { return };
        while build.block < body.actions.len() && body.actions[build.block].1 <= at {
            let (closing, _, index) = body.actions[build.block];
            match body.blocks[index] {
                Block::Exception { .. } => {
                    if !closing {
                        build.statements.get_or_insert_with(Vec::new);
                        build.exceptions.push(build.exception);
                        build.exception = Some(index);
                    } else {
                        build.exception = build.exceptions.pop().flatten();
                    }
                }
                Block::With { .. } => {
                    if !closing {
                        build.withs.push(index);
                    } else {
                        build.withs.pop();
                    }
                }
                _ => {}
            }
            build.block += 1;
        }
    }

    fn write_operation(&mut self, build: &mut Build, at: usize, operation: Operation, location: Option<(u32, u32)>) {
        self.enter_label(build, at);
        self.enter_or_leave_block(build, at);
        if build.abrupt {
            return;
        }
        build.completion = false;
        match operation {
            Operation::Nop => {}
            Operation::Endfinally => {
                build.abrupt = true;
                let statement = self.instruction_return(7, 0);
                self.write(build, statement);
            }
            Operation::Statement(statement) => self.write(build, statement),
            Operation::Assign(left, right) => {
                let assignment = self.assign(left, right);
                let statement = self.expression_statement(assignment);
                let statement = self.located(statement, location);
                self.write(build, statement);
            }
            Operation::Break(label) => {
                build.abrupt = true;
                let statement = self.write_break(label, location);
                self.write(build, statement);
            }
            Operation::BreakWhenTrue(label, condition) | Operation::BreakWhenFalse(label, condition) => {
                let condition = if matches!(operation, Operation::BreakWhenFalse(..)) {
                    let not = self.f.make(k::PREFIX_UNARY_EXPRESSION, &[(F::Operand, condition)]);
                    self.f.tree.node_mut(not).aux = u32::from(k::EXCLAMATION_TOKEN);
                    self.f.parenthesize_operand(not)
                } else {
                    condition
                };
                let jump = self.write_break(label, location);
                let statement = self.f.make(k::IF_STATEMENT, &[(F::Expression, condition), (F::ThenStatement, jump)]);
                self.f.add_emit_flags(statement, ef::SINGLE_LINE);
                self.write(build, statement);
            }
            Operation::Yield(value) => self.write_return(build, 4, value, location),
            Operation::YieldStar(value) => self.write_return(build, 5, value, location),
            Operation::Return(value) => self.write_return(build, 2, value, location),
            Operation::Throw(value) => {
                build.abrupt = true;
                build.completion = true;
                let statement = self.f.make(k::THROW_STATEMENT, &[(F::Expression, value)]);
                let statement = self.located(statement, location);
                self.write(build, statement);
            }
        }
    }
}

/// `getNonAssignmentOperatorForCompoundAssignment`
fn non_assignment_operator(operator: u16) -> u16 {
    match operator {
        k::PLUS_EQUALS_TOKEN => k::PLUS_TOKEN,
        k::MINUS_EQUALS_TOKEN => k::MINUS_TOKEN,
        k::ASTERISK_EQUALS_TOKEN => k::ASTERISK_TOKEN,
        k::ASTERISK_ASTERISK_EQUALS_TOKEN => k::ASTERISK_ASTERISK_TOKEN,
        k::SLASH_EQUALS_TOKEN => k::SLASH_TOKEN,
        k::PERCENT_EQUALS_TOKEN => k::PERCENT_TOKEN,
        k::LESS_THAN_LESS_THAN_EQUALS_TOKEN => k::LESS_THAN_LESS_THAN_TOKEN,
        k::GREATER_THAN_GREATER_THAN_EQUALS_TOKEN => k::GREATER_THAN_GREATER_THAN_TOKEN,
        k::GREATER_THAN_GREATER_THAN_GREATER_THAN_EQUALS_TOKEN => k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN,
        k::AMPERSAND_EQUALS_TOKEN => k::AMPERSAND_TOKEN,
        k::BAR_EQUALS_TOKEN => k::BAR_TOKEN,
        _ => k::CARET_TOKEN,
    }
}
