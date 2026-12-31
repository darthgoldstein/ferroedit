//! Object rest before ES2018: `flattenDestructuringBinding` and `flattenDestructuringAssignment`,
//! and where `transformES2018` calls them.

use ferroedit_ts_syntax::ast::{bits, flags, NodeId};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::Down;
use crate::factory::{visit_each_child, Visited};
use crate::node::emit as ef;
use crate::factory::Factory;
use crate::transform::flatten::Flattener;

impl Flattener for Down<'_> {
    fn f(&self) -> &Factory {
        self.f
    }

    fn fm(&mut self) -> &mut Factory {
        self.f
    }

    fn visit_one(&mut self, n: NodeId) -> NodeId {
        self.one(n)
    }

    fn flatten_temporary(&mut self, declare: bool) -> NodeId {
        self.temporary(declare)
    }

    fn declare_temporary(&mut self, name: NodeId) {
        if let Some(scope) = self.hoisted.last_mut() {
            scope.push(name);
        }
    }

    fn flatten_assign(&mut self, target: NodeId, value: NodeId, location: NodeId, original: NodeId) -> NodeId {
        let target = self.one(target);
        let assignment = self.ranged_assign(target, value, location);
        if original != 0 {
            self.f.set_original(assignment, original);
        }
        assignment
    }
}

impl Down<'_> {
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
                        return Visited::One(self.flatten_assignment(n, false, needs_value));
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
