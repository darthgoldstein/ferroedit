//! Async generators and `for await` before ES2018 (`transformES2018`).

use ferroedit_ts_syntax::ast::{bits, flags, NodeId};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::Down;
use crate::factory::{visit_each_child, Visited};
use crate::node::emit as ef;
use crate::transform::helpers::{ASYNC_DELEGATOR, ASYNC_GENERATOR, ASYNC_VALUES, AWAIT};

impl Down<'_> {
    /// `__await(value)`
    fn await_helper(&mut self, value: NodeId) -> NodeId {
        self.f.helper_at(self.place, AWAIT);
        let callee = self.f.helper_name("__await");
        self.call(callee, vec![value])
    }

    fn helper_of(&mut self, text: &'static str, name: &str, value: NodeId) -> NodeId {
        self.f.helper_at(self.place, text);
        let callee = self.f.helper_name(name);
        self.call(callee, vec![value])
    }

    fn yield_of(&mut self, expression: NodeId) -> NodeId {
        self.f.make(k::YIELD_EXPRESSION, &[(F::Expression, expression)])
    }

    /// `await value`, or `yield __await(value)` where the function became a generator.
    fn downlevel_await(&mut self, value: NodeId) -> NodeId {
        if self.in_generator {
            let value = self.await_helper(value);
            self.yield_of(value)
        } else {
            self.f.make(k::AWAIT_EXPRESSION, &[(F::Expression, value)])
        }
    }

    fn at(&mut self, node: NodeId, from: NodeId) -> NodeId {
        self.f.range_of(node, from);
        self.f.set_original(node, from);
        node
    }

    /// The expression of `n`, visited, or `void 0`.
    fn value_of(&mut self, n: NodeId) -> NodeId {
        let expression = self.child(n, F::Expression);
        if expression != 0 { self.one(expression) } else { self.void_zero() }
    }

    /// The async generator and `for await` pass.
    pub(super) fn async_iteration(&mut self, n: NodeId) -> Visited {
        if matches!(self.kind(n), k::AWAIT_EXPRESSION | k::YIELD_EXPRESSION | k::RETURN_STATEMENT | k::FOR_OF_STATEMENT) {
            self.place = self.f.tree.node(n).pos;
        }
        match self.kind(n) {
            k::AWAIT_EXPRESSION if self.in_generator => {
                let value = self.value_of(n);
                let node = self.downlevel_await(value);
                return Visited::One(self.at(node, n));
            }
            k::YIELD_EXPRESSION if self.in_generator => {
                let node = if self.child(n, F::AsteriskToken) != 0 {
                    let expression = self.child(n, F::Expression);
                    let value = self.value_of(n);
                    let values = self.helper_of(ASYNC_VALUES, "__asyncValues", value);
                    self.f.range_of(values, expression);
                    self.f.helper_at(self.place, AWAIT);
                    let delegator = self.helper_of(ASYNC_DELEGATOR, "__asyncDelegator", values);
                    self.f.range_of(delegator, expression);
                    let star = self.child(n, F::AsteriskToken);
                    let inner = self.f.make(k::YIELD_EXPRESSION, &[(F::AsteriskToken, star), (F::Expression, delegator)]);
                    let inner = self.at(inner, n);
                    let awaited = self.await_helper(inner);
                    self.yield_of(awaited)
                } else {
                    let value = self.value_of(n);
                    let awaited = self.downlevel_await(value);
                    self.yield_of(awaited)
                };
                return Visited::One(self.at(node, n));
            }
            k::RETURN_STATEMENT if self.in_generator => {
                let value = self.value_of(n);
                let awaited = self.downlevel_await(value);
                return Visited::One(self.f.update(n, &[(F::Expression, awaited)]));
            }
            k::FOR_OF_STATEMENT => {
                if self.child(n, F::AwaitModifier) != 0 {
                    return self.for_await(n, 0);
                }
                let was = std::mem::replace(&mut self.in_for_of, true);
                let new = visit_each_child(self, n);
                self.in_for_of = was;
                return Visited::One(new);
            }
            k::LABELED_STATEMENT => {
                // The label goes back on the loop that is written inside the `try`.
                let statement = self.child(n, F::Statement);
                if self.kind(statement) == k::FOR_OF_STATEMENT && self.child(statement, F::AwaitModifier) != 0 {
                    return self.for_await(statement, n);
                }
            }
            k::CLASS_DECLARATION | k::CLASS_EXPRESSION => {
                let was = std::mem::replace(&mut self.in_for_of, false);
                let access = self.super_access.take();
                let new = visit_each_child(self, n);
                self.super_access = access;
                self.in_for_of = was;
                return Visited::One(new);
            }
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::CALL_EXPRESSION if self.super_access.is_some() => {
                return Visited::One(self.super_expression(n));
            }
            _ => {}
        }
        Visited::One(visit_each_child(self, n))
    }

    fn unique(&mut self, base: &str) -> (NodeId, String) {
        let text = self.f.unique_name(base);
        let name = String::from_utf16_lossy(&text);
        (self.f.identifier(&text), name)
    }

    fn hoisted_temporary(&mut self) -> NodeId {
        self.temporary(true)
    }

    fn single_line_block(&mut self, statement: NodeId) -> NodeId {
        let list = self.f.list(vec![statement]);
        let block = self.f.make(k::BLOCK, &[(F::Statements, list)]);
        self.f.add_emit_flags(block, ef::SINGLE_LINE);
        block
    }

    fn multi_line_block(&mut self, statements: Vec<NodeId>) -> NodeId {
        let list = self.f.list(statements);
        let block = self.f.make(k::BLOCK, &[(F::Statements, list)]);
        self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
        block
    }

    fn expression_statement(&mut self, expression: NodeId) -> NodeId {
        self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, expression)])
    }

    fn member(&mut self, object: NodeId, name: &str) -> NodeId {
        let name = self.identifier(name);
        self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)])
    }

    fn not(&mut self, operand: NodeId) -> NodeId {
        let node = self.f.make(k::PREFIX_UNARY_EXPRESSION, &[(F::Operand, operand)]);
        self.f.tree.node_mut(node).aux = u32::from(k::EXCLAMATION_TOKEN);
        node
    }

    fn declaration(&mut self, name: NodeId, value: NodeId) -> NodeId {
        self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name), (F::Initializer, value)])
    }

    /// `for await (const x of y)` as a `for` over `__asyncValues(y)` that closes the iterator.
    fn for_await(&mut self, n: NodeId, label: NodeId) -> Visited {
        let written = self.child(n, F::Expression);
        let expression = self.one(written);
        self.place = self.f.tree.node(n).pos;
        let identifier = (self.kind(expression) == k::IDENTIFIER).then(|| String::from_utf16_lossy(self.f.tree.text(expression)));
        let (iterator, result) = match &identifier {
            Some(base) => {
                let (iterator, name) = self.unique(base);
                let (result, _) = self.unique(&name);
                (iterator, result)
            }
            None => (self.temporary(false), self.temporary(false)),
        };
        let non_user = self.temporary(false);
        let done = self.hoisted_temporary();
        let (error, error_name) = self.unique("e");
        let (caught, _) = self.unique(&error_name);
        let close = self.temporary(false);
        let values = self.helper_of(ASYNC_VALUES, "__asyncValues", expression);
        self.f.range_of(values, written);
        let next = self.member(iterator, "next");
        let next = self.call(next, Vec::new());
        let get_done = self.member(result, "done");
        let get_value = self.member(result, "value");
        let call_name = self.identifier("call");
        let call_return = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, close), (F::Name, call_name)]);
        let call_return = self.call(call_return, vec![iterator]);
        if let Some(scope) = self.hoisted.last_mut() {
            scope.push(error);
            scope.push(close);
        }
        let initializer = if self.in_for_of {
            let nothing = self.void_zero();
            let reset = self.assign(error, nothing);
            self.binary(reset, k::COMMA_TOKEN, values)
        } else {
            values
        };
        let yes = self.f.token(k::TRUE_KEYWORD);
        let first = self.declaration(non_user, yes);
        let second = self.declaration(iterator, initializer);
        self.f.range_of(second, written);
        let third = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, result)]);
        let declarations = self.f.list(vec![first, second, third]);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        self.f.range_of(list, written);
        let awaited = self.downlevel_await(next);
        let step = self.assign(result, awaited);
        let finished = self.assign(done, get_done);
        let condition = self.binary(step, k::COMMA_TOKEN, finished);
        let pending = self.not(done);
        let condition = self.binary(condition, k::COMMA_TOKEN, pending);
        let yes = self.f.token(k::TRUE_KEYWORD);
        let increment = self.assign(non_user, yes);
        let body = self.for_await_body(n, get_value, non_user);
        let loop_ = self.f.make(k::FOR_STATEMENT, &[(F::Initializer, list), (F::Condition, condition), (F::Incrementor, increment), (F::Statement, body)]);
        self.f.range_of(loop_, n);
        self.f.add_emit_flags(loop_, ef::NO_TOKEN_TRAILING_SOURCE_MAPS);
        self.f.set_original(loop_, n);
        let labelled = if label != 0 {
            let name = self.child(label, F::Label);
            self.f.make(k::LABELED_STATEMENT, &[(F::Label, name), (F::Statement, loop_)])
        } else {
            loop_
        };
        // `catch (e_1_1) { e_1 = { error: e_1_1 }; }`
        let key = self.identifier("error");
        let property = self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, key), (F::Initializer, caught)]);
        let properties = self.f.list(vec![property]);
        let record = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)]);
        let assignment = self.assign(error, record);
        let statement = self.expression_statement(assignment);
        let block = self.single_line_block(statement);
        let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, caught)]);
        let catch = self.f.make(k::CATCH_CLAUSE, &[(F::VariableDeclaration, declaration), (F::Block, block)]);
        // `if (!_d && !_a && (_b = y_1.return)) await _b.call(y_1);`
        let unfinished = self.not(non_user);
        let pending = self.not(done);
        let test = self.binary(unfinished, k::AMPERSAND_AMPERSAND_TOKEN, pending);
        let method = self.member(iterator, "return");
        let method = self.assign(close, method);
        let test = self.binary(test, k::AMPERSAND_AMPERSAND_TOKEN, method);
        let awaited = self.downlevel_await(call_return);
        let then = self.expression_statement(awaited);
        let check = self.f.make(k::IF_STATEMENT, &[(F::Expression, test), (F::ThenStatement, then)]);
        self.f.add_emit_flags(check, ef::SINGLE_LINE);
        let try_block = self.multi_line_block(vec![check]);
        let thrown = self.member(error, "error");
        let throw = self.f.make(k::THROW_STATEMENT, &[(F::Expression, thrown)]);
        let rethrow = self.f.make(k::IF_STATEMENT, &[(F::Expression, error), (F::ThenStatement, throw)]);
        self.f.add_emit_flags(rethrow, ef::SINGLE_LINE);
        let finally = self.single_line_block(rethrow);
        let inner = self.f.make(k::TRY_STATEMENT, &[(F::TryBlock, try_block), (F::FinallyBlock, finally)]);
        let finally = self.multi_line_block(vec![inner]);
        let outer = self.multi_line_block(vec![labelled]);
        let statement = self.f.make(k::TRY_STATEMENT, &[(F::TryBlock, outer), (F::CatchClause, catch), (F::FinallyBlock, finally)]);
        Visited::One(statement)
    }

    /// The body of the loop: the value is read, bound as written, and then the body's own
    /// statements follow (`convertForOfStatementHead`).
    fn for_await_body(&mut self, n: NodeId, value: NodeId, non_user: NodeId) -> NodeId {
        let written = self.child(n, F::Expression);
        let temporary = self.hoisted_temporary();
        let assignment = self.assign(temporary, value);
        let first = self.expression_statement(assignment);
        self.f.info(first).source_map_range = Some((self.f.tree.node(written).pos, self.f.tree.node(written).end));
        let no = self.f.token(k::FALSE_KEYWORD);
        let assignment = self.assign(non_user, no);
        let second = self.expression_statement(assignment);
        self.f.info(second).source_map_range = Some((self.f.tree.node(written).pos, self.f.tree.node(written).end));
        let initializer = self.child(n, F::Initializer);
        let binding = if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
            let declaration = self.f.tree.elements(initializer, F::Declarations).first().copied().unwrap_or_default();
            let updated = self.f.update(declaration, &[(F::Initializer, temporary)]);
            let declarations = self.f.list(vec![updated]);
            let list = self.f.update(initializer, &[(F::Declarations, declarations)]);
            let statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)]);
            self.f.range_of(statement, initializer);
            statement
        } else {
            let assignment = self.assign(initializer, temporary);
            self.f.range_of(assignment, initializer);
            let statement = self.expression_statement(assignment);
            self.f.range_of(statement, initializer);
            statement
        };
        let binding = self.one(binding);
        let mut statements = vec![first, second, binding];
        let body = self.child(n, F::Statement);
        let was = std::mem::replace(&mut self.in_for_of, true);
        let body = self.one(body);
        self.in_for_of = was;
        let mut location = (-1, -1);
        let mut block_location = 0;
        if self.kind(body) == k::BLOCK {
            statements.extend(self.elements(body, F::Statements));
            location = self.f.tree.list(body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
            block_location = body;
        } else {
            statements.push(body);
        }
        let slot = self.f.list_at(statements, location.0, location.1);
        let block = self.f.make(k::BLOCK, &[(F::Statements, slot)]);
        self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
        if block_location != 0 {
            self.f.range_of(block, block_location);
        }
        block
    }

    /// `async function* f() {}` as a function that returns `__asyncGenerator(…)`. `n` has had
    /// its children visited.
    pub(super) fn async_generator(&mut self, n: NodeId, original: NodeId) -> NodeId {
        let simple = self.f.tree.elements(original, F::Parameters).iter().all(|&p| {
            self.kind(self.child(p, F::Name)) == k::IDENTIFIER && self.child(p, F::Initializer) == 0
        });
        let body = self.child(n, F::Body);
        let star = self.f.token(k::ASTERISK_TOKEN);
        let (outer, inner) = if simple {
            (None, self.f.list(Vec::new()))
        } else {
            let (outer, _) = self.outer_parameters(n, false);
            let range = self.f.tree.list(n, F::Parameters).map_or((-1, -1), |l| (l.pos, l.end));
            let inner = self.elements(n, F::Parameters);
            (Some(outer), self.f.list_at(inner, range.0, range.1))
        };
        let name = self.child(original, F::Name);
        let name = if name != 0 && self.kind(name) == k::IDENTIFIER {
            let base = String::from_utf16_lossy(self.f.tree.text(name));
            self.unique(&base).0
        } else {
            0
        };
        let mut fields = vec![(F::AsteriskToken, star), (F::Parameters, inner), (F::Body, body)];
        if name != 0 {
            fields.push((F::Name, name));
        }
        let generator = self.f.make(k::FUNCTION_EXPRESSION, &fields);
        self.f.reuse_temporaries.insert(generator);
        let end = self.f.tree.node(original).end;
        self.f.helper_at(end, AWAIT);
        self.f.helper_at(end, ASYNC_GENERATOR);
        let callee = self.f.helper_name("__asyncGenerator");
        let this = self.f.token(k::THIS_KEYWORD);
        let arguments = self.identifier("arguments");
        let call = self.call(callee, vec![this, arguments, generator]);
        let statement = self.f.make(k::RETURN_STATEMENT, &[(F::Expression, call)]);
        let list = self.f.list(vec![statement]);
        let block = self.f.update(body, &[(F::Statements, list)]);
        let modifiers: Vec<NodeId> = self.elements(n, F::Modifiers).into_iter().filter(|&m| self.kind(m) != k::ASYNC_KEYWORD).collect();
        let modifiers = if modifiers.is_empty() { 0 } else { self.f.list(modifiers) };
        let mut changes = vec![(F::Modifiers, modifiers), (F::AsteriskToken, 0), (F::Body, block)];
        if let Some(outer) = outer {
            changes.push((F::Parameters, outer));
        }
        self.f.update(n, &changes)
    }

    pub(super) fn is_async_generator(&self, n: NodeId) -> bool {
        self.has_modifier(n, k::ASYNC_KEYWORD) && self.child(n, F::AsteriskToken) != 0 && self.f.tree.flags(n) & flags::AMBIENT == 0
    }
}
