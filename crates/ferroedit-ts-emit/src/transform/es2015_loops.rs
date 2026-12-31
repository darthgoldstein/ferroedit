//! Loops for `transformES2015`: `for`-`of`, and the bodies that become functions because what
//! they declare is captured.

use ferroedit_ts_syntax::ast::{bits, flags, NodeId};
use ferroedit_ts_syntax::hash::HashMap;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::super::flatten::Flattener;
use super::super::helpers;
use super::{units, Es2015, ASYNC_FUNCTION_BODY, FOR_IN_OR_OF_STATEMENT, FOR_STATEMENT, ITERATION_STATEMENT};
use crate::factory::{NameKind, Visited, Visitor};
use crate::node::emit as ef;

/// `Jump`
pub(super) const BREAK: u32 = 2;
pub(super) const CONTINUE: u32 = 4;
pub(super) const RETURN: u32 = 8;

/// `ITERATION_CONTAINER`
const ITERATION_CONTAINER: u32 = 1024;

/// `LoopOutParameterFlags`
const OUT_BODY: u32 = 1;
const OUT_INITIALIZER: u32 = 2;

#[derive(Clone)]
struct OutParameter {
    flags: u32,
    original: NodeId,
    out: usize,
}

/// `ConvertedLoopState`
#[derive(Default)]
pub(crate) struct LoopState {
    pub labels: Option<HashMap<Vec<u16>, bool>>,
    pub allowed_jumps: u32,
    pub non_local_jumps: u32,
    breaks: Vec<(Vec<u16>, Vec<u16>)>,
    continues: Vec<(Vec<u16>, Vec<u16>)>,
    pub arguments_name: Option<usize>,
    pub this_name: Option<usize>,
    pub contains_lexical_this: bool,
    hoisted: Option<Vec<NodeId>>,
    parameters: Vec<NodeId>,
    out_parameters: Vec<OutParameter>,
    condition: Option<usize>,
}

/// A function made of a part of a loop.
struct LoopFunction {
    name: usize,
    contains_yield: bool,
    declaration: NodeId,
}

fn set_jump(table: &mut Vec<(Vec<u16>, Vec<u16>)>, label: Vec<u16>, marker: Vec<u16>) {
    match table.iter_mut().find(|(l, _)| *l == label) {
        Some(entry) => entry.1 = marker,
        None => table.push((label, marker)),
    }
}

impl Es2015<'_> {
    pub(super) fn break_or_continue(&mut self, n: NodeId) -> NodeId {
        let Some(state) = self.loops.as_ref() else { return self.each(n) };
        let is_break = self.kind(n) == k::BREAK_STATEMENT;
        let jump = if is_break { BREAK } else { CONTINUE };
        let label = self.child(n, F::Label);
        let text = if label != 0 { self.f.id_text(label) } else { Vec::new() };
        let usable = if label != 0 {
            state.labels.as_ref().is_some_and(|l| l.get(&text).copied().unwrap_or(false))
        } else {
            state.allowed_jumps & jump != 0
        };
        if usable {
            return self.each(n);
        }
        let marker = if label == 0 {
            let state = self.loops.as_mut().unwrap();
            state.non_local_jumps |= jump;
            units(if is_break { "break" } else { "continue" })
        } else {
            let marker = [units(if is_break { "break-" } else { "continue-" }), text.clone()].concat();
            let state = self.loops.as_mut().unwrap();
            set_jump(if is_break { &mut state.breaks } else { &mut state.continues }, text, marker.clone());
            marker
        };
        let mut returned = self.f.string(&marker);
        let outs = self.loops.as_ref().unwrap().out_parameters.clone();
        if !outs.is_empty() {
            let mut expression = 0;
            for out in &outs {
                let copy = self.copy_out(out, true);
                expression = if expression == 0 { copy } else { self.comma(expression, copy) };
            }
            returned = self.comma(expression, returned);
        }
        self.return_statement(returned)
    }

    /// A name of the loop written once more, where it was.
    fn written_again(&mut self, name: NodeId) -> NodeId {
        let clone = self.f.clone_node(name);
        self.f.range_of(clone, name);
        clone
    }

    /// `copyOutParameter`
    fn copy_out(&mut self, out: &OutParameter, to_out: bool) -> NodeId {
        let original = self.written_again(out.original);
        let copy = self.named(out.out);
        if to_out {
            self.assign(copy, original)
        } else {
            self.assign(original, copy)
        }
    }

    fn copy_out_parameters(&mut self, outs: &[OutParameter], part: u32, to_out: bool, statements: &mut Vec<NodeId>) {
        for out in outs {
            if out.flags & part != 0 {
                let copy = self.copy_out(out, to_out);
                statements.push(self.expression_statement(copy));
            }
        }
    }

    pub(super) fn hoist_in_loop(&mut self, name: NodeId) {
        match self.kind(name) {
            k::IDENTIFIER => {
                if let Some(state) = self.loops.as_mut() {
                    state.hoisted.get_or_insert_with(Vec::new).push(name);
                }
            }
            _ => {
                for element in self.elements_of(name) {
                    if self.kind(element) != k::OMITTED_EXPRESSION {
                        let name = self.child(element, F::Name);
                        self.hoist_in_loop(name);
                    }
                }
            }
        }
    }

    pub(super) fn labeled_statement(&mut self, n: NodeId) -> Visited {
        if let Some(state) = self.loops.as_mut() {
            if state.labels.is_none() {
                state.labels = Some(HashMap::default());
            }
        }
        let mut current = n;
        loop {
            self.set_label(current, true);
            let statement = self.child(current, F::Statement);
            if self.kind(statement) != k::LABELED_STATEMENT {
                break;
            }
            current = statement;
        }
        let statement = self.child(current, F::Statement);
        if matches!(self.kind(statement), k::DO_STATEMENT | k::WHILE_STATEMENT | k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT) {
            return self.iteration(statement, n);
        }
        let visited = self.one(statement);
        let visited = if visited == 0 {
            let empty = self.f.make(k::EMPTY_STATEMENT, &[]);
            self.f.range_of(empty, statement);
            empty
        } else {
            visited
        };
        let restored = self.restore_label(visited, n);
        self.reset_labels(n);
        Visited::One(restored)
    }

    fn set_label(&mut self, labeled: NodeId, value: bool) {
        let label = self.child(labeled, F::Label);
        let text = self.f.id_text(label);
        if let Some(labels) = self.loops.as_mut().and_then(|s| s.labels.as_mut()) {
            labels.insert(text, value);
        }
    }

    fn reset_labels(&mut self, outermost: NodeId) {
        if outermost != 0 {
            self.set_label(outermost, false);
        }
    }

    /// `restoreEnclosingLabel`
    fn restore_label(&mut self, n: NodeId, outermost: NodeId) -> NodeId {
        if outermost == 0 {
            return n;
        }
        let inner = self.child(outermost, F::Statement);
        let statement = if self.kind(inner) == k::LABELED_STATEMENT { self.restore_label(n, inner) } else { n };
        self.f.update(outermost, &[(F::Statement, statement)])
    }

    fn flag_of(&mut self, n: NodeId, flag: u32) -> bool {
        let original = self.f.original(n);
        original < self.f.parsed && self.resolver.has_node_check_flag(original, flag)
    }

    pub(super) fn iteration(&mut self, n: NodeId, outermost: NodeId) -> Visited {
        let (exclude, include) = match self.kind(n) {
            k::DO_STATEMENT | k::WHILE_STATEMENT => (0, ITERATION_STATEMENT | ITERATION_CONTAINER),
            k::FOR_STATEMENT => (5056, ITERATION_STATEMENT | FOR_STATEMENT | ITERATION_CONTAINER),
            _ => (3008, ITERATION_STATEMENT | FOR_IN_OR_OF_STATEMENT | ITERATION_CONTAINER),
        };
        let ancestor = self.enter(exclude, include);
        let result = self.convert_iteration(n, outermost, ancestor);
        self.exit(ancestor, 0, 0);
        result
    }

    fn part_converted(&mut self, n: NodeId, field: F) -> bool {
        let part = self.child(n, field);
        part != 0 && self.flag_of(part, 8192)
    }

    fn lifted(&mut self, n: NodeId) -> NodeId {
        self.statement(n)
    }

    fn convert_iteration(&mut self, n: NodeId, outermost: NodeId, ancestor: u32) -> Visited {
        let kind = self.kind(n);
        let convert_initializer = kind == k::FOR_STATEMENT && self.part_converted(n, F::Initializer);
        let convert_body = self.flag_of(n, 4096);
        if !convert_initializer && !convert_body {
            let saved = self.loops.as_mut().map(|state| std::mem::replace(&mut state.allowed_jumps, BREAK | CONTINUE));
            let result = if kind == k::FOR_OF_STATEMENT {
                self.for_of(n, outermost, None, ancestor)
            } else {
                let visited = if kind == k::FOR_STATEMENT { self.each_of_for(n) } else { self.each(n) };
                let restored = self.restore_label(visited, outermost);
                if self.loops.is_some() {
                    self.reset_labels(outermost);
                }
                restored
            };
            if let (Some(state), Some(saved)) = (self.loops.as_mut(), saved) {
                state.allowed_jumps = saved;
            }
            return Visited::One(result);
        }
        let current = self.loop_state(n);
        let outer = self.loops.replace(Box::new(current));
        let initializer_function = convert_initializer.then(|| self.initializer_function(n));
        let body_function = convert_body.then(|| self.body_function(n, outer.is_some()));
        let mut state = std::mem::replace(&mut self.loops, outer).unwrap_or_default();
        let mut statements = Vec::new();
        if let Some(function) = &initializer_function {
            statements.push(function.declaration);
        }
        // The call is made against the state of the loop, and may add to the one outside it.
        let body = body_function.map(|function| {
            let call = self.call_loop(function.name, &mut state, function.contains_yield);
            (function, call)
        });
        if let Some((function, _)) = &body {
            statements.push(function.declaration);
        }
        self.extra_declarations(&mut statements, &mut state);
        if let Some(function) = &initializer_function {
            let call = self.call_of(function.name, Vec::new(), function.contains_yield);
            statements.push(self.expression_statement(call));
        }
        let initializer_part = initializer_function.as_ref().map(|_| {
            let outs = state.out_parameters.clone();
            let mut declarations = Vec::new();
            for out in &outs {
                let name = self.written_again(out.original);
                let value = self.named(out.out);
                declarations.push(self.declaration(name, value));
            }
            self.declaration_list(declarations)
        });
        let result = match body {
            Some((_, call)) if kind == k::FOR_OF_STATEMENT => self.for_of(n, outermost, Some(call), ancestor),
            Some((_, call)) => {
                let block = self.block(call, true);
                let copy = self.loop_of(n, initializer_part, block);
                let restored = self.restore_label(copy, outermost);
                if self.loops.is_some() {
                    self.reset_labels(outermost);
                }
                restored
            }
            None => {
                let statement = self.child(n, F::Statement);
                let statement = self.lifted(statement);
                let copy = self.loop_of(n, initializer_part, statement);
                let restored = self.restore_label(copy, outermost);
                if self.loops.is_some() {
                    self.reset_labels(outermost);
                }
                restored
            }
        };
        statements.push(result);
        Visited::Many(statements)
    }

    fn each_of_for(&mut self, n: NodeId) -> NodeId {
        let initializer = self.child(n, F::Initializer);
        let initializer = self.one_with(initializer, true);
        let condition = self.child(n, F::Condition);
        let condition = self.one(condition);
        let incrementor = self.child(n, F::Incrementor);
        let incrementor = self.one_with(incrementor, true);
        let statement = self.child(n, F::Statement);
        let statement = self.lifted(statement);
        self.f.update(n, &[(F::Initializer, initializer), (F::Condition, condition), (F::Incrementor, incrementor), (F::Statement, statement)])
    }

    /// `convertIterationStatementCore`, for all but `for`-`of`.
    fn loop_of(&mut self, n: NodeId, initializer_part: Option<NodeId>, body: NodeId) -> NodeId {
        match self.kind(n) {
            k::FOR_STATEMENT => {
                let convert_condition = self.part_converted(n, F::Condition);
                let convert_incrementor = convert_condition || self.part_converted(n, F::Incrementor);
                let initializer = initializer_part.unwrap_or_else(|| self.child(n, F::Initializer));
                let initializer = self.one_with(initializer, true);
                let condition = if convert_condition { 0 } else { self.child(n, F::Condition) };
                let condition = self.one(condition);
                let incrementor = if convert_incrementor { 0 } else { self.child(n, F::Incrementor) };
                let incrementor = self.one_with(incrementor, true);
                self.f.update(n, &[(F::Initializer, initializer), (F::Condition, condition), (F::Incrementor, incrementor), (F::Statement, body)])
            }
            k::FOR_IN_STATEMENT => {
                let initializer = self.child(n, F::Initializer);
                let initializer = self.one(initializer);
                let expression = self.child(n, F::Expression);
                let expression = self.one(expression);
                self.f.update(n, &[(F::Initializer, initializer), (F::Expression, expression), (F::Statement, body)])
            }
            _ => {
                let expression = self.child(n, F::Expression);
                let expression = self.one(expression);
                self.f.update(n, &[(F::Expression, expression), (F::Statement, body)])
            }
        }
    }

    fn loop_state(&mut self, n: NodeId) -> LoopState {
        let mut state = LoopState::default();
        let initializer = if matches!(self.kind(n), k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT) {
            let initializer = self.child(n, F::Initializer);
            if initializer != 0 && self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
                initializer
            } else {
                0
            }
        } else {
            0
        };
        if initializer != 0 && self.f.tree.flags(initializer) & flags::BLOCK_SCOPED != 0 {
            let in_head = self.kind(n) == k::FOR_STATEMENT
                && (self.part_converted(n, F::Initializer) || self.part_converted(n, F::Condition) || self.part_converted(n, F::Incrementor));
            for declaration in self.elements(initializer, F::Declarations) {
                self.loop_variable_declaration(n, declaration, &mut state, in_head);
            }
        }
        if let Some(outer) = &self.loops {
            state.arguments_name = outer.arguments_name;
            state.this_name = outer.this_name;
            state.hoisted = outer.hoisted.clone();
        }
        state
    }

    fn loop_variable_declaration(&mut self, container: NodeId, declaration: NodeId, state: &mut LoopState, in_head: bool) {
        let name = self.child(declaration, F::Name);
        if self.is_pattern(name) {
            for element in self.elements_of(name) {
                if self.kind(element) != k::OMITTED_EXPRESSION {
                    self.loop_variable_declaration(container, element, state, in_head);
                }
            }
            return;
        }
        let written = self.written_again(name);
        let parameter = self.f.make(k::PARAMETER, &[(F::Name, written)]);
        state.parameters.push(parameter);
        let needs_out = self.flag_of(declaration, 65536);
        if !needs_out && !in_head {
            return;
        }
        let base = format!("out_{}", String::from_utf16_lossy(&self.f.id_text(name)));
        let out = self.f.named(&base, NameKind::Numbered);
        let mut out_flags = if needs_out { OUT_BODY } else { 0 };
        if self.kind(container) == k::FOR_STATEMENT {
            let original = self.f.original(declaration);
            for (field, flag) in [(F::Initializer, OUT_INITIALIZER), (F::Condition, OUT_BODY), (F::Incrementor, OUT_BODY)] {
                let part = self.child(container, field);
                if part == 0 {
                    continue;
                }
                let part = self.f.original(part);
                if part < self.f.parsed && original < self.f.parsed && self.resolver.is_binding_captured_by_node(part, original) {
                    out_flags |= flag;
                }
            }
        }
        state.out_parameters.push(OutParameter { flags: out_flags, original: name, out });
    }

    fn extra_declarations(&mut self, statements: &mut Vec<NodeId>, state: &mut LoopState) {
        let mut declarations = Vec::new();
        if let Some(id) = state.arguments_name {
            match self.loops.as_mut() {
                Some(outer) => outer.arguments_name = Some(id),
                None => {
                    let name = self.named(id);
                    let value = self.f.identifier(&units("arguments"));
                    declarations.push(self.declaration(name, value));
                }
            }
        }
        if let Some(id) = state.this_name {
            match self.loops.as_mut() {
                Some(outer) => outer.this_name = Some(id),
                None => {
                    let name = self.named(id);
                    let value = self.f.identifier(&units("this"));
                    declarations.push(self.declaration(name, value));
                }
            }
        }
        if let Some(hoisted) = state.hoisted.take() {
            match self.loops.as_mut() {
                Some(outer) => outer.hoisted = Some(hoisted),
                None => {
                    for identifier in hoisted {
                        declarations.push(self.declaration(identifier, 0));
                    }
                }
            }
        }
        for out in state.out_parameters.clone() {
            let name = self.named(out.out);
            declarations.push(self.declaration(name, 0));
        }
        if let Some(id) = state.condition {
            let name = self.named(id);
            let value = self.keyword(k::FALSE_KEYWORD);
            declarations.push(self.declaration(name, value));
        }
        if !declarations.is_empty() {
            statements.push(self.variable_statement(declarations));
        }
    }

    /// `var name = function (…) { … };` for a part of a loop.
    fn function_statement(&mut self, name: usize, function: NodeId) -> NodeId {
        let written = self.named(name);
        let declaration = self.declaration(written, function);
        let list = self.declaration_list(vec![declaration]);
        self.f.add_emit_flags(list, ef::NO_HOISTING);
        self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)])
    }

    fn call_of(&mut self, name: usize, arguments: Vec<NodeId>, contains_yield: bool) -> NodeId {
        let callee = self.named(name);
        let call = self.call(callee, arguments);
        if !contains_yield {
            return call;
        }
        self.f.add_emit_flags(call, ef::ITERATOR);
        let asterisk = self.f.token(k::ASTERISK_TOKEN);
        self.f.make(k::YIELD_EXPRESSION, &[(F::AsteriskToken, asterisk), (F::Expression, call)])
    }

    fn initializer_function(&mut self, n: NodeId) -> LoopFunction {
        let name = self.unique("_loop_init");
        let initializer = self.child(n, F::Initializer);
        let contains_yield = self.contains_yield(initializer);
        let mut emit = 0;
        if self.loops.as_ref().is_some_and(|s| s.contains_lexical_this) {
            emit |= ef::CAPTURES_THIS;
        }
        if contains_yield && self.facts & ASYNC_FUNCTION_BODY != 0 {
            emit |= ef::ASYNC_FUNCTION_BODY;
        }
        let mut statements = vec![self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, initializer)])];
        let outs = self.loops.as_ref().map(|s| s.out_parameters.clone()).unwrap_or_default();
        self.copy_out_parameters(&outs, OUT_INITIALIZER, true, &mut statements);
        let block = self.block(statements, true);
        let block = self.one(block);
        let asterisk = if contains_yield { self.f.token(k::ASTERISK_TOKEN) } else { 0 };
        let parameters = self.f.list(Vec::new());
        let function = self.f.make(k::FUNCTION_EXPRESSION, &[(F::AsteriskToken, asterisk), (F::Parameters, parameters), (F::Body, block)]);
        self.f.add_emit_flags(function, emit);
        let declaration = self.function_statement(name, function);
        LoopFunction { name, contains_yield, declaration }
    }

    fn body_function(&mut self, n: NodeId, _nested: bool) -> LoopFunction {
        let name = self.unique("_loop");
        self.hoisted.push(Vec::new());
        let source = self.child(n, F::Statement);
        let statement = self.lifted(source);
        let names = self.hoisted.pop().unwrap_or_default();
        let mut statements = Vec::new();
        let convert_condition = self.part_converted(n, F::Condition);
        if self.kind(n) == k::FOR_STATEMENT && (convert_condition || self.part_converted(n, F::Incrementor)) {
            let id = self.unique("inc");
            if let Some(state) = self.loops.as_mut() {
                state.condition = Some(id);
            }
            let incrementor = self.child(n, F::Incrementor);
            let test = self.named(id);
            let target = self.named(id);
            let value = self.keyword(k::TRUE_KEYWORD);
            let set = self.assign(target, value);
            let set = self.expression_statement(set);
            let check = if incrementor != 0 {
                let incrementor = self.one(incrementor);
                let run = self.expression_statement(incrementor);
                self.f.make(k::IF_STATEMENT, &[(F::Expression, test), (F::ThenStatement, run), (F::ElseStatement, set)])
            } else {
                let negated = self.not(test);
                self.f.make(k::IF_STATEMENT, &[(F::Expression, negated), (F::ThenStatement, set)])
            };
            statements.push(check);
            if convert_condition {
                let condition = self.child(n, F::Condition);
                let condition = self.one(condition);
                let negated = self.not(condition);
                let jump = self.f.make(k::BREAK_STATEMENT, &[]);
                let jump = self.one(jump);
                statements.push(self.f.make(k::IF_STATEMENT, &[(F::Expression, negated), (F::ThenStatement, jump)]));
            }
        }
        let is_block = self.kind(statement) == k::BLOCK;
        if is_block {
            statements.extend(self.elements(statement, F::Statements));
        } else {
            statements.push(statement);
        }
        let outs = self.loops.as_ref().map(|s| s.out_parameters.clone()).unwrap_or_default();
        self.copy_out_parameters(&outs, OUT_BODY, true, &mut statements);
        if !names.is_empty() {
            statements = self.f.declare_variables(statements, names);
        }
        let body = self.block(statements, true);
        if is_block {
            self.f.set_original(body, statement);
        }
        let contains_yield = self.contains_yield(source);
        let mut emit = ef::REUSE_TEMP_VARIABLE_SCOPE;
        if self.loops.as_ref().is_some_and(|s| s.contains_lexical_this) {
            emit |= ef::CAPTURES_THIS;
        }
        if contains_yield && self.facts & ASYNC_FUNCTION_BODY != 0 {
            emit |= ef::ASYNC_FUNCTION_BODY;
        }
        let asterisk = if contains_yield { self.f.token(k::ASTERISK_TOKEN) } else { 0 };
        let parameters = self.loops.as_ref().map(|s| s.parameters.clone()).unwrap_or_default();
        let parameters = self.f.list(parameters);
        let function = self.f.make(k::FUNCTION_EXPRESSION, &[(F::AsteriskToken, asterisk), (F::Parameters, parameters), (F::Body, body)]);
        self.f.add_emit_flags(function, emit);
        self.f.reuse_temporaries.insert(function);
        let declaration = self.function_statement(name, function);
        LoopFunction { name, contains_yield, declaration }
    }

    fn not(&mut self, operand: NodeId) -> NodeId {
        let not = self.f.make(k::PREFIX_UNARY_EXPRESSION, &[(F::Operand, operand)]);
        self.f.tree.node_mut(not).aux = u32::from(k::EXCLAMATION_TOKEN);
        self.f.parenthesize_operand(not)
    }

    /// `generateCallToConvertedLoop`: the statements the loop body is replaced with. The
    /// loop outside is where `self.loops` is.
    fn call_loop(&mut self, name: usize, state: &mut LoopState, contains_yield: bool) -> Vec<NodeId> {
        let mut statements = Vec::new();
        let simple = state.non_local_jumps & !CONTINUE == 0 && state.breaks.is_empty() && state.continues.is_empty();
        let arguments: Vec<NodeId> = state
            .parameters
            .clone()
            .iter()
            .map(|&p| {
                let name = self.child(p, F::Name);
                self.written_again(name)
            })
            .collect();
        let call = self.call_of(name, arguments, contains_yield);
        let outs = state.out_parameters.clone();
        if simple {
            statements.push(self.expression_statement(call));
            self.copy_out_parameters(&outs, OUT_BODY, false, &mut statements);
            return statements;
        }
        let result = self.unique("state");
        let declared = self.named(result);
        let declaration = self.declaration(declared, call);
        statements.push(self.variable_statement(vec![declaration]));
        self.copy_out_parameters(&outs, OUT_BODY, false, &mut statements);
        if state.non_local_jumps & RETURN != 0 {
            let returned = if let Some(outer) = self.loops.as_mut() {
                outer.non_local_jumps |= RETURN;
                let value = self.named(result);
                self.return_statement(value)
            } else {
                let value = self.named(result);
                let value = self.member(value, "value");
                self.return_statement(value)
            };
            let read = self.named(result);
            let type_of = self.f.make(k::TYPE_OF_EXPRESSION, &[(F::Expression, read)]);
            let object = self.string_of("object");
            let test = self.binary(type_of, k::EQUALS_EQUALS_EQUALS_TOKEN, object);
            statements.push(self.f.make(k::IF_STATEMENT, &[(F::Expression, test), (F::ThenStatement, returned)]));
        }
        if state.non_local_jumps & BREAK != 0 {
            let read = self.named(result);
            let word = self.string_of("break");
            let test = self.binary(read, k::EQUALS_EQUALS_EQUALS_TOKEN, word);
            let jump = self.f.make(k::BREAK_STATEMENT, &[]);
            statements.push(self.f.make(k::IF_STATEMENT, &[(F::Expression, test), (F::ThenStatement, jump)]));
        }
        if !state.breaks.is_empty() || !state.continues.is_empty() {
            let mut clauses = Vec::new();
            let breaks = state.breaks.clone();
            let continues = state.continues.clone();
            self.labeled_jumps(&breaks, true, result, &mut clauses);
            self.labeled_jumps(&continues, false, result, &mut clauses);
            let clauses = self.f.list(clauses);
            let block = self.f.make(k::CASE_BLOCK, &[(F::Clauses, clauses)]);
            let read = self.named(result);
            statements.push(self.f.make(k::SWITCH_STATEMENT, &[(F::Expression, read), (F::CaseBlock, block)]));
        }
        statements
    }

    fn labeled_jumps(&mut self, table: &[(Vec<u16>, Vec<u16>)], is_break: bool, result: usize, clauses: &mut Vec<NodeId>) {
        for (label, marker) in table {
            let here = match &self.loops {
                None => true,
                Some(outer) => outer.labels.as_ref().is_some_and(|l| l.get(label).copied().unwrap_or(false)),
            };
            let statement = if here {
                let name = self.f.identifier(label);
                self.f.make(if is_break { k::BREAK_STATEMENT } else { k::CONTINUE_STATEMENT }, &[(F::Label, name)])
            } else {
                let outer = self.loops.as_mut().unwrap();
                set_jump(if is_break { &mut outer.breaks } else { &mut outer.continues }, label.clone(), marker.clone());
                let value = self.named(result);
                self.return_statement(value)
            };
            let value = self.f.string(marker);
            let statements = self.f.list(vec![statement]);
            clauses.push(self.f.make(k::CASE_CLAUSE, &[(F::Expression, value), (F::Statements, statements)]));
        }
    }

    // ---- for-of ------------------------------------------------------------------------------

    fn for_of(&mut self, n: NodeId, outermost: NodeId, converted: Option<Vec<NodeId>>, ancestor: u32) -> NodeId {
        if self.options.downlevel_iteration {
            self.for_of_iterable(n, outermost, converted, ancestor)
        } else {
            self.for_of_array(n, outermost, converted)
        }
    }

    /// What binds the value of a turn, ahead of the body.
    fn for_of_head(&mut self, n: NodeId, value: NodeId, converted: Option<Vec<NodeId>>) -> NodeId {
        let mut statements = Vec::new();
        let initializer = self.child(n, F::Initializer);
        if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
            if self.f.tree.flags(initializer) & flags::BLOCK_SCOPED != 0 {
                self.renames = true;
            }
            let first = self.f.tree.elements(initializer, F::Declarations).first().copied().unwrap_or(0);
            let name = if first != 0 { self.child(first, F::Name) } else { 0 };
            if first != 0 && self.is_pattern(name) {
                let declarations = self.flatten_binding(first, value, true, false, false);
                let pos = self.pos(declarations[0]);
                let end = self.end(declarations[declarations.len() - 1]);
                let list = self.declaration_list(declarations);
                self.f.range_of(list, initializer);
                self.f.set_original(list, initializer);
                self.f.info(list).source_map_range = Some((pos, end));
                statements.push(self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)]));
            } else {
                let name = if first != 0 { name } else { self.temporary(false) };
                let declaration = self.declaration(name, value);
                let list = self.declaration_list(vec![declaration]);
                let pos = self.pos(initializer);
                let end = self.end(initializer);
                self.f.set_range(list, crate::node::SYNTHESIZED, end);
                self.f.set_original(list, initializer);
                let statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)]);
                self.f.set_range(statement, pos, crate::node::SYNTHESIZED);
                statements.push(statement);
            }
        } else {
            let assignment = self.assign(initializer, value);
            let left = self.child(assignment, F::Left);
            if matches!(self.kind(left), k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION) {
                let expression = self.flatten_assignment(assignment, true, false);
                statements.push(self.expression_statement(expression));
            } else {
                let end = self.end(initializer);
                self.f.set_range(assignment, crate::node::SYNTHESIZED, end);
                let visited = self.one(assignment);
                let statement = self.expression_statement(visited);
                let pos = self.pos(initializer);
                self.f.set_range(statement, pos, crate::node::SYNTHESIZED);
                statements.push(statement);
            }
        }
        match converted {
            Some(body) => {
                statements.extend(body);
                self.synthetic_block(statements)
            }
            None => {
                let source = self.child(n, F::Statement);
                let statement = self.lifted(source);
                if self.kind(statement) == k::BLOCK {
                    let (pos, end) = self.list_range(statement, F::Statements);
                    statements.extend(self.elements(statement, F::Statements));
                    let list = self.f.list_at(statements, pos, end);
                    self.f.update(statement, &[(F::Statements, list)])
                } else {
                    statements.push(statement);
                    self.synthetic_block(statements)
                }
            }
        }
    }

    fn synthetic_block(&mut self, statements: Vec<NodeId>) -> NodeId {
        let block = self.block(statements, true);
        self.f.add_emit_flags(block, ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP | ef::NO_TOKEN_LEADING_SOURCE_MAPS | ef::NO_TOKEN_TRAILING_SOURCE_MAPS);
        block
    }

    fn set_statement_range(&mut self, n: NodeId, from: NodeId) {
        self.f.range_of(n, from);
    }

    fn for_of_array(&mut self, n: NodeId, outermost: NodeId, converted: Option<Vec<NodeId>>) -> NodeId {
        let written = self.child(n, F::Expression);
        let expression = self.one(written);
        let counter = self.f.loop_variable();
        let rhs = if self.kind(expression) == k::IDENTIFIER && !self.f.is_temporary(expression) {
            self.generated_for(expression)
        } else {
            self.temporary(false)
        };
        self.f.add_emit_flags(expression, ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
        let (pos, end) = (self.pos(written), self.end(written));
        let zero = self.number(0);
        let first = self.declaration(counter, zero);
        self.f.set_range(first, crate::node::SYNTHESIZED, end);
        let second = self.declaration(rhs, expression);
        self.f.set_range(second, pos, end);
        let list = self.declaration_list(vec![first, second]);
        self.f.set_range(list, pos, end);
        self.f.add_emit_flags(list, ef::NO_HOISTING);
        let length = self.member(rhs, "length");
        let condition = self.binary(counter, k::LESS_THAN_TOKEN, length);
        self.f.set_range(condition, pos, end);
        let incrementor = self.f.make(k::POSTFIX_UNARY_EXPRESSION, &[(F::Operand, counter)]);
        self.f.tree.node_mut(incrementor).aux = u32::from(k::PLUS_PLUS_TOKEN);
        self.f.set_range(incrementor, pos, end);
        let value = self.element(rhs, counter);
        let body = self.for_of_head(n, value, converted);
        let statement = self.f.make(k::FOR_STATEMENT, &[(F::Initializer, list), (F::Condition, condition), (F::Incrementor, incrementor), (F::Statement, body)]);
        self.set_statement_range(statement, n);
        self.f.add_emit_flags(statement, ef::NO_TOKEN_TRAILING_SOURCE_MAPS);
        let restored = self.restore_label(statement, outermost);
        if self.loops.is_some() {
            self.reset_labels(outermost);
        }
        restored
    }

    fn for_of_iterable(&mut self, n: NodeId, outermost: NodeId, converted: Option<Vec<NodeId>>, ancestor: u32) -> NodeId {
        let written = self.child(n, F::Expression);
        let expression = self.one(written);
        let named = self.kind(expression) == k::IDENTIFIER && !self.f.is_temporary(expression);
        let (iterator, result) = if named {
            let first = self.node_name_id(expression);
            let second = self.f.named("", NameKind::Again(first));
            (self.named(first), self.named(second))
        } else {
            (self.temporary(false), self.temporary(false))
        };
        let error = self.unique("e");
        let catch = self.f.named("", NameKind::Again(error));
        let return_method = self.temporary(false);
        let values = self.helper(helpers::VALUES, "__values", vec![expression]);
        let (pos, end) = (self.pos(written), self.end(written));
        self.f.set_range(values, pos, end);
        let next_name = self.f.identifier(&units("next"));
        let next_access = self.property(iterator, next_name);
        let no_arguments = Vec::new();
        let next = self.call(next_access, no_arguments);
        let error_record = self.named(error);
        self.hoist(error_record);
        self.hoist(return_method);
        let initial = if ancestor & ITERATION_CONTAINER != 0 {
            let error_record = self.named(error);
            let nothing = self.void_zero();
            let reset = self.assign(error_record, nothing);
            self.inline_all(vec![reset, values])
        } else {
            values
        };
        let first = self.declaration(iterator, initial);
        self.f.set_range(first, pos, end);
        let second = self.declaration(result, next);
        let list = self.declaration_list(vec![first, second]);
        self.f.set_range(list, pos, end);
        self.f.add_emit_flags(list, ef::NO_HOISTING);
        let done = self.member(result, "done");
        let condition = self.not(done);
        let advance = self.assign(result, next);
        let value = self.member(result, "value");
        let body = self.for_of_head(n, value, converted);
        let statement = self.f.make(k::FOR_STATEMENT, &[(F::Initializer, list), (F::Condition, condition), (F::Incrementor, advance), (F::Statement, body)]);
        self.set_statement_range(statement, n);
        self.f.add_emit_flags(statement, ef::NO_TOKEN_TRAILING_SOURCE_MAPS);
        let restored = self.restore_label(statement, outermost);
        if self.loops.is_some() {
            self.reset_labels(outermost);
        }
        let try_block = self.block(vec![restored], false);
        // `catch (e_1_1) { e_1 = { error: e_1_1 }; }`
        let caught = self.named(catch);
        let variable = self.declaration(caught, 0);
        let record = self.named(error);
        let error_name = self.f.identifier(&units("error"));
        let caught = self.named(catch);
        let property = self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, error_name), (F::Initializer, caught)]);
        let properties = self.f.list(vec![property]);
        let object = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)]);
        let store = self.assign(record, object);
        let store = self.expression_statement(store);
        let catch_block = self.block(vec![store], false);
        self.f.add_emit_flags(catch_block, ef::SINGLE_LINE);
        let clause = self.f.make(k::CATCH_CLAUSE, &[(F::VariableDeclaration, variable), (F::Block, catch_block)]);
        // `try { if (b && !b.done && (_a = a.return)) _a.call(a); } finally { if (e_1) throw e_1.error; }`
        let done = self.member(result, "done");
        let unfinished = self.not(done);
        let started = self.binary(result, k::AMPERSAND_AMPERSAND_TOKEN, unfinished);
        let method = self.member(iterator, "return");
        let taken = self.assign(return_method, method);
        let test = self.binary(started, k::AMPERSAND_AMPERSAND_TOKEN, taken);
        let called = self.method(return_method, "call", vec![iterator]);
        let called = self.expression_statement(called);
        let close = self.f.make(k::IF_STATEMENT, &[(F::Expression, test), (F::ThenStatement, called)]);
        self.f.add_emit_flags(close, ef::SINGLE_LINE);
        let inner_try = self.block(vec![close], false);
        let record = self.named(error);
        let thrown = self.named(error);
        let thrown = self.member(thrown, "error");
        let throw = self.f.make(k::THROW_STATEMENT, &[(F::Expression, thrown)]);
        let rethrow = self.f.make(k::IF_STATEMENT, &[(F::Expression, record), (F::ThenStatement, throw)]);
        self.f.add_emit_flags(rethrow, ef::SINGLE_LINE);
        let finally = self.block(vec![rethrow], false);
        self.f.add_emit_flags(finally, ef::SINGLE_LINE);
        let inner = self.f.make(k::TRY_STATEMENT, &[(F::TryBlock, inner_try), (F::FinallyBlock, finally)]);
        for block in [try_block, inner_try] {
            self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
        }
        let finally = self.block(vec![inner], true);
        self.f.make(k::TRY_STATEMENT, &[(F::TryBlock, try_block), (F::CatchClause, clause), (F::FinallyBlock, finally)])
    }
}
