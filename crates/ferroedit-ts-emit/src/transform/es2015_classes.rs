//! Classes as functions, for `transformES2015`.

use ferroedit_ts_syntax::ast::{bits, NodeId};
use ferroedit_ts_syntax::chars::skip_trivia;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::super::flatten::Flattener;
use super::super::helpers;
use super::{units, Es2015, CAPTURED_LEXICAL_THIS, CONSTRUCTOR_WITH_SUPER, FUNCTION, LEXICAL_THIS, STATIC_INITIALIZER, TOP_LEVEL};
use crate::factory::{visit_each_child, Visited, Visitor};
use crate::node::{emit as ef, SYNTHESIZED};

/// The `get` and `set` of one name.
pub(super) struct Accessors {
    pub first: NodeId,
    pub get: NodeId,
    pub set: NodeId,
}

impl Es2015<'_> {
    /// `visitTypeScriptClassWrapper`: the function the TypeScript transform wrapped a class
    /// in is made one with the function the class itself becomes.
    pub(super) fn class_wrapper(&mut self, n: NodeId) -> NodeId {
        let arrow = self.child(n, F::Expression);
        let arrow = self.skip_outer(arrow);
        let body = self.child(arrow, F::Body);
        let saved = self.loops.take();
        let mut statements_in = Vec::new();
        for statement in self.elements(body, F::Statements) {
            let original = self.f.original(statement);
            // A static property's assignment runs as a static initializer.
            let is_static = self.kind(original) == k::PROPERTY_DECLARATION && self.has_modifier(original, k::STATIC_KEYWORD);
            let ancestor = is_static.then(|| self.enter(32670, FUNCTION | TOP_LEVEL | STATIC_INITIALIZER));
            match self.visit(statement) {
                Visited::One(e) => statements_in.push(e),
                Visited::Many(e) => statements_in.extend(e),
                Visited::Removed => {}
            }
            if let Some(ancestor) = ancestor {
                self.exit(ancestor, 229376, 0);
            }
        }
        self.loops = saved;
        let declares = |t: &Self, s: NodeId| {
            t.f.tree.kind(s) == k::VARIABLE_STATEMENT && {
                let list = t.f.tree.child(s, F::DeclarationList);
                t.f.tree.elements(list, F::Declarations).first().is_some_and(|&d| t.f.tree.child(d, F::Initializer) != 0)
            }
        };
        let classes: Vec<NodeId> = statements_in.iter().copied().filter(|&s| declares(self, s)).collect();
        let remaining: Vec<NodeId> = statements_in.iter().copied().filter(|&s| !declares(self, s)).collect();
        let Some(&first) = classes.first() else {
            self.unsupported = true;
            return n;
        };
        let list = self.child(first, F::DeclarationList);
        let variable = self.f.tree.elements(list, F::Declarations)[0];
        let initializer = self.child(variable, F::Initializer);
        let inner = self.skip_outer(initializer);
        let mut alias = 0;
        if let Some((_, operator, _)) = self.binary_parts(inner) {
            if operator == k::EQUALS_TOKEN {
                alias = inner;
            } else if operator == k::COMMA_TOKEN {
                let left = self.child(inner, F::Left);
                if self.binary_parts(left).is_some_and(|(_, o, _)| o == k::EQUALS_TOKEN) {
                    alias = left;
                }
            }
        }
        let call = if alias != 0 {
            let right = self.child(alias, F::Right);
            self.skip_outer(right)
        } else {
            inner
        };
        if self.kind(call) != k::CALL_EXPRESSION {
            self.unsupported = true;
            return n;
        }
        let callee = self.child(call, F::Expression);
        let function = self.skip_outer(callee);
        let function_body = self.child(function, F::Body);
        let written = self.elements(function_body, F::Statements);
        let mut start = 0;
        let mut statements = Vec::new();
        if alias != 0 {
            if written.first().is_some_and(|&s| self.kind(s) == k::EXPRESSION_STATEMENT) {
                statements.push(written[0]);
                start += 1;
            }
            statements.push(written[start]);
            start += 1;
            let left = self.child(alias, F::Left);
            let name = self.child(variable, F::Name);
            let name = self.f.clone_node(name);
            let assignment = self.assign(left, name);
            statements.push(self.expression_statement(assignment));
        }
        let mut end = written.len().saturating_sub(1);
        while end > 0 && self.kind(written[end]) != k::RETURN_STATEMENT {
            end -= 1;
        }
        statements.extend_from_slice(&written[start..end]);
        statements.extend_from_slice(&written[end + 1..]);
        let returned = written[end];
        for statement in remaining {
            let keep_inner = self.kind(statement) == k::RETURN_STATEMENT && {
                let value = self.child(returned, F::Expression);
                value != 0 && self.kind(value) != k::IDENTIFIER
            };
            statements.push(if keep_inner { returned } else { statement });
        }
        statements.extend_from_slice(&classes[1..]);
        // The statements are a new list, which has no place in the source.
        let list = self.f.list(statements);
        let new_body = self.f.update(function_body, &[(F::Statements, list)]);
        let new_function = self.f.update(function, &[(F::Body, new_body)]);
        let new_callee = self.restore_outer(callee, new_function);
        let mut result = self.f.update(call, &[(F::Expression, new_callee)]);
        if alias != 0 {
            let right = self.child(alias, F::Right);
            result = self.restore_outer(right, result);
        }
        result = self.restore_outer(initializer, result);
        self.restore_outer(arrow, result)
    }

    /// `restoreOuterExpressions`
    fn restore_outer(&mut self, outer: NodeId, inner: NodeId) -> NodeId {
        // Parentheses that the factory made and nothing hangs on are left out
        // (`isIgnorableParentheses`).
        if self.kind(outer) == k::PARENTHESIZED_EXPRESSION && self.pos(outer) == SYNTHESIZED && self.end(outer) == SYNTHESIZED {
            let bare = self.f.nodes.get(&outer).is_none_or(|e| e.source_map_range.is_none() && e.comment_range.is_none() && e.leading_comments.is_empty() && e.trailing_comments.is_empty());
            if bare {
                let child = self.child(outer, F::Expression);
                return self.restore_outer(child, inner);
            }
        }
        if matches!(self.kind(outer), k::PARENTHESIZED_EXPRESSION | k::PARTIALLY_EMITTED_EXPRESSION) {
            let child = self.child(outer, F::Expression);
            let restored = self.restore_outer(child, inner);
            self.f.update(outer, &[(F::Expression, restored)])
        } else {
            inner
        }
    }

    pub(super) fn class_declaration(&mut self, n: NodeId) -> Visited {
        let name = self.declaration_name(n, ef::LOCAL_NAME | ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
        let value = self.class_to_expression(n);
        let declaration = self.declaration(name, value);
        self.f.set_original(declaration, n);
        let statement = self.variable_statement(vec![declaration]);
        self.f.set_original(statement, n);
        self.f.range_of(statement, n);
        self.start_on_new_line(statement);
        let mut statements = vec![statement];
        if self.has_modifier(n, k::EXPORT_KEYWORD) {
            let export = if self.has_modifier(n, k::DEFAULT_KEYWORD) {
                let name = self.local_name(n);
                self.f.make(k::EXPORT_ASSIGNMENT, &[(F::Expression, name)])
            } else {
                let name = self.local_name(n);
                let specifier = self.f.make(k::EXPORT_SPECIFIER, &[(F::Name, name)]);
                let specifiers = self.f.list(vec![specifier]);
                let exports = self.f.make(k::NAMED_EXPORTS, &[(F::Elements, specifiers)]);
                self.f.make(k::EXPORT_DECLARATION, &[(F::ExportClause, exports)])
            };
            self.f.set_original(export, statement);
            statements.push(export);
        }
        Visited::Many(statements)
    }

    /// The heritage element of `extends`.
    fn extends_element(&self, n: NodeId) -> NodeId {
        for &clause in self.f.tree.elements(n, F::HeritageClauses) {
            if self.f.tree.node(clause).aux == u32::from(k::EXTENDS_KEYWORD) {
                return self.f.tree.elements(clause, F::Types).first().copied().unwrap_or(0);
            }
        }
        0
    }

    pub(super) fn class_to_expression(&mut self, n: NodeId) -> NodeId {
        if self.child(n, F::Name) != 0 {
            self.renames = true;
        }
        let extends = self.extends_element(n);
        let parameters = if extends != 0 {
            let name = self.super_name();
            let parameter = self.f.make(k::PARAMETER, &[(F::Name, name)]);
            self.f.list(vec![parameter])
        } else {
            self.f.list(Vec::new())
        };
        let body = self.class_body(n, extends);
        let function = self.f.make(k::FUNCTION_EXPRESSION, &[(F::Parameters, parameters), (F::Body, body)]);
        let indented = self.f.emit_flags(n) & ef::INDENTED;
        self.f.add_emit_flags(function, indented | ef::REUSE_TEMP_VARIABLE_SCOPE);
        self.f.reuse_temporaries.insert(function);
        let inner = self.f.make(k::PARTIALLY_EMITTED_EXPRESSION, &[(F::Expression, function)]);
        let end = self.end(n);
        self.f.set_range(inner, SYNTHESIZED, end);
        self.f.add_emit_flags(inner, ef::NO_COMMENTS);
        let outer = self.f.make(k::PARTIALLY_EMITTED_EXPRESSION, &[(F::Expression, inner)]);
        let pos = self.pos(n);
        if pos != SYNTHESIZED {
            let start = skip_trivia(self.text, pos as usize) as u32;
            self.f.set_range(outer, SYNTHESIZED, start);
        }
        self.f.add_emit_flags(outer, ef::NO_COMMENTS);
        let arguments = if extends != 0 {
            let expression = self.child(extends, F::Expression);
            vec![self.one(expression)]
        } else {
            Vec::new()
        };
        let call = self.call(outer, arguments);
        let result = self.f.make(k::PARENTHESIZED_EXPRESSION, &[(F::Expression, call)]);
        self.f.info(result).leading_comments.push(units("* @class "));
        result
    }

    fn class_body(&mut self, n: NodeId, extends: NodeId) -> NodeId {
        let mut statements = Vec::new();
        let name = self.internal_name(n);
        self.hoisted.push(Vec::new());
        if extends != 0 {
            let internal = self.internal_name(n);
            let parent = self.super_name();
            self.f.helper(helpers::EXTENDS_PRIORITY, helpers::EXTENDS);
            let callee = self.f.helper_name("__extends");
            let call = self.call(callee, vec![internal, parent]);
            let statement = self.expression_statement(call);
            self.f.range_of(statement, extends);
            statements.push(statement);
        }
        self.constructor(&mut statements, n, name, extends);
        self.class_members(&mut statements, n);
        let (members_pos, members_end) = self.list_range(n, F::Members);
        let closing = if members_end >= 0 { skip_trivia(self.text, members_end as usize) as u32 } else { SYNTHESIZED };
        let returned = self.f.clone_node(name);
        let outer = self.f.make(k::PARTIALLY_EMITTED_EXPRESSION, &[(F::Expression, returned)]);
        if closing != SYNTHESIZED {
            self.f.set_range(outer, SYNTHESIZED, closing + 1);
        }
        self.f.add_emit_flags(outer, ef::NO_COMMENTS);
        let statement = self.return_statement(outer);
        self.f.set_range(statement, closing, SYNTHESIZED);
        self.f.add_emit_flags(statement, ef::NO_COMMENTS | ef::NO_TOKEN_LEADING_SOURCE_MAPS | ef::NO_TOKEN_TRAILING_SOURCE_MAPS);
        statements.push(statement);
        let names = self.hoisted.pop().unwrap_or_default();
        if !names.is_empty() {
            statements = self.f.declare_variables(statements, names);
        }
        let list = self.f.list_at(statements, members_pos, members_end);
        let block = self.block_of(list, true);
        self.f.add_emit_flags(block, ef::NO_COMMENTS);
        block
    }

    fn constructor_of(&self, n: NodeId) -> NodeId {
        self.f
            .tree
            .elements(n, F::Members)
            .iter()
            .copied()
            .find(|&m| self.f.tree.kind(m) == k::CONSTRUCTOR && self.f.tree.child(m, F::Body) != 0)
            .unwrap_or(0)
    }

    fn constructor(&mut self, statements: &mut Vec<NodeId>, n: NodeId, name: NodeId, extends: NodeId) {
        let saved = self.loops.take();
        let ancestor = self.enter(32662, FUNCTION | TOP_LEVEL | 8);
        let constructor = self.constructor_of(n);
        let synthesized = self.synthesized_default_super(constructor, extends != 0);
        let parameters = if constructor != 0 && !synthesized { self.visit_slot(constructor, F::Parameters) } else { self.f.list(Vec::new()) };
        let body = self.constructor_body(constructor, n, extends, synthesized);
        let function = self.f.make(k::FUNCTION_DECLARATION, &[(F::Name, name), (F::Parameters, parameters), (F::Body, body)]);
        // A constructor that the class fields transform made stands where the class does.
        self.f.range_of(function, if constructor != 0 && self.pos(constructor) != SYNTHESIZED { constructor } else { n });
        if extends != 0 {
            self.f.add_emit_flags(function, ef::CAPTURES_THIS);
        }
        statements.push(function);
        self.exit(ancestor, 229376, 0);
        self.loops = saved;
    }

    /// The `super(...arguments)` that the class fields transform writes a constructor with.
    fn synthesized_default_super(&self, constructor: NodeId, extends: bool) -> bool {
        if constructor == 0 || !extends || !self.f.tree.elements(constructor, F::Parameters).is_empty() {
            return false;
        }
        let made = |n: NodeId| self.f.tree.node(n).pos == SYNTHESIZED && self.f.tree.node(n).end == SYNTHESIZED;
        let body = self.f.tree.child(constructor, F::Body);
        let Some(&statement) = self.f.tree.elements(body, F::Statements).first() else { return false };
        if !made(statement) || self.f.tree.kind(statement) != k::EXPRESSION_STATEMENT {
            return false;
        }
        let call = self.f.tree.child(statement, F::Expression);
        if !made(call) || self.f.tree.kind(call) != k::CALL_EXPRESSION {
            return false;
        }
        let target = self.f.tree.child(call, F::Expression);
        if !made(target) || self.f.tree.kind(target) != k::SUPER_KEYWORD {
            return false;
        }
        let arguments = self.f.tree.elements(call, F::Arguments);
        if arguments.len() != 1 || !made(arguments[0]) || self.f.tree.kind(arguments[0]) != k::SPREAD_ELEMENT {
            return false;
        }
        let spread = self.f.tree.child(arguments[0], F::Expression);
        self.f.tree.kind(spread) == k::IDENTIFIER && self.f.tree.text(spread) == units("arguments").as_slice()
    }

    fn contains_super_call(&self, n: NodeId) -> bool {
        let tree = &self.f.tree;
        if tree.kind(n) == k::CALL_EXPRESSION && tree.kind(tree.child(n, F::Expression)) == k::SUPER_KEYWORD {
            return true;
        }
        match tree.kind(n) {
            k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION | k::CONSTRUCTOR => false,
            k::GET_ACCESSOR | k::SET_ACCESSOR | k::METHOD_DECLARATION | k::PROPERTY_DECLARATION => {
                let name = tree.child(n, F::Name);
                tree.kind(name) == k::COMPUTED_PROPERTY_NAME && tree.for_each_child(name, &mut |c| self.contains_super_call(c))
            }
            _ => tree.for_each_child(n, &mut |c| self.contains_super_call(c)),
        }
    }

    /// `_super !== null && _super.apply(this, arguments) || this`
    fn default_super_or_this(&mut self) -> NodeId {
        let parent = self.super_name();
        let null = self.keyword(k::NULL_KEYWORD);
        let exists = self.binary(parent, k::EXCLAMATION_EQUALS_EQUALS_TOKEN, null);
        let parent = self.super_name();
        let this = self.actual_this();
        let arguments = self.f.identifier(&units("arguments"));
        let applied = self.method(parent, "apply", vec![this, arguments]);
        let both = self.binary(exists, k::AMPERSAND_AMPERSAND_TOKEN, applied);
        let this = self.actual_this();
        self.binary(both, k::BAR_BAR_TOKEN, this)
    }

    fn constructor_body(&mut self, constructor: NodeId, class: NodeId, extends: NodeId, synthesized: bool) -> NodeId {
        let derived = extends != 0 && {
            let expression = self.child(extends, F::Expression);
            let expression = self.skip_outer(expression);
            self.kind(expression) != k::NULL_KEYWORD
        };
        if constructor == 0 {
            let mut statements = Vec::new();
            if derived {
                let value = self.default_super_or_this();
                statements.push(self.return_statement(value));
            }
            let (pos, end) = self.list_range(class, F::Members);
            let list = self.f.list_at(statements, pos, end);
            let block = self.block_of(list, true);
            self.f.range_of(block, class);
            self.f.add_emit_flags(block, ef::NO_COMMENTS);
            return block;
        }
        let body = self.child(constructor, F::Body);
        let source = self.elements(body, F::Statements);
        let mut prologue = Vec::new();
        let mut statements = Vec::new();
        self.hoisted.push(Vec::new());
        let at = self.copy_directives(&source, &mut prologue);
        if synthesized || self.contains_super_call(body) {
            self.facts |= CONSTRUCTOR_WITH_SUPER;
        }
        statements.extend(self.visit_all(&source[at..]));
        let replaces_this = derived || self.facts & CONSTRUCTOR_WITH_SUPER != 0;
        let parameters = self.elements(constructor, F::Parameters);
        self.default_values(&mut prologue, &parameters);
        self.rest_parameter(&mut prologue, &parameters, synthesized);
        self.capture_new_target(&mut prologue, constructor);
        // A constructor that the class fields transform made stands where the class does.
        let stands_at = if self.pos(constructor) == SYNTHESIZED { class } else { constructor };
        if replaces_this {
            let this = self.actual_this();
            self.capture_this(&mut prologue, stands_at, this);
        } else {
            self.capture_this_if_needed(&mut prologue, stands_at);
        }
        let names = self.hoisted.pop().unwrap_or_default();
        self.merge_lexical(&mut prologue, names);
        if replaces_this && !self.covered_by_returns(body) {
            let this = self.captured_this_name();
            statements.push(self.return_statement(this));
        }
        prologue.extend(statements);
        let original: Vec<NodeId> = source;
        let simplified = self.simplify_constructor(prologue, &original, synthesized);
        let (pos, end) = self.list_range(body, F::Statements);
        let list = self.f.list_at(simplified, pos, end);
        let block = self.block_of(list, true);
        self.f.range_of(block, body);
        block
    }

    fn covered_by_returns(&self, n: NodeId) -> bool {
        match self.f.tree.kind(n) {
            k::RETURN_STATEMENT => true,
            k::IF_STATEMENT => {
                let other = self.f.tree.child(n, F::ElseStatement);
                other != 0 && self.covered_by_returns(self.f.tree.child(n, F::ThenStatement)) && self.covered_by_returns(other)
            }
            k::BLOCK => self.f.tree.elements(n, F::Statements).last().is_some_and(|&s| self.covered_by_returns(s)),
            _ => false,
        }
    }

    // ---- simplifying a constructor -------------------------------------------------------------

    fn is_captured_this(&self, n: NodeId) -> bool {
        self.captured_this.contains(&n)
    }

    /// `var _this = <initializer>;`, and the initializer.
    fn this_capture(&self, n: NodeId) -> Option<(NodeId, NodeId)> {
        if self.f.tree.kind(n) != k::VARIABLE_STATEMENT {
            return None;
        }
        let list = self.f.tree.child(n, F::DeclarationList);
        let declarations = self.f.tree.elements(list, F::Declarations);
        if declarations.len() != 1 || !self.is_captured_this(self.f.tree.child(declarations[0], F::Name)) {
            return None;
        }
        let initializer = self.f.tree.child(declarations[0], F::Initializer);
        (initializer != 0).then_some((declarations[0], initializer))
    }

    fn binary_parts(&self, n: NodeId) -> Option<(NodeId, u16, NodeId)> {
        (self.f.tree.kind(n) == k::BINARY_EXPRESSION)
            .then(|| (self.f.tree.child(n, F::Left), self.f.tree.kind(self.f.tree.child(n, F::OperatorToken)), self.f.tree.child(n, F::Right)))
    }

    fn this_assignment(&self, n: NodeId) -> Option<NodeId> {
        self.binary_parts(n).and_then(|(left, operator, right)| (operator == k::EQUALS_TOKEN && self.is_captured_this(left)).then_some(right))
    }

    /// `_super.call(this, …)` or `_super.apply(this, …)`
    fn is_transformed_super_call(&self, n: NodeId) -> bool {
        let tree = &self.f.tree;
        if tree.kind(n) != k::CALL_EXPRESSION {
            return false;
        }
        let callee = tree.child(n, F::Expression);
        if tree.kind(callee) != k::PROPERTY_ACCESS_EXPRESSION || !self.synthetic_super.contains(&tree.child(callee, F::Expression)) {
            return false;
        }
        let name = tree.text(tree.child(callee, F::Name));
        (name == units("call").as_slice() || name == units("apply").as_slice())
            && tree.elements(n, F::Arguments).first().is_some_and(|&a| tree.kind(a) == k::THIS_KEYWORD)
    }

    fn is_super_call_like(&self, n: NodeId) -> bool {
        let with_fallback = |t: &Self, n: NodeId| {
            t.binary_parts(n).is_some_and(|(left, operator, right)| operator == k::BAR_BAR_TOKEN && t.f.tree.kind(right) == k::THIS_KEYWORD && t.is_transformed_super_call(left))
        };
        let implicit = |t: &Self, n: NodeId| {
            t.binary_parts(n).is_some_and(|(left, operator, right)| {
                operator == k::AMPERSAND_AMPERSAND_TOKEN
                    && t.binary_parts(left).is_some_and(|(a, op, b)| op == k::EXCLAMATION_EQUALS_EQUALS_TOKEN && t.synthetic_super.contains(&a) && t.f.tree.kind(b) == k::NULL_KEYWORD)
                    && t.is_transformed_super_call(right)
                    && t.f.tree.text(t.f.tree.child(t.f.tree.child(right, F::Expression), F::Name)) == units("apply").as_slice()
            })
        };
        let implicit_fallback =
            |t: &Self, n: NodeId| t.binary_parts(n).is_some_and(|(left, operator, right)| operator == k::BAR_BAR_TOKEN && t.f.tree.kind(right) == k::THIS_KEYWORD && implicit(t, left));
        self.is_transformed_super_call(n)
            || with_fallback(self, n)
            || self.this_assignment(n).is_some_and(|r| with_fallback(self, r))
            || implicit(self, n)
            || implicit_fallback(self, n)
            || self.this_assignment(n).is_some_and(|r| implicit_fallback(self, r))
    }

    /// Whether the statement is a `super(…)` call, as written in the source.
    fn is_super_call_statement(&self, mut n: NodeId) -> bool {
        let tree = &self.f.tree;
        if tree.kind(n) != k::EXPRESSION_STATEMENT {
            return false;
        }
        n = tree.child(n, F::Expression);
        let n = self.skip_outer(n);
        tree.kind(n) == k::CALL_EXPRESSION && tree.kind(tree.child(n, F::Expression)) == k::SUPER_KEYWORD
    }

    /// Whether `super` is only ever called by statements of the constructor's own.
    fn super_only_in_calls(&self, statements: &[NodeId]) -> bool {
        statements.iter().all(|&s| !self.contains_lexical_super(s) || self.is_super_call_statement(s))
    }

    fn simplify_constructor(&mut self, mut statements: Vec<NodeId>, original: &[NodeId], synthesized: bool) -> Vec<NodeId> {
        let input = statements.clone();
        statements = self.inline_super_in_this_capture(statements);
        statements = self.inline_super_return(statements, original);
        if statements != input {
            statements = self.elide_unused_this_capture(statements, original);
        }
        if synthesized {
            statements = statements.into_iter().map(|s| self.check_super_presence(s)).collect();
        }
        statements
    }

    fn inline_super_in_this_capture(&mut self, statements: Vec<NodeId>) -> Vec<NodeId> {
        for i in 0..statements.len().saturating_sub(1) {
            let statement = statements[i];
            let Some((declaration, initializer)) = self.this_capture(statement) else { continue };
            if self.kind(initializer) != k::THIS_KEYWORD {
                continue;
            }
            let mut at = i + 1;
            while at < statements.len() {
                let next = statements[at];
                if self.kind(next) == k::EXPRESSION_STATEMENT {
                    let expression = self.child(next, F::Expression);
                    let expression = self.skip_outer(expression);
                    if self.is_super_call_like(expression) {
                        break;
                    }
                }
                let uninitialized = self.kind(next) == k::VARIABLE_STATEMENT && {
                    let list = self.child(next, F::DeclarationList);
                    self.f.tree.elements(list, F::Declarations).iter().all(|&d| {
                        self.f.tree.kind(self.f.tree.child(d, F::Name)) == k::IDENTIFIER && self.f.tree.child(d, F::Initializer) == 0
                    })
                };
                if uninitialized {
                    at += 1;
                    continue;
                }
                return statements;
            }
            if at >= statements.len() {
                return statements;
            }
            let following = statements[at];
            let mut expression = self.child(following, F::Expression);
            if let Some(right) = self.this_assignment(expression) {
                expression = right;
            }
            let new_declaration = self.f.update(declaration, &[(F::Initializer, expression)]);
            let list = self.child(statement, F::DeclarationList);
            let declarations = self.f.list(vec![new_declaration]);
            let new_list = self.f.update(list, &[(F::Declarations, declarations)]);
            let new_statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, new_list)]);
            self.f.set_original(new_statement, following);
            self.f.range_of(new_statement, following);
            let mut out = statements[..i].to_vec();
            out.extend_from_slice(&statements[i + 1..at]);
            out.push(new_statement);
            out.extend_from_slice(&statements[at + 1..]);
            return out;
        }
        statements
    }

    fn inline_super_return(&mut self, statements: Vec<NodeId>, original: &[NodeId]) -> Vec<NodeId> {
        if !self.super_only_in_calls(original) {
            return statements;
        }
        let can_elide = !original.iter().any(|&s| self.contains_lexical_this(s)) && self.facts & (LEXICAL_THIS | CAPTURED_LEXICAL_THIS) == 0;
        for i in (1..statements.len()).rev() {
            let statement = statements[i];
            if self.kind(statement) != k::RETURN_STATEMENT {
                continue;
            }
            let returned = self.child(statement, F::Expression);
            if returned == 0 || !self.is_captured_this(returned) {
                continue;
            }
            let preceding = statements[i - 1];
            let mut expression = 0;
            if self.kind(preceding) == k::EXPRESSION_STATEMENT && {
                let inner = self.child(preceding, F::Expression);
                let inner = self.skip_outer(inner);
                self.this_assignment(inner).is_some_and(|r| {
                    self.binary_parts(r).is_some_and(|(left, operator, right)| operator == k::BAR_BAR_TOKEN && self.f.tree.kind(right) == k::THIS_KEYWORD && self.is_transformed_super_call(left))
                })
            } {
                expression = self.child(preceding, F::Expression);
            } else if can_elide {
                if let Some((_, initializer)) = self.this_capture(preceding) {
                    let inner = self.skip_outer(initializer);
                    if self.is_super_call_like(inner) {
                        let this = self.captured_this_name();
                        expression = self.assign(this, initializer);
                    }
                }
            }
            if expression == 0 {
                break;
            }
            let new = self.return_statement(expression);
            self.f.set_original(new, preceding);
            self.f.range_of(new, preceding);
            let mut out = statements[..i - 1].to_vec();
            out.push(new);
            out.extend_from_slice(&statements[i + 1..]);
            return out;
        }
        statements
    }

    fn elide_unused_this_capture(&mut self, statements: Vec<NodeId>, original: &[NodeId]) -> Vec<NodeId> {
        if original.iter().any(|&s| self.contains_lexical_this(s)) || self.facts & (LEXICAL_THIS | CAPTURED_LEXICAL_THIS) != 0 {
            return statements;
        }
        if !self.super_only_in_calls(original) {
            return statements;
        }
        let mut out = Vec::new();
        for statement in statements {
            let new = self.elide_in(statement);
            if new != 0 {
                out.push(new);
            }
        }
        out
    }

    fn elide_in(&mut self, n: NodeId) -> NodeId {
        if let Some((_, initializer)) = self.this_capture(n) {
            if self.kind(initializer) == k::THIS_KEYWORD {
                return 0;
            }
        } else if let Some(right) = self.this_assignment(n) {
            let new = self.f.make(k::PARTIALLY_EMITTED_EXPRESSION, &[(F::Expression, right)]);
            self.f.range_of(new, n);
            return new;
        }
        match self.kind(n) {
            k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION | k::CONSTRUCTOR | k::CLASS_STATIC_BLOCK_DECLARATION => n,
            k::GET_ACCESSOR | k::SET_ACCESSOR | k::METHOD_DECLARATION | k::PROPERTY_DECLARATION => n,
            _ => {
                let mut walker = Walker { t: self, check: false };
                visit_each_child(&mut walker, n)
            }
        }
    }

    fn check_super_presence(&mut self, n: NodeId) -> NodeId {
        if self.is_transformed_super_call(n) {
            let arguments = self.elements(n, F::Arguments);
            if arguments.len() == 2 && self.kind(arguments[1]) == k::IDENTIFIER && self.f.tree.text(arguments[1]) == units("arguments").as_slice() {
                let parent = self.super_name();
                let null = self.keyword(k::NULL_KEYWORD);
                let exists = self.binary(parent, k::EXCLAMATION_EQUALS_EQUALS_TOKEN, null);
                return self.binary(exists, k::AMPERSAND_AMPERSAND_TOKEN, n);
            }
        }
        match self.kind(n) {
            k::ARROW_FUNCTION | k::FUNCTION_EXPRESSION | k::FUNCTION_DECLARATION | k::CONSTRUCTOR | k::CLASS_STATIC_BLOCK_DECLARATION => n,
            k::GET_ACCESSOR | k::SET_ACCESSOR | k::METHOD_DECLARATION | k::PROPERTY_DECLARATION => n,
            _ => {
                let mut walker = Walker { t: self, check: true };
                visit_each_child(&mut walker, n)
            }
        }
    }

    // ---- members -------------------------------------------------------------------------------

    fn member_prefix(&mut self, class: NodeId, member: NodeId) -> NodeId {
        let name = self.internal_name(class);
        if self.has_modifier(member, k::STATIC_KEYWORD) {
            name
        } else {
            self.member(name, "prototype")
        }
    }

    /// The text a property name stands for, where it names one property.
    fn property_key(&self, name: NodeId) -> Option<Vec<u16>> {
        match self.f.tree.kind(name) {
            k::IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL | k::PRIVATE_IDENTIFIER => Some(self.f.tree.text(name).to_vec()),
            k::COMPUTED_PROPERTY_NAME => {
                let expression = self.f.tree.child(name, F::Expression);
                matches!(self.f.tree.kind(expression), k::STRING_LITERAL | k::NUMERIC_LITERAL).then(|| self.f.tree.text(expression).to_vec())
            }
            _ => None,
        }
    }

    pub(super) fn accessors(&self, members: &[NodeId], member: NodeId) -> Accessors {
        let key = self.property_key(self.f.tree.child(member, F::Name));
        let is_static = self.has_modifier(member, k::STATIC_KEYWORD);
        let mut out = Accessors { first: 0, get: 0, set: 0 };
        for &other in members {
            let kind = self.f.tree.kind(other);
            if !matches!(kind, k::GET_ACCESSOR | k::SET_ACCESSOR) {
                continue;
            }
            let same = other == member
                || key.is_some() && self.has_modifier(other, k::STATIC_KEYWORD) == is_static && self.property_key(self.f.tree.child(other, F::Name)) == key;
            if !same {
                continue;
            }
            if out.first == 0 {
                out.first = other;
            }
            if kind == k::GET_ACCESSOR && out.get == 0 {
                out.get = other;
            }
            if kind == k::SET_ACCESSOR && out.set == 0 {
                out.set = other;
            }
        }
        out
    }

    fn class_members(&mut self, statements: &mut Vec<NodeId>, class: NodeId) {
        let members = self.elements(class, F::Members);
        for &member in &members {
            match self.kind(member) {
                k::SEMICOLON_CLASS_ELEMENT => {
                    let empty = self.f.make(k::EMPTY_STATEMENT, &[]);
                    self.f.range_of(empty, member);
                    statements.push(empty);
                }
                k::METHOD_DECLARATION => {
                    let receiver = self.member_prefix(class, member);
                    statements.push(self.class_method(receiver, member, class));
                }
                k::GET_ACCESSOR | k::SET_ACCESSOR => {
                    let accessors = self.accessors(&members, member);
                    if member == accessors.first {
                        let receiver = self.member_prefix(class, member);
                        let expression = self.accessors_to_expression(receiver, &accessors, class, false);
                        let statement = self.expression_statement(expression);
                        self.f.add_emit_flags(statement, ef::NO_COMMENTS);
                        let range = (self.pos(accessors.first), self.end(accessors.first));
                        let mapped = self.f.nodes.get(&accessors.first).and_then(|e| e.source_map_range).unwrap_or(range);
                        self.f.info(statement).source_map_range = Some(mapped);
                        statements.push(statement);
                    }
                }
                _ => {}
            }
        }
    }

    fn class_method(&mut self, receiver: NodeId, member: NodeId, container: NodeId) -> NodeId {
        let range = (self.pos(member), self.end(member));
        let function = self.to_function_expression(member, Some(range), 0, container);
        let written = self.child(member, F::Name);
        let name = self.one(written);
        let expression = if self.options.use_define_for_class_fields && self.kind(name) != k::PRIVATE_IDENTIFIER {
            let key = match self.kind(name) {
                k::COMPUTED_PROPERTY_NAME => self.child(name, F::Expression),
                k::IDENTIFIER => {
                    let text = self.f.id_text(name);
                    let string = self.f.string(&text);
                    self.f.range_of(string, name);
                    string
                }
                _ => name,
            };
            let mut properties = Vec::new();
            for (property, value) in [("enumerable", k::FALSE_KEYWORD), ("configurable", k::TRUE_KEYWORD), ("writable", k::TRUE_KEYWORD)] {
                let property = self.f.identifier(&units(property));
                let value = self.keyword(value);
                properties.push(self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, property), (F::Initializer, value)]));
            }
            let value = self.f.identifier(&units("value"));
            properties.push(self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, value), (F::Initializer, function)]));
            let descriptor = self.object_of(properties);
            let object = self.f.identifier(&units("Object"));
            self.method(object, "defineProperty", vec![receiver, key, descriptor])
        } else {
            let location = (self.pos(written), self.end(written));
            let target = self.member_access(receiver, name, Some(location));
            self.assign(target, function)
        };
        self.f.add_emit_flags(function, ef::NO_COMMENTS);
        // Where the member is mapped to, which is past its decorators where it had some.
        let mapped = self.f.nodes.get(&member).and_then(|e| e.source_map_range).unwrap_or(range);
        self.f.info(function).source_map_range = Some(mapped);
        let statement = self.expression_statement(expression);
        self.f.range_of(statement, member);
        self.f.set_original(statement, member);
        if range.0 != SYNTHESIZED {
            self.f.info(statement).comment_range = Some(range);
        }
        self.f.add_emit_flags(statement, ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
        statement
    }

    /// An object literal on lines of its own.
    fn object_of(&mut self, properties: Vec<NodeId>) -> NodeId {
        let properties = self.f.list(properties);
        let object = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)]);
        self.f.tree.node_mut(object).bits |= bits::MULTI_LINE;
        object
    }

    /// `Object.defineProperty(receiver, name, { get: …, set: …, … })`
    pub(super) fn accessors_to_expression(&mut self, receiver: NodeId, accessors: &Accessors, container: NodeId, new_line: bool) -> NodeId {
        let target = self.f.clone_node(receiver);
        self.f.range_of(target, receiver);
        self.f.add_emit_flags(target, ef::NO_COMMENTS | ef::NO_TRAILING_SOURCE_MAP);
        let written = self.child(accessors.first, F::Name);
        let written_range = (self.pos(written), self.end(written));
        self.f.info(target).source_map_range = Some(written_range);
        let name = self.one(written);
        let key = match self.kind(name) {
            k::IDENTIFIER => {
                let text = self.f.id_text(name);
                let string = self.f.string(&text);
                self.f.range_of(string, name);
                string
            }
            k::COMPUTED_PROPERTY_NAME => self.child(name, F::Expression),
            _ => {
                let clone = self.f.clone_node(name);
                self.f.range_of(clone, name);
                clone
            }
        };
        self.f.add_emit_flags(key, ef::NO_COMMENTS | ef::NO_LEADING_SOURCE_MAP);
        self.f.info(key).source_map_range = Some(written_range);
        let mut properties = Vec::new();
        for (member, word) in [(accessors.get, "get"), (accessors.set, "set")] {
            if member == 0 {
                continue;
            }
            let function = self.to_function_expression(member, None, 0, container);
            let range = (self.pos(member), self.end(member));
            let mapped = self.f.nodes.get(&member).and_then(|e| e.source_map_range).unwrap_or(range);
            self.f.info(function).source_map_range = Some(mapped);
            self.f.add_emit_flags(function, ef::NO_LEADING_COMMENTS);
            let word = self.f.identifier(&units(word));
            let property = self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, word), (F::Initializer, function)]);
            if range.0 != SYNTHESIZED {
                self.f.info(property).comment_range = Some(range);
            }
            properties.push(property);
        }
        let enumerable = self.f.identifier(&units("enumerable"));
        let value = self.keyword(if accessors.get != 0 || accessors.set != 0 { k::FALSE_KEYWORD } else { k::TRUE_KEYWORD });
        properties.push(self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, enumerable), (F::Initializer, value)]));
        let configurable = self.f.identifier(&units("configurable"));
        let value = self.keyword(k::TRUE_KEYWORD);
        properties.push(self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, configurable), (F::Initializer, value)]));
        let descriptor = self.object_of(properties);
        let object = self.f.identifier(&units("Object"));
        let call = self.method(object, "defineProperty", vec![target, key, descriptor]);
        if new_line {
            self.start_on_new_line(call);
        }
        call
    }
}

/// One of the two walks over a finished constructor body.
struct Walker<'a, 'b> {
    t: &'a mut Es2015<'b>,
    check: bool,
}

impl Visitor for Walker<'_, '_> {
    fn factory(&mut self) -> &mut crate::factory::Factory {
        self.t.f
    }

    fn visit(&mut self, n: NodeId) -> Visited {
        let new = if self.check { self.t.check_super_presence(n) } else { self.t.elide_in(n) };
        if new == 0 {
            Visited::Removed
        } else {
            Visited::One(new)
        }
    }
}
