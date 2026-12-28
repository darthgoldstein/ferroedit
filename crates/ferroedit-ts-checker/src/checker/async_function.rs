//! TypeScript's `convertToAsyncFunction` quick fix (`services/codefixes/convertToAsyncFunction`):
//! the `then`, `catch` and `finally` chains that a function returns become `await` statements.

use std::collections::{HashMap, HashSet};

use ferroedit_ts_services::cst::Cst;
use ferroedit_ts_services::formatting::indentation_at;
use ferroedit_ts_syntax::chars::skip_trivia;
use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::printer::{print_node, Replacements};
use ferroedit_ts_syntax::scanner::Scanner;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::*;
use super::member_fixes::indentation_text;
use super::Checker;
use crate::generated::flags::{object_flags as of, type_flags as tf, union_reduction};

/// A name the new statements declare or assign.
struct Synth {
    text: Vec<u16>,
    types: Vec<TypeId>,
    declared: bool,
}

#[derive(Clone)]
enum Name {
    One(usize),
    Pattern(Node, Vec<Name>),
}

enum Statement {
    /// A `return`, with its expression and the written node it is a copy of.
    Return(Option<(Vec<u16>, Node)>),
    Other(Vec<u16>),
}

impl Statement {
    fn text(self) -> Vec<u16> {
        match self {
            Statement::Return(None) => units("return;"),
            Statement::Return(Some((expression, _))) => [units("return "), expression, units(";")].concat(),
            Statement::Other(text) => text,
        }
    }
}

#[derive(Default)]
struct Conversion {
    names: HashMap<SymbolId, usize>,
    synths: Vec<Synth>,
    to_return: HashSet<Node>,
    replacements: Replacements,
    /// The identifiers written in the file, which new names keep clear of.
    used: HashSet<Vec<u16>>,
    failed: bool,
}

impl Conversion {
    fn synth(&mut self, text: Vec<u16>) -> usize {
        self.synths.push(Synth { text, types: Vec::new(), declared: false });
        self.synths.len() - 1
    }

    /// `createUniqueName(base, Optimistic)` as it prints.
    fn unique(&self, base: &[u16]) -> Vec<u16> {
        let mut name = base.to_vec();
        let mut i = 1;
        while self.used.contains(&name) {
            name = [base.to_vec(), units(&format!("_{i}"))].concat();
            i += 1;
        }
        name
    }

    fn fail(&mut self) -> Vec<Statement> {
        self.failed = true;
        Vec::new()
    }

    fn is_empty(&self, name: &Name) -> bool {
        match name {
            Name::One(i) => self.synths[*i].text.is_empty(),
            Name::Pattern(_, elements) => elements.iter().all(|e| self.is_empty(e)),
        }
    }
}

impl<'p> Checker<'p> {
    pub(crate) fn fix_convert_to_async_function(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let node = token.node;
        let parent = self.token_parent(token);
        let declared = token.written
            && token.kind == k::IDENTIFIER
            && parent.is_some()
            && self.kind(parent) == k::VARIABLE_DECLARATION
            && {
                let initializer = self.initializer(parent);
                initializer.is_some() && self.is_function_like_declaration(initializer)
            };
        let function = if declared {
            self.initializer(parent)
        } else {
            let from = if token.written { self.parent(node) } else { parent };
            self.find_ancestor(from, |c, n| c.is_function_like_declaration(n))
        };
        if !function.is_some()
            || !matches!(self.kind(function), k::FUNCTION_DECLARATION | k::METHOD_DECLARATION | k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION)
        {
            return;
        }
        let body = self.body(function);
        if !body.is_some() {
            return;
        }
        let mut conversion = Conversion { used: self.identifiers_of(fixes.text), ..Conversion::default() };
        self.promise_expressions_to_return(&mut conversion, body);
        self.rename_colliding_names(&mut conversion, function);
        let signature = self.get_signature_from_declaration(function);
        let return_type = self.get_return_type_of_signature(signature);
        if self.get_promised_type_of_promise(return_type, Node::NONE).is_none() {
            return;
        }
        let mut returns = if self.kind(body) == k::BLOCK { self.return_statements(body) } else { Vec::new() };
        returns.retain(|&r| {
            let expression = self.expression(r);
            expression.is_some() && self.is_fixable_promise_handler(expression)
        });
        if returns.is_empty() {
            return;
        }
        // `async` goes after the modifiers.
        let modifiers = self.elements(function, F::Modifiers);
        let at = match modifiers.last() {
            Some(&last) => skip_trivia(fixes.text, self.end(last) as usize) as u32,
            None => self.fix_start(function),
        };
        let mut tracker = Tracker::default();
        tracker.changes.push((fixes.file, at, at, units("async ")));
        for statement in returns {
            let expression = self.expression(statement);
            let mut calls = Vec::new();
            self.outer_calls(expression, &mut calls);
            for call in calls {
                let statements = self.transform_expression(&mut conversion, call, call, false, None);
                if conversion.failed {
                    return;
                }
                let from = self.fix_start(statement);
                // The first statement keeps what the line has; the others get the position's.
                let column = indentation_at(&mut Cst::new(&mut fixes.tree, fixes.text), from as usize, false, &fixes.options);
                let indentation = indentation_text(column, &fixes.options);
                let mut text = Vec::new();
                for (i, new) in statements.into_iter().enumerate() {
                    if i > 0 {
                        text.push(10);
                        text.extend_from_slice(&indentation);
                    }
                    text.extend(self.formatted_new(fixes, &new.text(), column));
                }
                tracker.changes.push((fixes.file, from, self.end(statement), text));
            }
        }
        self.fix_if_changed(fixes, tracker, "convertToAsyncFunction", description(d::Convert_to_async_function, &[]), out);
    }

    pub(crate) fn identifiers_of(&self, text: &[u16]) -> HashSet<Vec<u16>> {
        let mut used = HashSet::new();
        let mut scanner = Scanner::new(text, self.program.options.emit_script_target(), true);
        loop {
            let kind = scanner.scan();
            if kind == k::END_OF_FILE_TOKEN {
                return used;
            }
            if kind == k::IDENTIFIER {
                used.insert(text[scanner.token_start..scanner.pos].to_vec());
            }
        }
    }

    /// The first calls on the way down an expression, outside the functions in it.
    fn outer_calls(&self, node: Node, out: &mut Vec<Node>) {
        if self.kind(node) == k::CALL_EXPRESSION {
            out.push(node);
        } else if !u::is_function_like(self.tree(node), node.id) {
            for child in self.children(node) {
                self.outer_calls(child, out);
            }
        }
    }

    /// The name of the method that a promise returning call calls.
    fn promise_call_name(&mut self, node: Node) -> Option<&'static str> {
        if self.kind(node) != k::CALL_EXPRESSION {
            return None;
        }
        let access = self.expression(node);
        if self.kind(access) != k::PROPERTY_ACCESS_EXPRESSION {
            return None;
        }
        let name = String::from_utf16_lossy(self.text_u16(self.name(access)));
        let name = ["then", "catch", "finally"].into_iter().find(|&n| n == name)?;
        self.has_promised_type(node).then_some(name)
    }

    fn has_promised_type(&mut self, node: Node) -> bool {
        let t = self.get_type_of_node(node);
        self.get_promised_type_of_promise(t, Node::NONE).is_some()
    }

    /// `getAllPromiseExpressionsToReturn`
    fn promise_expressions_to_return(&mut self, conversion: &mut Conversion, node: Node) {
        for child in self.children(node) {
            match self.promise_call_name(child) {
                Some("then") => {
                    conversion.to_return.insert(child);
                    for argument in self.elements(child, F::Arguments) {
                        match self.promise_call_name(argument) {
                            Some(_) => {
                                conversion.to_return.insert(argument);
                            }
                            None => self.promise_expressions_to_return(conversion, argument),
                        }
                    }
                }
                Some(_) => {
                    conversion.to_return.insert(child);
                    self.promise_expressions_to_return(conversion, child);
                }
                None => {
                    if u::is_expression_kind(self.kind(child)) && self.has_promised_type(child) {
                        conversion.to_return.insert(child);
                    } else {
                        self.promise_expressions_to_return(conversion, child);
                    }
                }
            }
        }
    }

    fn identifiers_below(&self, node: Node, out: &mut Vec<Node>) {
        for child in self.children(node) {
            if self.kind(child) == k::IDENTIFIER {
                out.push(child);
            } else {
                self.identifiers_below(child, out);
            }
        }
    }

    /// `renameCollidingVarNames`
    fn rename_colliding_names(&mut self, conversion: &mut Conversion, function: Node) {
        let mut identifiers = Vec::new();
        self.identifiers_below(function, &mut identifiers);
        let mut colliding: HashMap<Vec<u16>, Vec<SymbolId>> = HashMap::new();
        let mut renamed: HashMap<SymbolId, Vec<u16>> = HashMap::new();
        for &identifier in &identifiers {
            let symbol = self.get_symbol_at_location(identifier);
            if symbol == 0 {
                continue;
            }
            let t = self.get_type_of_node(identifier);
            let last = self.get_signatures_of_type(t, false).last().copied();
            let parent = self.parent(identifier);
            let text = self.text_u16(identifier).to_vec();
            match last {
                Some(signature)
                    if self.kind(parent) != k::PARAMETER
                        && !self.is_function_like_declaration(parent)
                        && !conversion.names.contains_key(&symbol) =>
                {
                    let parameter = self.signatures[signature as usize].parameters.first().copied();
                    let written = parameter
                        .map(|p| self.symbol(p).value_declaration)
                        .filter(|&d| d.is_some() && self.kind(d) == k::PARAMETER)
                        .map(|d| self.name(d))
                        .filter(|&n| self.kind(n) == k::IDENTIFIER)
                        .map(|n| self.text_u16(n).to_vec());
                    let base = written.clone().unwrap_or_else(|| units("result"));
                    let same = colliding.get(&base).map_or(0, Vec::len);
                    let new = match same {
                        0 if written.is_some() => base.clone(),
                        0 => conversion.unique(&base),
                        n => [base.clone(), units(&format!("_{n}"))].concat(),
                    };
                    let synth = conversion.synth(new);
                    conversion.names.insert(symbol, synth);
                    colliding.entry(base).or_default().push(symbol);
                }
                _ if matches!(self.kind(parent), k::PARAMETER | k::VARIABLE_DECLARATION | k::BINDING_ELEMENT) => {
                    let others = colliding.get(&text);
                    let synth = if others.is_some_and(|o| o.iter().any(|&s| s != symbol)) {
                        let new = [text.clone(), units(&format!("_{}", others.map_or(0, Vec::len)))].concat();
                        renamed.insert(symbol, new.clone());
                        conversion.synth(new)
                    } else {
                        conversion.synth(text.clone())
                    };
                    conversion.names.insert(symbol, synth);
                    colliding.entry(text).or_default().push(symbol);
                }
                _ => {}
            }
        }
        if renamed.is_empty() {
            return;
        }
        for identifier in identifiers {
            let parent = self.parent(identifier);
            let symbol = self.get_symbol_at_location(identifier);
            let Some(new) = renamed.get(&symbol) else { continue };
            // A property of a pattern keeps its name and binds the new one.
            if self.kind(parent) == k::BINDING_ELEMENT
                && self.name(parent) == identifier
                && self.kind(self.parent(parent)) == k::OBJECT_BINDING_PATTERN
            {
                let property = self.child(parent, F::PropertyName);
                let property = if property.is_some() { property } else { identifier };
                let mut text = [self.node_text(property), units(": "), new.clone()].concat();
                let initializer = self.initializer(parent);
                if initializer.is_some() {
                    text.extend(units(" = "));
                    text.extend(self.node_text(initializer));
                }
                conversion.replacements.insert(parent.id, text);
            } else {
                conversion.replacements.insert(identifier.id, new.clone());
            }
        }
    }

    fn print(&self, conversion: &Conversion, node: Node) -> Vec<u16> {
        match conversion.replacements.get(&node.id) {
            Some(text) => text.clone(),
            None => print_node(self.tree(node), self.source(node), node.id, &conversion.replacements),
        }
    }

    /// A copy of a written statement, with the comments above it.
    fn copied_statement(&self, conversion: &Conversion, node: Node) -> Statement {
        let text = self.source(node);
        let mut out = Vec::new();
        for range in ferroedit_ts_syntax::chars::leading_comment_ranges(text, self.pos(node) as usize) {
            out.extend_from_slice(&text[range.pos as usize..range.end as usize]);
            out.push(10);
        }
        out.extend(self.print(conversion, node));
        for range in ferroedit_ts_syntax::chars::trailing_comment_ranges(text, self.end(node) as usize) {
            out.push(32);
            out.extend_from_slice(&text[range.pos as usize..range.end as usize]);
        }
        Statement::Other(out)
    }

    fn await_written(&self, expression: Vec<u16>, node: Node) -> Vec<u16> {
        let parenthesized = node.is_some()
            && matches!(
                self.kind(node),
                k::BINARY_EXPRESSION
                    | k::CONDITIONAL_EXPRESSION
                    | k::ARROW_FUNCTION
                    | k::AS_EXPRESSION
                    | k::SATISFIES_EXPRESSION
                    | k::YIELD_EXPRESSION
            );
        if parenthesized {
            [units("await ("), expression, units(")")].concat()
        } else {
            [units("await "), expression].concat()
        }
    }

    fn should_return(&self, conversion: &Conversion, node: Node) -> bool {
        conversion.to_return.contains(&node)
    }

    /// `createVariableOrAssignmentOrExpressionStatement`
    fn declaration_or_expression(&mut self, conversion: &mut Conversion, name: Option<&Name>, value: Vec<u16>, annotation: Option<Vec<u16>>) -> Vec<Statement> {
        let text = match name {
            Some(name) if !conversion.is_empty(name) => match name {
                Name::One(i) if conversion.synths[*i].declared => [conversion.synths[*i].text.clone(), units(" = "), value, units(";")].concat(),
                _ => {
                    let mut text = [units("const "), self.declare(conversion, name)].concat();
                    if let Some(annotation) = annotation {
                        text.extend(units(": "));
                        text.extend(annotation);
                    }
                    text.extend(units(" = "));
                    text.extend(value);
                    text.push(u16::from(b';'));
                    text
                }
            },
            _ => {
                let braced = value.starts_with(&units("{")) || value.starts_with(&units("function"));
                if braced {
                    [units("("), value, units(");")].concat()
                } else {
                    [value, units(";")].concat()
                }
            }
        };
        vec![Statement::Other(text)]
    }

    /// Marks a name declared and gives what declares it.
    fn declare(&mut self, conversion: &mut Conversion, name: &Name) -> Vec<u16> {
        match name {
            Name::One(i) => {
                conversion.synths[*i].declared = true;
                conversion.synths[*i].text.clone()
            }
            Name::Pattern(pattern, elements) => {
                for element in elements {
                    self.declare(conversion, element);
                }
                self.print(conversion, *pattern)
            }
        }
    }

    /// `transformExpression`
    fn transform_expression(&mut self, conversion: &mut Conversion, context: Node, node: Node, continued: bool, name: Option<&Name>) -> Vec<Statement> {
        match self.promise_call_name(node) {
            Some("then") => return self.transform_then(conversion, node, continued, name),
            Some("catch") => {
                let handler = self.elements(node, F::Arguments).first().copied();
                return self.transform_catch(conversion, node, handler, continued, name);
            }
            Some(_) => return self.transform_finally(conversion, node, continued, name),
            None => {}
        }
        if self.kind(node) == k::PROPERTY_ACCESS_EXPRESSION {
            let inner = self.expression(node);
            return self.transform_expression(conversion, context, inner, continued, name);
        }
        if !self.has_promised_type(node) {
            return conversion.fail();
        }
        if self.should_return(conversion, context) {
            let mut value = self.print(conversion, node);
            if continued {
                value = self.await_written(value, node);
            }
            return vec![Statement::Return(Some((value, node)))];
        }
        let value = self.print(conversion, node);
        let value = self.await_written(value, node);
        self.declaration_or_expression(conversion, name, value, None)
    }

    fn is_nothing(&mut self, node: Option<Node>) -> bool {
        let Some(node) = node else { return true };
        if self.kind(node) == k::NULL_KEYWORD {
            return true;
        }
        if self.kind(node) == k::IDENTIFIER && String::from_utf16_lossy(self.text_u16(node)) == "undefined" {
            let symbol = self.get_symbol_at_location(node);
            return symbol == 0 || symbol == self.undefined_symbol;
        }
        false
    }

    fn transform_then(&mut self, conversion: &mut Conversion, node: Node, continued: bool, name: Option<&Name>) -> Vec<Statement> {
        let arguments = self.elements(node, F::Arguments);
        let (fulfilled, rejected) = (arguments.first().copied(), arguments.get(1).copied());
        if self.is_nothing(fulfilled) {
            return self.transform_catch(conversion, node, rejected, continued, name);
        }
        if !self.is_nothing(rejected) {
            return conversion.fail();
        }
        let Some(fulfilled) = fulfilled else { return conversion.fail() };
        let input = self.argument_binding(conversion, fulfilled);
        let target = self.expression(self.expression(node));
        let mut statements = self.transform_expression(conversion, target, target, true, input.as_ref());
        if conversion.failed {
            return Vec::new();
        }
        let callback = self.transform_callback(conversion, fulfilled, continued, name, input.as_ref(), node);
        if conversion.failed {
            return Vec::new();
        }
        statements.extend(callback);
        statements
    }

    /// `getPossibleNameForVarDecl`
    fn name_for_variable(&mut self, conversion: &mut Conversion, node: Node, name: Option<&Name>) -> Option<usize> {
        let name = name?;
        if self.should_return(conversion, node) {
            return None;
        }
        let possible = match name {
            Name::One(i) => {
                let text = conversion.synths[*i].text.clone();
                let same: Vec<SymbolId> =
                    conversion.names.iter().filter(|(_, &s)| conversion.synths[s].text == text).map(|(&symbol, _)| symbol).collect();
                for symbol in same {
                    let new = conversion.unique(&text);
                    let synth = conversion.synth(new);
                    conversion.names.insert(symbol, synth);
                }
                *i
            }
            Name::Pattern(..) => {
                let new = conversion.unique(&units("result"));
                conversion.synth(new)
            }
        };
        conversion.synths[possible].declared = true;
        Some(possible)
    }

    /// The `let` for the value, the `try` statement, and what takes the value apart.
    fn finished_try(&mut self, conversion: &mut Conversion, node: Node, statement: Vec<u16>, possible: Option<usize>, name: Option<&Name>) -> Vec<Statement> {
        let mut statements = Vec::new();
        let mut variable = None;
        if let Some(possible) = possible.filter(|_| !self.should_return(conversion, node)) {
            conversion.synths[possible].declared = true;
            let text = conversion.synths[possible].text.clone();
            let types = conversion.synths[possible].types.clone();
            let mut declaration = [units("let "), text.clone()].concat();
            if !self.is_in_js_file(node) {
                let union = self.get_union_type_ex(&types, union_reduction::SUBTYPE, 0, None, 0);
                declaration.extend(units(": "));
                declaration.extend(self.type_to_string(union));
            }
            declaration.push(u16::from(b';'));
            statements.push(Statement::Other(declaration));
            variable = Some(text);
        }
        statements.push(Statement::Other(statement));
        if let (Some(pattern @ Name::Pattern(..)), Some(variable)) = (name, variable) {
            let pattern = self.declare(conversion, pattern);
            statements.push(Statement::Other([units("const "), pattern, units(" = "), variable, units(";")].concat()));
        }
        statements
    }

    fn block_text(statements: Vec<Statement>) -> Vec<u16> {
        if statements.is_empty() {
            return units("{ }");
        }
        let mut out = units("{");
        for statement in statements {
            out.push(10);
            out.extend(statement.text());
        }
        out.extend(units("\n}"));
        out
    }

    fn transform_finally(&mut self, conversion: &mut Conversion, node: Node, continued: bool, name: Option<&Name>) -> Vec<Statement> {
        let handler = self.elements(node, F::Arguments).first().copied();
        let target = self.expression(self.expression(node));
        if self.is_nothing(handler) {
            return self.transform_expression(conversion, node, target, continued, name);
        }
        let Some(handler) = handler else { return conversion.fail() };
        let possible = self.name_for_variable(conversion, node, name);
        let inner = possible.map(Name::One);
        let left = self.transform_expression(conversion, node, target, true, inner.as_ref());
        if conversion.failed {
            return Vec::new();
        }
        let callback = self.transform_callback(conversion, handler, continued, None, None, node);
        if conversion.failed {
            return Vec::new();
        }
        let statement = [units("try "), Self::block_text(left), units(" finally "), Self::block_text(callback)].concat();
        self.finished_try(conversion, node, statement, possible, name)
    }

    fn transform_catch(&mut self, conversion: &mut Conversion, node: Node, handler: Option<Node>, continued: bool, name: Option<&Name>) -> Vec<Statement> {
        let target = self.expression(self.expression(node));
        if self.is_nothing(handler) {
            return self.transform_expression(conversion, node, target, continued, name);
        }
        let Some(handler) = handler else { return conversion.fail() };
        let input = self.argument_binding(conversion, handler);
        let possible = self.name_for_variable(conversion, node, name);
        let inner = possible.map(Name::One);
        let left = self.transform_expression(conversion, node, target, true, inner.as_ref());
        if conversion.failed {
            return Vec::new();
        }
        let callback = self.transform_callback(conversion, handler, continued, inner.as_ref(), input.as_ref(), node);
        if conversion.failed {
            return Vec::new();
        }
        let caught = match &input {
            Some(input) => [units(" catch ("), self.declare(conversion, input), units(") ")].concat(),
            None => units(" catch "),
        };
        let statement = [units("try "), Self::block_text(left), caught, Self::block_text(callback)].concat();
        self.finished_try(conversion, node, statement, possible, name)
    }

    /// `getArgBindingName`
    fn argument_binding(&mut self, conversion: &mut Conversion, handler: Node) -> Option<Name> {
        let name = if self.is_function_like_declaration(handler) {
            let parameter = self.elements(handler, F::Parameters).first().copied()?;
            let binding = self.name(parameter);
            self.mapped_binding(conversion, binding)
        } else if self.kind(handler) == k::IDENTIFIER {
            self.mapped_identifier(conversion, handler)
        } else if self.kind(handler) == k::PROPERTY_ACCESS_EXPRESSION && self.kind(self.name(handler)) == k::IDENTIFIER {
            let member = self.name(handler);
            self.mapped_identifier(conversion, member)
        } else {
            return None;
        };
        match name {
            Name::One(i) if String::from_utf16_lossy(&conversion.synths[i].text) == "undefined" => None,
            name => Some(name),
        }
    }

    fn mapped_binding(&mut self, conversion: &mut Conversion, binding: Node) -> Name {
        if self.kind(binding) == k::IDENTIFIER {
            return self.mapped_identifier(conversion, binding);
        }
        let mut elements = Vec::new();
        for element in self.elements(binding, F::Elements) {
            if self.kind(element) != k::OMITTED_EXPRESSION {
                let name = self.name(element);
                elements.push(self.mapped_binding(conversion, name));
            }
        }
        Name::Pattern(binding, elements)
    }

    fn mapped_identifier(&mut self, conversion: &mut Conversion, identifier: Node) -> Name {
        let symbol = self.get_symbol_at_location(identifier);
        if let Some(&synth) = conversion.names.get(&symbol).filter(|_| symbol != 0) {
            return Name::One(synth);
        }
        let text = self.print(conversion, identifier);
        Name::One(conversion.synth(text))
    }

    /// `getExplicitPromisedTypeOfPromiseReturningCallExpression`: a written type argument.
    fn written_promised_type(&mut self, conversion: &Conversion, call: Node, callback: Node) -> Option<Vec<u16>> {
        let access = self.expression(call);
        let method = String::from_utf16_lossy(self.text_u16(self.name(access)));
        if method == "finally" {
            return None;
        }
        let types = self.elements(call, F::TypeArguments);
        if types.is_empty() {
            return None;
        }
        let target = self.expression(access);
        let t = self.get_type_of_node(target);
        if self.flags(t) & tf::OBJECT == 0 || self.object_flags(t) & of::REFERENCE == 0 {
            return None;
        }
        let reference = self.get_target_type(t);
        let promise = self.get_global_type("Promise", 1, false);
        let like = self.get_global_type("PromiseLike", 1, false);
        if reference != promise && reference != like {
            return None;
        }
        let index = if method == "then" { self.elements(call, F::Arguments).iter().position(|&a| a == callback)? } else { 0 };
        types.get(index).map(|&n| self.print(conversion, n))
    }

    /// `maybeAnnotateAndReturn`
    fn annotated_return(&mut self, conversion: &mut Conversion, value: Vec<u16>, original: Node, annotation: Option<Vec<u16>>) -> Vec<Statement> {
        let Some(annotation) = annotation else { return vec![Statement::Return(Some((value, original)))] };
        let text = conversion.unique(&units("result"));
        let name = Name::One(conversion.synth(text.clone()));
        let mut statements = self.declaration_or_expression(conversion, Some(&name), value, Some(annotation));
        statements.push(Statement::Return(Some((text, Node::NONE))));
        statements
    }

    fn possibly_awaited(&mut self, conversion: &Conversion, return_type: TypeId, expression: Node) -> Vec<u16> {
        let text = self.print(conversion, expression);
        if self.get_promised_type_of_promise(return_type, Node::NONE).is_some() {
            self.await_written(text, expression)
        } else {
            text
        }
    }

    /// `transformCallbackArgument`
    fn transform_callback(
        &mut self,
        conversion: &mut Conversion,
        function: Node,
        continued: bool,
        name: Option<&Name>,
        input: Option<&Name>,
        parent: Node,
    ) -> Vec<Statement> {
        match self.kind(function) {
            k::NULL_KEYWORD => Vec::new(),
            k::PROPERTY_ACCESS_EXPRESSION | k::IDENTIFIER => {
                let Some(input) = input else { return Vec::new() };
                let argument = match input {
                    Name::One(i) => conversion.synths[*i].text.clone(),
                    Name::Pattern(..) => Vec::new(),
                };
                let call = [self.print(conversion, function), units("("), argument, units(")")].concat();
                let annotation = self.written_promised_type(conversion, parent, function);
                if self.should_return(conversion, parent) {
                    return self.annotated_return(conversion, call, Node::NONE, annotation);
                }
                let t = self.get_type_of_node(function);
                let Some(signature) = self.get_signatures_of_type(t, false).first().copied() else { return conversion.fail() };
                let return_type = self.get_return_type_of_signature(signature);
                let value = [units("await "), call].concat();
                let statements = self.declaration_or_expression(conversion, name, value, annotation);
                if let Some(Name::One(i)) = name {
                    let awaited = self.get_awaited_type(return_type);
                    let awaited = if awaited != 0 { awaited } else { return_type };
                    conversion.synths[*i].types.push(awaited);
                }
                statements
            }
            k::FUNCTION_EXPRESSION | k::ARROW_FUNCTION => {
                let body = self.body(function);
                let t = self.get_type_of_node(function);
                let last = self.get_signatures_of_type(t, false).last().copied();
                let return_type = last.map(|s| self.get_return_type_of_signature(s));
                if self.kind(body) == k::BLOCK {
                    let mut statements = Vec::new();
                    let mut returned = false;
                    for statement in self.elements(body, F::Statements) {
                        if self.kind(statement) == k::RETURN_STATEMENT {
                            returned = true;
                            let expression = self.expression(statement);
                            if expression.is_some() && self.is_fixable_promise_handler(expression) {
                                statements.extend(self.transform_return(conversion, expression, continued, name));
                                continue;
                            }
                            if !expression.is_some() {
                                statements.push(Statement::Return(None));
                                continue;
                            }
                            let (value, original) = match return_type {
                                Some(r) => (self.possibly_awaited(conversion, r, expression), Node::NONE),
                                None => (self.print(conversion, expression), expression),
                            };
                            let annotation = self.written_promised_type(conversion, parent, function);
                            statements.extend(self.annotated_return(conversion, value, original, annotation));
                        } else {
                            if continued && !self.return_statements(statement).is_empty() {
                                return conversion.fail();
                            }
                            statements.push(self.copied_statement(conversion, statement));
                        }
                    }
                    if self.should_return(conversion, parent) {
                        statements
                    } else {
                        self.without_returns(conversion, statements, name, returned)
                    }
                } else {
                    if self.is_fixable_promise_handler(body) {
                        let inlined = self.transform_return(conversion, body, continued, name);
                        if !inlined.is_empty() {
                            return inlined;
                        }
                    }
                    let Some(return_type) = return_type else { return conversion.fail() };
                    let value = self.possibly_awaited(conversion, return_type, body);
                    if !self.should_return(conversion, parent) {
                        let statements = self.declaration_or_expression(conversion, name, value, None);
                        if let Some(Name::One(i)) = name {
                            let awaited = self.get_awaited_type(return_type);
                            let awaited = if awaited != 0 { awaited } else { return_type };
                            conversion.synths[*i].types.push(awaited);
                        }
                        statements
                    } else {
                        let annotation = self.written_promised_type(conversion, parent, function);
                        self.annotated_return(conversion, value, Node::NONE, annotation)
                    }
                }
            }
            _ => conversion.fail(),
        }
    }

    /// `removeReturns`: what a callback returns goes to the variable for it.
    fn without_returns(&mut self, conversion: &mut Conversion, statements: Vec<Statement>, name: Option<&Name>, returned: bool) -> Vec<Statement> {
        let mut out = Vec::new();
        for statement in statements {
            match statement {
                Statement::Return(None) => {}
                Statement::Return(Some((mut value, original))) => {
                    if original.is_some() && self.has_promised_type(original) {
                        value = self.await_written(value, original);
                    }
                    let text = match name {
                        None => [value, units(";")].concat(),
                        Some(Name::One(i)) if conversion.synths[*i].declared => {
                            [conversion.synths[*i].text.clone(), units(" = "), value, units(";")].concat()
                        }
                        Some(name) => [units("const "), self.declare(conversion, name), units(" = "), value, units(";")].concat(),
                    };
                    out.push(Statement::Other(text));
                }
                other => out.push(other),
            }
        }
        if let Some(name) = name.filter(|_| !returned) {
            let text = [units("const "), self.declare(conversion, name), units(" = undefined;")].concat();
            out.push(Statement::Other(text));
        }
        out
    }

    /// `transformReturnStatementWithFixablePromiseHandler`
    fn transform_return(&mut self, conversion: &mut Conversion, expression: Node, continued: bool, name: Option<&Name>) -> Vec<Statement> {
        let mut statements = Vec::new();
        self.transform_calls(conversion, expression, continued, name, &mut statements);
        statements
    }

    fn transform_calls(&mut self, conversion: &mut Conversion, node: Node, continued: bool, name: Option<&Name>, out: &mut Vec<Statement>) {
        if self.kind(node) == k::CALL_EXPRESSION {
            let statements = self.transform_expression(conversion, node, node, continued, name);
            out.extend(statements);
            if !out.is_empty() {
                return;
            }
        } else if u::is_function_like(self.tree(node), node.id) {
            return;
        }
        for child in self.children(node) {
            self.transform_calls(conversion, child, continued, name, out);
        }
    }
}
