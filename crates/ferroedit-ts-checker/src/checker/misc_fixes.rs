//! Smaller quick fixes: an empty export, a missing `super` call, the return type of an async
//! function, `void` in a resolved `Promise`, JSDoc types written in TypeScript and a missing
//! constraint on a type parameter.

use ferroedit_ts_syntax::diagnostics as d;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::code_fixes::{description, units, CodeFix, Fixes, Tracker};
use super::data::*;
use super::Checker;
use crate::generated::flags::{modifier_flags as mf, symbol_flags as sf, type_flags as tf, union_reduction};

struct ReturnValue {
    declaration: Node,
    statement: Node,
    expression: Vec<u16>,
    parentheses: bool,
    wrap: bool,
}

/// The codes each of these answers.
pub(crate) fn answers(code: u32) -> bool {
    [
        d::await_expressions_are_only_allowed_at_the_top_level_of_a_file_when_that_file_is_a_module_but_this_file_has_no_imports_or_exports_Consider_adding_an_empty_export_to_make_this_file_a_module,
        d::await_using_statements_are_only_allowed_at_the_top_level_of_a_file_when_that_file_is_a_module_but_this_file_has_no_imports_or_exports_Consider_adding_an_empty_export_to_make_this_file_a_module,
        d::for_await_loops_are_only_allowed_at_the_top_level_of_a_file_when_that_file_is_a_module_but_this_file_has_no_imports_or_exports_Consider_adding_an_empty_export_to_make_this_file_a_module,
        d::Constructors_for_derived_classes_must_contain_a_super_call,
        d::The_return_type_of_an_async_function_or_method_must_be_the_global_Promise_T_type_Did_you_mean_to_write_Promise_0,
        d::Expected_1_argument_but_got_0_new_Promise_needs_a_JSDoc_hint_to_produce_a_resolve_that_can_be_called_without_arguments,
        d::Expected_0_arguments_but_got_1_Did_you_forget_to_include_void_in_your_type_argument_to_Promise,
        d::JSDoc_types_can_only_be_used_inside_documentation_comments,
        d::_0_at_the_end_of_a_type_is_not_valid_TypeScript_syntax_Did_you_mean_to_write_1,
        d::_0_at_the_start_of_a_type_is_not_valid_TypeScript_syntax_Did_you_mean_to_write_1,
        d::Type_0_is_not_comparable_to_type_1,
        d::Type_0_is_not_assignable_to_type_1_Two_different_types_with_this_name_exist_but_they_are_unrelated,
        d::Type_0_is_not_assignable_to_type_1_with_exactOptionalPropertyTypes_Colon_true_Consider_adding_undefined_to_the_types_of_the_target_s_properties,
        d::Type_0_is_not_assignable_to_type_1,
        d::Argument_of_type_0_is_not_assignable_to_parameter_of_type_1_with_exactOptionalPropertyTypes_Colon_true_Consider_adding_undefined_to_the_types_of_the_target_s_properties,
        d::Property_0_is_incompatible_with_index_signature,
        d::Property_0_in_type_1_is_not_assignable_to_type_2,
        d::Type_0_does_not_satisfy_the_constraint_1,
        d::JSX_expressions_must_have_one_parent_element,
        d::Unexpected_token_Did_you_mean_or_gt,
        d::Unexpected_token_Did_you_mean_or_rbrace,
        d::Import_may_be_converted_to_a_default_import,
        d::Module_0_declares_1_locally_but_it_is_not_exported,
        d::Re_exporting_a_type_when_0_is_enabled_requires_using_export_type,
        d::_0_is_a_type_and_must_be_imported_using_a_type_only_import_when_verbatimModuleSyntax_is_enabled,
        d::_0_resolves_to_a_type_only_declaration_and_must_be_imported_using_a_type_only_import_when_verbatimModuleSyntax_is_enabled,
        d::A_type_only_import_can_specify_a_default_import_or_named_bindings_but_not_both,
    ]
    .iter()
    .any(|m| m.code == code)
}

impl<'p> Checker<'p> {
    /// `invalidImportSyntax`: a namespace import that is called or passed on where the module's
    /// default export was meant.
    pub(crate) fn fix_invalid_import(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, length: u32, out: &mut Vec<CodeFix>) {
        const NAME: &str = "invalidImportSyntax";
        let token = self.token_for(fixes, start);
        let mut node = if token.written { token.node } else { self.token_parent(token) };
        let calls = code == d::This_expression_is_not_callable.code;
        let expression = if calls || code == d::This_expression_is_not_constructable.code {
            let wanted = if calls { k::CALL_EXPRESSION } else { k::NEW_EXPRESSION };
            while node.is_some() && self.kind(node) != wanted {
                node = self.parent(node);
            }
            if node.is_none() {
                return;
            }
            self.expression(node)
        } else {
            while node.is_some() && !(self.fix_start(node) == start && self.end(node) == start + length) {
                node = self.parent(node);
            }
            if node.is_none() {
                return;
            }
            node
        };
        let t = self.get_type_of_node(expression);
        let symbol = self.ty(t).symbol;
        if symbol == 0 || self.symbol(symbol).flags & sf::TRANSIENT == 0 {
            return;
        }
        let import = self.links(symbol).originating_import;
        if import.is_none() {
            return;
        }
        let is_call = self.kind(import) == k::CALL_EXPRESSION;
        if !is_call && import.file == fixes.file {
            // The name the whole module is bound to, and what it comes from.
            let (name, specifier) = match self.kind(import) {
                k::IMPORT_DECLARATION => {
                    let clause = self.child(import, F::ImportClause);
                    let bindings = if clause.is_some() { self.child(clause, F::NamedBindings) } else { Node::NONE };
                    if bindings.is_none() || self.kind(bindings) != k::NAMESPACE_IMPORT {
                        (Node::NONE, Node::NONE)
                    } else {
                        (self.name(bindings), self.child(import, F::ModuleSpecifier))
                    }
                }
                k::IMPORT_EQUALS_DECLARATION => {
                    let reference = self.child(import, F::ModuleReference);
                    (self.name(import), self.expression(reference))
                }
                _ => (Node::NONE, Node::NONE),
            };
            if name.is_some() && specifier.is_some() {
                let (name, specifier) = (self.node_text(name), self.node_text(specifier));
                let semicolon = if self.probably_uses_semicolons(fixes.file) { ";" } else { "" };
                let mut written = vec![[units("import "), name.clone(), units(" from "), specifier.clone(), units(semicolon)].concat()];
                if self.program.options.emit_module_kind() == 1 {
                    written.push([units("import "), name, units("=require("), specifier, units(")"), units(semicolon)].concat());
                }
                for text in written {
                    let mut tracker = Tracker::default();
                    self.replace(&mut tracker, import, text.clone());
                    self.fix(fixes, tracker, NAME, description(d::Replace_import_with_0, &[&text]), out);
                }
            }
        }
        if u::is_expression(self.tree(expression), expression.id) && self.name_of_declaration(self.parent(expression)) != expression {
            let mut tracker = Tracker::default();
            let text = [self.node_text(expression), units(".default")].concat();
            self.replace(&mut tracker, expression, text);
            self.fix(fixes, tracker, NAME, description(d::Use_synthetic_default_member, &[]), out);
        }
    }

    /// `fixImplicitThis`: a nested function that uses `this` becomes an arrow function.
    pub(crate) fn fix_implicit_this(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        const NAME: &str = "fixImplicitThis";
        let token = self.token_for(fixes, start);
        let is_this = token.kind == k::THIS_KEYWORD || token.written && self.kind(token.node) == k::THIS_KEYWORD;
        if !is_this {
            return;
        }
        let parent = self.token_parent(token);
        let from = if token.written { token.node } else { parent };
        let container = u::this_container(self.tree(from), from.id, false, false);
        if container == 0 {
            return;
        }
        let function = Node { file: from.file, id: container };
        if !matches!(self.kind(function), k::FUNCTION_DECLARATION | k::FUNCTION_EXPRESSION) {
            return;
        }
        let outer = u::this_container(self.tree(function), function.id, false, false);
        if outer == 0 || self.kind(Node { file: from.file, id: outer }) == k::SOURCE_FILE {
            return;
        }
        let name = self.name(function);
        let body = self.body(function);
        if body.is_none() {
            return;
        }
        // The `function` keyword follows the modifiers.
        let text = self.source(function);
        let word = units("function");
        let search = self.fix_start(function) as usize;
        let Some(at) = text[search..self.pos(body) as usize].windows(word.len()).position(|w| w == word.as_slice()) else { return };
        let keyword = (search + at) as u32;
        let keyword_end = keyword + word.len() as u32;
        let body_at = self.pos(body);
        let written = if name.is_some() { self.node_text(name) } else { units("anonymous function") };
        let mut tracker = Tracker::default();
        let message = if self.kind(function) == k::FUNCTION_EXPRESSION {
            if name.is_some() {
                let (low, high) = (self.pos(body), self.end(body));
                if self.referencing_identifiers(name).into_iter().any(|r| r.file == body.file && self.pos(r) >= low && self.end(r) <= high) {
                    return;
                }
            }
            tracker.changes.push((fixes.file, keyword, keyword_end, Vec::new()));
            if name.is_some() {
                tracker.changes.push((fixes.file, self.pos(name), self.end(name), Vec::new()));
            }
            tracker.changes.push((fixes.file, body_at, body_at, units(" =>")));
            d::Convert_function_expression_0_to_arrow_function
        } else {
            if name.is_none() {
                return;
            }
            tracker.changes.push((fixes.file, keyword, keyword_end, units("const")));
            let at = self.end(name);
            tracker.changes.push((fixes.file, at, at, units(" = ")));
            tracker.changes.push((fixes.file, body_at, body_at, units(" =>")));
            d::Convert_function_declaration_0_to_arrow_function
        };
        self.fix(fixes, tracker, NAME, description(message, &[&written]), out);
    }

    /// `convertLiteralTypeToMappedType`: `{ [K]: T }` written for `{ [P in K]: T }`.
    pub(crate) fn fix_mapped_type(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        if !token.written || self.kind(token.node) != k::IDENTIFIER {
            return;
        }
        let member = self.parent(self.parent(token.node));
        if member.is_none() || self.kind(member) != k::PROPERTY_SIGNATURE {
            return;
        }
        let container = self.parent(member);
        let annotation = self.type_node(member);
        if self.kind(container) != k::TYPE_LITERAL || annotation.is_none() {
            return;
        }
        let constraint = self.node_text(token.node);
        let name = if constraint == units("K") { units("P") } else { units("K") };
        let text = [units("{\n    ["), name.clone(), units(" in "), constraint.clone(), units("]: "), self.node_text(annotation), units(";\n}")].concat();
        let mut tracker = Tracker::default();
        self.replace(&mut tracker, container, text);
        let message = d::Convert_0_to_1_in_0;
        self.fix(fixes, tracker, "convertLiteralTypeToMappedType", description(message, &[&constraint, &name]), out);
    }

    /// `returnValueCorrect`: a function body that is one expression, or looks like one object,
    /// where its value was meant to come back.
    pub(crate) fn fix_return_value(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, out: &mut Vec<CodeFix>) {
        const NAME: &str = "returnValueCorrect";
        let Some(info) = self.return_value_info(fixes, code, start) else { return };
        let body = self.body(info.declaration);
        let arrow = self.kind(info.declaration) == k::ARROW_FUNCTION;
        if info.wrap {
            let mut tracker = Tracker::default();
            let text = [units("("), info.expression, units(")")].concat();
            self.replace(&mut tracker, body, text);
            let message = d::Wrap_the_following_body_with_parentheses_which_should_be_an_object_literal;
            self.fix(fixes, tracker, NAME, description(message, &[]), out);
            return;
        }
        let mut tracker = Tracker::default();
        let mut statement = [units("return "), info.expression.clone()].concat();
        if self.probably_uses_semicolons(fixes.file) {
            statement.push(u16::from(b';'));
        }
        self.replace(&mut tracker, info.statement, statement);
        self.fix(fixes, tracker, NAME, description(d::Add_a_return_statement, &[]), out);
        if arrow {
            let mut tracker = Tracker::default();
            let text = if info.parentheses {
                [units("("), info.expression, units(")")].concat()
            } else {
                info.expression
            };
            self.replace(&mut tracker, body, text);
            self.fix(fixes, tracker, NAME, description(d::Remove_braces_from_arrow_function_body, &[]), out);
        }
    }

    fn return_value_info(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32) -> Option<ReturnValue> {
        let token = self.token_for(fixes, start);
        let node = token.node;
        let parent = self.token_parent(token);
        if parent.is_none() {
            return None;
        }
        let declaration = self.find_ancestor(parent, |c, n| u::is_function_like_declaration_kind(c.kind(n)));
        if code == d::A_function_whose_declared_type_is_neither_undefined_void_nor_any_must_return_a_value.code {
            if declaration.is_none() || self.body(declaration).is_none() {
                return None;
            }
            let annotation = self.type_node(declaration);
            // The token the error starts at is inside the annotation.
            if annotation.is_none() || start < self.pos(annotation) || start >= self.end(annotation) {
                return None;
            }
            let expected = self.get_type_from_type_node(annotation);
            return self.return_value_of(declaration, expected, false);
        }
        if code == d::Argument_of_type_0_is_not_assignable_to_parameter_of_type_1.code {
            if declaration.is_none() || self.body(declaration).is_none() {
                return None;
            }
            let call = self.parent(declaration);
            if self.kind(call) != k::CALL_EXPRESSION || !self.elements(call, F::Arguments).contains(&declaration) {
                return None;
            }
            let expected = self.get_contextual_type_for_argument(call, declaration)?;
            return self.return_value_of(declaration, expected, true);
        }
        if !token.written || !self.is_declaration_name_node(node) || !(self.is_variable_like(parent) || self.kind(parent) == k::JSX_ATTRIBUTE) {
            return None;
        }
        let initializer = match self.kind(parent) {
            k::JSX_ATTRIBUTE => {
                let value = self.initializer(parent);
                if value.is_some() && self.kind(value) == k::JSX_EXPRESSION {
                    self.expression(value)
                } else {
                    Node::NONE
                }
            }
            k::VARIABLE_DECLARATION | k::PARAMETER | k::BINDING_ELEMENT | k::PROPERTY_DECLARATION | k::PROPERTY_ASSIGNMENT => self.initializer(parent),
            _ => Node::NONE,
        };
        if initializer.is_none() || !u::is_function_like_declaration_kind(self.kind(initializer)) || self.body(initializer).is_none() {
            return None;
        }
        let expected = self.get_type_of_node(parent);
        self.return_value_of(initializer, expected, true)
    }

    /// `getFixInfo`
    fn return_value_of(&mut self, declaration: Node, expected: TypeId, function: bool) -> Option<ReturnValue> {
        let body = self.body(declaration);
        if self.kind(body) != k::BLOCK {
            return None;
        }
        let statements = self.elements(body, F::Statements);
        let &[statement] = statements.as_slice() else { return None };
        let arrow = self.kind(declaration) == k::ARROW_FUNCTION;
        // `{ label: value }` reads as a block with a labelled statement in it.
        let labelled = |checker: &Self, n: Node| {
            if checker.kind(n) != k::LABELED_STATEMENT {
                return None;
            }
            let inner = checker.child(n, F::Statement);
            (checker.kind(inner) == k::EXPRESSION_STATEMENT).then(|| (checker.child(n, F::Label), checker.expression(inner)))
        };
        if self.kind(statement) == k::EXPRESSION_STATEMENT {
            let expression = self.expression(statement);
            let t = self.get_type_of_node(expression);
            if !self.fixed_is_assignable(declaration, t, expected, function) {
                return None;
            }
            let written = self.node_text(expression);
            let parentheses = self.kind(expression) == k::OBJECT_LITERAL_EXPRESSION
                || self.kind(expression) == k::BINARY_EXPRESSION && self.operator(expression) == k::COMMA_TOKEN;
            return Some(ReturnValue { declaration, statement, expression: written, parentheses, wrap: false });
        }
        let (found, wrap) = if let Some(found) = labelled(self, statement) {
            (found, arrow)
        } else if self.kind(statement) == k::BLOCK {
            let inner = self.elements(statement, F::Statements);
            let &[only] = inner.as_slice() else { return None };
            (labelled(self, only)?, false)
        } else {
            return None;
        };
        let (label, value) = found;
        let name = self.text(label);
        let value_type = self.get_type_of_node(value);
        let property = self.create_symbol(sf::PROPERTY, name);
        self.links_mut(property).type_ = Some(value_type);
        let members = self.create_symbol_table();
        self.table_set(members, name, property);
        let object = self.create_anonymous_type(0, members, Default::default(), Default::default(), Default::default());
        if !self.fixed_is_assignable(declaration, object, expected, function) {
            return None;
        }
        let expression = [units("{ "), self.node_text(label), units(": "), self.node_text(value), units(" }")].concat();
        Some(ReturnValue { declaration, statement, expression, parentheses: true, wrap })
    }

    /// `checkFixedAssignableTo`
    fn fixed_is_assignable(&mut self, declaration: Node, mut t: TypeId, expected: TypeId, function: bool) -> bool {
        if function {
            let signature = self.get_signature_from_declaration(declaration);
            if self.has_modifier(declaration, mf::ASYNC) {
                t = self.create_promise_type(t);
            }
            let mut returning = self.signatures[signature as usize].clone();
            returning.resolved_return_type = Some(t);
            returning.resolved_type_predicate = Some(None);
            returning.instantiations = None;
            returning.erased_signature_cache = 0;
            returning.canonical_signature_cache = 0;
            returning.base_signature_cache = 0;
            returning.implementation_signature_cache = 0;
            returning.isolated_signature_type = 0;
            returning.optional_call_signature_cache = (0, 0);
            let returning = self.create_signature(returning);
            let members = self.create_symbol_table();
            t = self.create_anonymous_type(0, members, vec![returning].into(), Default::default(), Default::default());
        }
        self.is_type_assignable_to(t, expected)
    }

    pub(crate) fn fix_misc(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, length: u32, out: &mut Vec<CodeFix>) {
        if code == d::Module_0_declares_1_locally_but_it_is_not_exported.code {
            self.fix_not_exported(fixes, start, out);
        } else if code == d::Re_exporting_a_type_when_0_is_enabled_requires_using_export_type.code {
            self.fix_type_only_export(fixes, code, start, out);
        } else if code == d::_0_is_a_type_and_must_be_imported_using_a_type_only_import_when_verbatimModuleSyntax_is_enabled.code
            || code == d::_0_resolves_to_a_type_only_declaration_and_must_be_imported_using_a_type_only_import_when_verbatimModuleSyntax_is_enabled.code
        {
            self.fix_type_only_import(fixes, start, out);
        } else if code == d::A_type_only_import_can_specify_a_default_import_or_named_bindings_but_not_both.code {
            self.fix_split_type_only_import(fixes, start, out);
        } else if code == d::JSX_expressions_must_have_one_parent_element.code {
            self.fix_wrap_jsx(fixes, start, out);
        } else if code == d::Unexpected_token_Did_you_mean_or_gt.code || code == d::Unexpected_token_Did_you_mean_or_rbrace.code {
            self.fix_jsx_character(fixes, start, out);
        } else if code == d::Import_may_be_converted_to_a_default_import.code {
            self.fix_default_import(fixes, start, out);
        } else if code == d::Constructors_for_derived_classes_must_contain_a_super_call.code {
            self.fix_super_call(fixes, start, out);
        } else if code == d::The_return_type_of_an_async_function_or_method_must_be_the_global_Promise_T_type_Did_you_mean_to_write_Promise_0.code {
            self.fix_async_return_type(fixes, start, out);
        } else if code == d::Expected_1_argument_but_got_0_new_Promise_needs_a_JSDoc_hint_to_produce_a_resolve_that_can_be_called_without_arguments.code
            || code == d::Expected_0_arguments_but_got_1_Did_you_forget_to_include_void_in_your_type_argument_to_Promise.code
        {
            self.fix_void_promise(fixes, start, out);
        } else if code == d::JSDoc_types_can_only_be_used_inside_documentation_comments.code
            || code == d::_0_at_the_end_of_a_type_is_not_valid_TypeScript_syntax_Did_you_mean_to_write_1.code
            || code == d::_0_at_the_start_of_a_type_is_not_valid_TypeScript_syntax_Did_you_mean_to_write_1.code
        {
            self.fix_jsdoc_type(fixes, start, out);
        } else if code == d::await_expressions_are_only_allowed_at_the_top_level_of_a_file_when_that_file_is_a_module_but_this_file_has_no_imports_or_exports_Consider_adding_an_empty_export_to_make_this_file_a_module.code
            || code == d::await_using_statements_are_only_allowed_at_the_top_level_of_a_file_when_that_file_is_a_module_but_this_file_has_no_imports_or_exports_Consider_adding_an_empty_export_to_make_this_file_a_module.code
            || code == d::for_await_loops_are_only_allowed_at_the_top_level_of_a_file_when_that_file_is_a_module_but_this_file_has_no_imports_or_exports_Consider_adding_an_empty_export_to_make_this_file_a_module.code
        {
            let mut tracker = Tracker::default();
            let scope = self.source_file_node(fixes.file);
            self.insert_at_end_of_scope(fixes, &mut tracker, scope, &[(0, units("export {};"))]);
            self.fix_if_changed(fixes, tracker, "addEmptyExportDeclaration", description(d::Add_export_to_make_this_file_into_a_module, &[]), out);
        } else {
            self.fix_missing_constraint(fixes, start, length, out);
        }
    }

    fn source_of(&self, fixes: &Fixes, node: Node) -> Vec<u16> {
        fixes.text[self.fix_start(node) as usize..self.end(node) as usize].to_vec()
    }

    /// An import or export specifier as the printer writes it, without its `type`.
    fn specifier_text(&self, fixes: &Fixes, specifier: Node) -> Vec<u16> {
        let property = self.child(specifier, F::PropertyName);
        let first = if property.is_some() { property } else { self.name(specifier) };
        fixes.text[self.fix_start(first) as usize..self.end(specifier) as usize].to_vec()
    }

    fn braced(&self, fixes: &Fixes, specifiers: &[Node]) -> Vec<u16> {
        let mut text = units("{ ");
        for (i, &specifier) in specifiers.iter().enumerate() {
            if i > 0 {
                // Printed text is formatted with the request's settings.
                text.extend(units(if fixes.options.insert_space_after_comma_delimiter == Some(true) { ", " } else { "," }));
            }
            text.extend(self.specifier_text(fixes, specifier));
        }
        text.extend(units(" }"));
        text
    }

    /// `import` or `export`, its clause, and the module it names.
    fn module_statement(&mut self, fixes: &Fixes, head: &str, clause: &[u16], specifier: Node) -> Vec<u16> {
        let mut text = units(head);
        text.extend_from_slice(clause);
        if specifier.is_some() {
            text.extend(units(" from "));
            text.extend(self.source_of(fixes, specifier));
        }
        if self.probably_uses_semicolons(fixes.file) {
            text.push(u16::from(b';'));
        }
        text
    }

    /// `fixImportNonExportedMember`
    fn fix_not_exported(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        if !token.written || self.kind(token.node) != k::IDENTIFIER {
            return;
        }
        let mut import = self.parent(token.node);
        while import.is_some() && self.kind(import) != k::IMPORT_DECLARATION {
            import = self.parent(import);
        }
        if import.is_none() {
            return;
        }
        let specifier = self.child(import, F::ModuleSpecifier);
        if self.kind(specifier) != k::STRING_LITERAL {
            return;
        }
        let module = self.resolve_external_module_name(specifier, specifier, true);
        if module == 0 {
            return;
        }
        let target = self.source_file_of_module(module);
        if target.is_none() || self.program.files[target.file as usize].is_default_lib {
            return;
        }
        let name = self.text(token.node);
        let locals = self.node_locals(target);
        let local = if locals != 0 { self.table_get(locals, name) } else { 0 };
        if local == 0 {
            return;
        }
        let symbol = self.symbol(local);
        let Some(declaration) = Some(symbol.value_declaration).filter(|d| d.is_some()).or_else(|| symbol.declarations.first().copied()) else { return };
        let mut node = declaration;
        if self.kind(node) == k::VARIABLE_DECLARATION {
            let list = self.parent(node);
            let statement = self.parent(list);
            if self.kind(statement) == k::VARIABLE_STATEMENT && self.elements(list, F::Declarations).len() == 1 {
                node = statement;
            }
        }
        let is_type = matches!(self.kind(node), k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION | k::CLASS_DECLARATION | k::ENUM_DECLARATION);
        let isolated = self.program.options.isolated_modules();
        let written = self.source_of(fixes, token.node);
        let existing = self.elements(self.source_file_node(target.file), F::Statements).into_iter().rev().find(|&s| {
            self.kind(s) == k::EXPORT_DECLARATION && (self.tree(s).node(s.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY == 0 || is_type)
        });
        let source = &self.program.files[target.file as usize].text;
        let separator = units(if fixes.options.insert_space_after_comma_delimiter == Some(true) { ", " } else { "," });
        let mut tracker = Tracker::default();
        let modifiable = matches!(
            self.kind(node),
            k::FUNCTION_DECLARATION | k::CLASS_DECLARATION | k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION | k::ENUM_DECLARATION | k::VARIABLE_STATEMENT | k::MODULE_DECLARATION | k::IMPORT_EQUALS_DECLARATION
        );
        if let Some(export) = existing {
            let clause = self.child(export, F::ExportClause);
            let elements = if clause.is_some() && self.kind(clause) == k::NAMED_EXPORTS { self.elements(clause, F::Elements) } else { Vec::new() };
            let type_only = self.tree(export).node(export.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0;
            let allow_type = !type_only && (isolated || elements.iter().any(|&e| self.tree(e).node(e.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY != 0));
            let mut names: Vec<Vec<u16>> = elements.iter().map(|&e| source[self.fix_start(e) as usize..self.end(e) as usize].to_vec()).collect();
            let mut added = if allow_type && is_type { units("type ") } else { Vec::new() };
            added.extend_from_slice(&written);
            names.push(added);
            let mut text = units(if type_only { "export type { " } else { "export { " });
            text.extend(names.join(separator.as_slice()));
            text.extend(units(" }"));
            let module = self.child(export, F::ModuleSpecifier);
            if module.is_some() {
                text.extend(units(" from "));
                text.extend_from_slice(&source[self.fix_start(module) as usize..self.end(module) as usize]);
            }
            if self.probably_uses_semicolons(target.file) {
                text.push(u16::from(b';'));
            }
            tracker.changes.push((target.file, self.fix_start(export), self.end(export), text));
        } else if modifiable {
            let at = self.fix_start(node);
            tracker.changes.push((target.file, at, at, units("export ")));
        } else {
            return;
        }
        let module_name = self.text_u16(specifier).to_vec();
        self.fix_if_changed(fixes, tracker, "fixImportNonExportedMember", description(d::Export_0_from_module_1, &[&written, &module_name]), out);
    }

    /// Writes one statement over another and a second on the line after.
    fn replace_then_add(&self, fixes: &mut Fixes, tracker: &mut Tracker, statement: Node, mut first: Vec<u16>, mut second: Vec<u16>) {
        let end = self.end(statement);
        let start = self.fix_start(statement);
        // Text written at the start of a line takes the indentation the formatter would give it there.
        let indentation = {
            let options = fixes.options.clone();
            let mut cst = ferroedit_ts_services::cst::Cst::new(&mut fixes.tree, fixes.text);
            let keep = start == 0 || fixes.text[start as usize - 1] == 10;
            ferroedit_ts_services::formatting::indentation_at(&mut cst, start as usize, keep, &options)
        };
        if indentation > 0 {
            let options = &fixes.options;
            let width = indentation as usize;
            let mut leading = if options.convert_tabs_to_spaces {
                vec![32; width]
            } else {
                let tab = options.tab_size.max(1) as usize;
                let mut leading = vec![9; width / tab];
                leading.extend(std::iter::repeat_n(32, width % tab));
                leading
            };
            leading.extend(first);
            first = leading;
        }
        tracker.changes.push((fixes.file, start, end, first));
        let mut at = end as usize;
        while matches!(fixes.text.get(at), Some(9 | 32 | 13)) {
            at += 1;
        }
        if fixes.text.get(at) == Some(&10) {
            second.push(10);
            at += 1;
        } else {
            second.insert(0, 10);
            at = end as usize;
        }
        tracker.changes.push((fixes.file, at as u32, at as u32, second));
    }

    /// `convertToTypeOnlyExport`
    fn fix_type_only_export(&mut self, fixes: &mut Fixes<'p>, code: u32, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let specifier = if token.written { self.parent(token.node) } else { token.node };
        if specifier.is_none() || self.kind(specifier) != k::EXPORT_SPECIFIER {
            return;
        }
        let clause = self.parent(specifier);
        let declaration = self.parent(clause);
        let elements = self.elements(clause, F::Elements);
        let types: Vec<Node> = elements
            .iter()
            .copied()
            .filter(|&element| {
                let (from, to) = (self.fix_start(element), self.end(element));
                elements.len() == 1
                    || element == specifier
                    || self.diagnostics.iter().any(|diagnostic| {
                        diagnostic.code() == code && diagnostic.file == Some(fixes.file as usize) && diagnostic.start >= from && diagnostic.start + diagnostic.length <= to
                    })
            })
            .collect();
        let mut tracker = Tracker::default();
        if types.len() == elements.len() {
            let at = self.fix_start(clause);
            tracker.changes.push((fixes.file, at, at, units("type ")));
        } else {
            let values: Vec<Node> = elements.iter().copied().filter(|e| !types.contains(e)).collect();
            let module = self.child(declaration, F::ModuleSpecifier);
            let values = self.braced(fixes, &values);
            let types = self.braced(fixes, &types);
            // The printer's text for an `export` is formatted one level in.
            let options = &fixes.options;
            let indent = if options.convert_tabs_to_spaces { vec![32; options.indent_size.max(0) as usize] } else { vec![9] };
            let first = self.module_statement(fixes, "export ", &values, module);
            let mut second = indent;
            second.extend(self.module_statement(fixes, "export type ", &types, module));
            self.replace_then_add(fixes, &mut tracker, declaration, first, second);
        }
        self.fix_if_changed(fixes, tracker, "convertToTypeOnlyExport", description(d::Convert_to_type_only_export, &[]), out);
    }

    /// `convertToTypeOnlyImport`
    fn fix_type_only_import(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let found = if token.written { self.parent(token.node) } else { token.node };
        if found.is_none() {
            return;
        }
        match self.kind(found) {
            k::IMPORT_SPECIFIER => {
                let declaration = self.parent(self.parent(self.parent(found)));
                if self.kind(declaration) == k::IMPORT_DECLARATION && self.all_imports_are_types(declaration) {
                    let mut tracker = Tracker::default();
                    self.make_import_type_only(fixes, &mut tracker, declaration);
                    self.fix_if_changed(fixes, tracker, "convertToTypeOnlyImport", description(d::Use_import_type, &[]), out);
                }
                let property = self.child(found, F::PropertyName);
                let named = if property.is_some() { property } else { self.name(found) };
                let name = self.text_u16(named).to_vec();
                let mut text = units("type ");
                text.extend(self.specifier_text(fixes, found));
                let mut tracker = Tracker::default();
                tracker.changes.push((fixes.file, self.fix_start(found), self.end(found), text));
                self.fix_if_changed(fixes, tracker, "convertToTypeOnlyImport", description(d::Use_type_0, &[&name]), out);
            }
            k::IMPORT_DECLARATION if self.child(found, F::ImportClause).is_some() => {
                let mut tracker = Tracker::default();
                self.make_import_type_only(fixes, &mut tracker, found);
                self.fix_if_changed(fixes, tracker, "convertToTypeOnlyImport", description(d::Use_import_type, &[]), out);
            }
            _ => {}
        }
    }

    /// `canConvertImportDeclarationForSpecifier`
    fn all_imports_are_types(&mut self, declaration: Node) -> bool {
        let clause = self.child(declaration, F::ImportClause);
        if self.name(clause).is_some() {
            return false;
        }
        let bindings = self.child(clause, F::NamedBindings);
        let specifiers: Vec<Node> = self
            .elements(bindings, F::Elements)
            .into_iter()
            .filter(|&e| self.tree(e).node(e.id).bits & ferroedit_ts_syntax::ast::bits::TYPE_ONLY == 0)
            .collect();
        if specifiers.len() == 1 {
            return true;
        }
        let statements = self.elements(self.source_file_node(declaration.file), F::Statements);
        for specifier in specifiers {
            let local = self.get_symbol_of_declaration(specifier);
            let name = self.text_u16(self.name(specifier)).to_vec();
            let mut stack: Vec<Node> = statements.iter().copied().filter(|&s| s != declaration).collect();
            while let Some(node) = stack.pop() {
                stack.extend(self.children(node));
                if self.kind(node) != k::IDENTIFIER || self.text_u16(node) != name.as_slice() {
                    continue;
                }
                let symbol = self.get_symbol_at_location(node);
                if symbol == local && (self.symbol_is_value(symbol) || !self.is_valid_type_only_alias_use_site(node)) {
                    return false;
                }
            }
        }
        true
    }

    fn make_import_type_only(&mut self, fixes: &Fixes, tracker: &mut Tracker, declaration: Node) {
        let clause = self.child(declaration, F::ImportClause);
        let name = self.name(clause);
        let bindings = self.child(clause, F::NamedBindings);
        let module = self.child(declaration, F::ModuleSpecifier);
        let named = bindings.is_some() && self.kind(bindings) == k::NAMED_IMPORTS;
        let binding_text = if named {
            let elements = self.elements(bindings, F::Elements);
            self.braced(fixes, &elements)
        } else if bindings.is_some() {
            self.source_of(fixes, bindings)
        } else {
            Vec::new()
        };
        let text = if name.is_some() && bindings.is_some() {
            let default = self.source_of(fixes, name);
            let mut text = self.module_statement(fixes, "import type ", &default, module);
            text.push(10);
            text.extend(self.module_statement(fixes, "import type ", &binding_text, module));
            text
        } else {
            let clause = if name.is_some() { self.source_of(fixes, name) } else { binding_text };
            self.module_statement(fixes, "import type ", &clause, module)
        };
        tracker.changes.push((fixes.file, self.fix_start(declaration), self.end(declaration), text));
    }

    /// `splitTypeOnlyImport`
    fn fix_split_type_only_import(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let mut declaration = token.node;
        while declaration.is_some() && self.kind(declaration) != k::IMPORT_DECLARATION {
            declaration = self.parent(declaration);
        }
        if declaration.is_none() {
            return;
        }
        let clause = self.child(declaration, F::ImportClause);
        let name = self.name(clause);
        let bindings = self.child(clause, F::NamedBindings);
        if name.is_none() || bindings.is_none() {
            return;
        }
        let module = self.child(declaration, F::ModuleSpecifier);
        let default = self.source_of(fixes, name);
        let bindings = self.source_of(fixes, bindings);
        let first = self.module_statement(fixes, "import type ", &default, module);
        let second = self.module_statement(fixes, "import type ", &bindings, module);
        let mut tracker = Tracker::default();
        self.replace_then_add(fixes, &mut tracker, declaration, first, second);
        self.fix_if_changed(fixes, tracker, "splitTypeOnlyImport", description(d::Split_into_two_separate_import_declarations, &[]), out);
    }

    /// `wrapJsxInFragment`: elements side by side, which parse as a comma with nothing written.
    fn fix_wrap_jsx(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let element = if token.written { self.parent(token.node) } else { token.node };
        if element.is_none() {
            return;
        }
        let mut binary = self.parent(element);
        if binary.is_some() && self.kind(binary) != k::BINARY_EXPRESSION {
            binary = self.parent(binary);
        }
        if binary.is_none() || self.kind(binary) != k::BINARY_EXPRESSION {
            return;
        }
        let mut children = Vec::new();
        let mut current = binary;
        loop {
            let operator = self.child(current, F::OperatorToken);
            if self.kind(current) != k::BINARY_EXPRESSION || self.kind(operator) != k::COMMA_TOKEN || !self.node_is_missing(operator) {
                return;
            }
            children.push(self.child(current, F::Left));
            let right = self.child(current, F::Right);
            if matches!(self.kind(right), k::JSX_ELEMENT | k::JSX_EXPRESSION | k::JSX_SELF_CLOSING_ELEMENT | k::JSX_TEXT | k::JSX_FRAGMENT) {
                children.push(right);
                break;
            }
            current = right;
        }
        let mut text = units("<>");
        for child in children {
            let (from, to) = (self.fix_start(child) as usize, self.end(child) as usize);
            text.extend_from_slice(&fixes.text[from..to]);
        }
        text.extend(units("</>"));
        let mut tracker = Tracker::default();
        tracker.changes.push((fixes.file, self.fix_start(binary), self.end(binary), text));
        self.fix_if_changed(fixes, tracker, "wrapJsxInFragment", description(d::Wrap_in_JSX_fragment, &[]), out);
    }

    /// `fixInvalidJsxCharacters`: a `>` or `}` written as JSX text.
    fn fix_jsx_character(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        // TypeScript reads the character at `start` of the file's text without its leading trivia.
        let skipped = self.fix_start(self.source_file_node(fixes.file));
        let Some(&character) = fixes.text.get((skipped + start) as usize) else { return };
        let entity = match character {
            c if c == u16::from(b'>') => "&gt;",
            c if c == u16::from(b'}') => "&rbrace;",
            _ => return,
        };
        let quote = self.file_quote(fixes.file);
        let expression = vec![u16::from(b'{'), quote, character, quote, u16::from(b'}')];
        for (text, name, message) in [
            (expression, "fixInvalidJsxCharacters_expression", d::Wrap_invalid_character_in_an_expression_container),
            (units(entity), "fixInvalidJsxCharacters_htmlEntity", d::Convert_invalid_character_to_its_html_entity_code),
        ] {
            let mut tracker = Tracker::default();
            tracker.changes.push((fixes.file, start, start + 1, text));
            self.fix_if_changed(fixes, tracker, name, description(message, &[]), out);
        }
    }

    /// `useDefaultImport`
    fn fix_default_import(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        if !token.written || self.kind(token.node) != k::IDENTIFIER {
            return;
        }
        let parent = self.parent(token.node);
        let (import, specifier) = match self.kind(parent) {
            k::IMPORT_EQUALS_DECLARATION => {
                let reference = self.child(parent, F::ModuleReference);
                if self.kind(reference) != k::EXTERNAL_MODULE_REFERENCE {
                    return;
                }
                (parent, self.expression(reference))
            }
            k::NAMESPACE_IMPORT => {
                let import = self.parent(self.parent(parent));
                if self.kind(import) != k::IMPORT_DECLARATION {
                    return;
                }
                (import, self.child(import, F::ModuleSpecifier))
            }
            _ => return,
        };
        let mut text = units("import ");
        text.extend_from_slice(&fixes.text[self.fix_start(token.node) as usize..self.end(token.node) as usize]);
        text.extend(units(" from "));
        text.extend_from_slice(&fixes.text[self.fix_start(specifier) as usize..self.end(specifier) as usize]);
        if self.probably_uses_semicolons(fixes.file) {
            text.push(u16::from(b';'));
        }
        let mut tracker = Tracker::default();
        tracker.changes.push((fixes.file, self.fix_start(import), self.end(import), text));
        self.fix_if_changed(fixes, tracker, "useDefaultImport", description(d::Convert_to_default_import, &[]), out);
    }

    fn fix_super_call(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let constructor = if token.written { self.parent(token.node) } else { token.node };
        if constructor.is_none() || self.kind(constructor) != k::CONSTRUCTOR {
            return;
        }
        let body = self.child(constructor, F::Body);
        if body.is_none() {
            return;
        }
        let statements = self.elements(body, F::Statements);
        let (from, to) = (self.fix_start(body), self.end(body));
        let multiline = fixes.text[from as usize..to as usize].iter().any(|&c| c == 10 || c == 13);
        let mut tracker = Tracker::default();
        match statements.first() {
            Some(&first) if multiline => self.insert_before_statement(fixes, &mut tracker, first, units("super();")),
            _ => self.replace_block(fixes, &mut tracker, body, &[units("super();")], &[]),
        }
        self.fix_if_changed(fixes, tracker, "constructorForDerivedNeedSuperCall", description(d::Add_missing_super_call, &[]), out);
    }

    fn fix_async_return_type(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        if self.is_in_js_file(self.source_file_node(fixes.file)) {
            return;
        }
        let token = self.token_for(fixes, start);
        let mut function = token.node;
        while function.is_some() && !u::is_function_like_kind(self.kind(function)) {
            function = self.parent(function);
        }
        if function.is_none() {
            return;
        }
        let annotation = self.child(function, F::Type);
        if annotation.is_none() {
            return;
        }
        let returned = self.get_type_from_type_node(annotation);
        let mut promised = self.get_awaited_type(returned);
        if promised == 0 {
            promised = self.intrinsics.void;
        }
        let printed = self.type_to_node_string_in(promised, annotation);
        let text = self.formatted_type(fixes, &[units("Promise<"), printed, units(">")].concat(), self.fix_start(annotation));
        let mut tracker = Tracker::default();
        tracker.changes.push((fixes.file, self.fix_start(annotation), self.end(annotation), text));
        let (returned, promised) = (self.type_to_string(returned), self.type_to_string(promised));
        self.fix_if_changed(fixes, tracker, "fixReturnTypeInAsyncFunction", description(d::Replace_0_with_Promise_1, &[&returned, &promised]), out);
    }

    fn fix_void_promise(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let node = token.node;
        if !token.written || self.kind(node) != k::IDENTIFIER {
            return;
        }
        let call = self.parent(node);
        if self.kind(call) != k::CALL_EXPRESSION || self.expression(call) != node || !self.elements(call, F::Arguments).is_empty() {
            return;
        }
        let symbol = self.get_symbol_at_location(node);
        if symbol == 0 {
            return;
        }
        let declaration = self.symbol(symbol).value_declaration;
        if declaration.is_none() || self.kind(declaration) != k::PARAMETER {
            return;
        }
        let new = self.parent(self.parent(declaration));
        if self.kind(new) != k::NEW_EXPRESSION {
            return;
        }
        let javascript = self.is_in_js_file(declaration);
        let mut tracker = Tracker::default();
        let arguments = if javascript { Vec::new() } else { self.elements(new, F::TypeArguments) };
        if let Some(&argument) = arguments.first() {
            let parens = matches!(self.kind(argument), k::FUNCTION_TYPE | k::CONSTRUCTOR_TYPE | k::CONDITIONAL_TYPE);
            if parens {
                let at = self.pos(argument);
                tracker.changes.push((fixes.file, at, at, units("(")));
            }
            let at = self.end(argument);
            tracker.changes.push((fixes.file, at, at, units(if parens { ") | void" } else { " | void" })));
        } else {
            let signature = self.get_resolved_signature(call);
            let parameter = self.signatures[signature as usize].parameters.first().copied();
            let parameter_type = parameter.map(|p| self.get_type_of_symbol_at_location(p, new));
            if javascript {
                if parameter_type.is_none_or(|t| self.flags(t) & tf::ANY_OR_UNKNOWN != 0) {
                    let end = self.end(new);
                    tracker.changes.push((fixes.file, end, end, units(")")));
                    let at = ferroedit_ts_syntax::chars::skip_trivia(fixes.text, self.pos(new) as usize) as u32;
                    tracker.changes.push((fixes.file, at, at, units("/** @type {Promise<void>} */(")));
                }
            } else if parameter_type.is_none_or(|t| self.flags(t) & tf::UNKNOWN != 0) {
                let at = self.end(self.expression(new));
                tracker.changes.push((fixes.file, at, at, units("<void>")));
            }
        }
        self.fix_if_changed(fixes, tracker, "addVoidToPromise", description(d::Add_void_to_Promise_resolved_without_a_value, &[]), out);
    }

    fn fix_jsdoc_type(&mut self, fixes: &mut Fixes<'p>, start: u32, out: &mut Vec<CodeFix>) {
        let token = self.token_for(fixes, start);
        let mut declaration = token.node;
        while declaration.is_some()
            && !matches!(
                self.kind(declaration),
                k::AS_EXPRESSION
                    | k::CALL_SIGNATURE
                    | k::CONSTRUCT_SIGNATURE
                    | k::FUNCTION_DECLARATION
                    | k::GET_ACCESSOR
                    | k::INDEX_SIGNATURE
                    | k::MAPPED_TYPE
                    | k::METHOD_DECLARATION
                    | k::METHOD_SIGNATURE
                    | k::PARAMETER
                    | k::PROPERTY_DECLARATION
                    | k::PROPERTY_SIGNATURE
                    | k::SET_ACCESSOR
                    | k::TYPE_ALIAS_DECLARATION
                    | k::TYPE_ASSERTION_EXPRESSION
                    | k::VARIABLE_DECLARATION
            )
        {
            declaration = self.parent(declaration);
        }
        if declaration.is_none() {
            return;
        }
        let annotation = self.child(declaration, F::Type);
        if annotation.is_none() {
            return;
        }
        let nullable = self.kind(annotation) == k::JS_DOC_NULLABLE_TYPE;
        let written = self.node_text(annotation);
        let t = if nullable {
            let inner = self.child(annotation, F::Type);
            let t = self.get_type_from_type_node(inner);
            if t == self.intrinsics.never || t == self.intrinsics.void {
                t
            } else {
                // `?T` also admits `null`; `T?` only `undefined`.
                let postfix = self.fix_start(annotation) == self.fix_start(inner);
                let mut types = vec![t, self.intrinsics.undefined];
                if !postfix {
                    types.push(self.intrinsics.null);
                }
                self.get_union_type_ex(&types, union_reduction::LITERAL, 0, None, 0)
            }
        } else {
            self.get_type_from_type_node(annotation)
        };
        let mut types = vec![t];
        if nullable {
            let both = [t, self.intrinsics.undefined];
            types.push(if self.program.options.strict_null_checks() {
                self.get_union_type_ex(&both, union_reduction::LITERAL, 0, None, 0)
            } else {
                t
            });
        }
        for t in types {
            let printed = self.type_to_node_string_in(t, annotation);
            let text = self.formatted_type(fixes, &printed, self.fix_start(annotation));
            let mut tracker = Tracker::default();
            tracker.changes.push((fixes.file, self.fix_start(annotation), self.end(annotation), text));
            let name = self.type_to_string(t);
            self.fix_if_changed(fixes, tracker, "jdocTypes", description(d::Change_0_to_1, &[&written, &name]), out);
        }
    }

    fn fix_missing_constraint(&mut self, fixes: &mut Fixes<'p>, start: u32, length: u32, out: &mut Vec<CodeFix>) {
        let diagnostics = self.semantic_diagnostics(fixes.file as usize);
        let Some(diagnostic) = diagnostics.iter().find(|e| e.start == start && e.length == length) else { return };
        let code = d::This_type_parameter_might_need_an_extends_0_constraint.code;
        let Some(related) = diagnostic.related.iter().find(|r| r.message.code == code) else { return };
        let Some(file) = related.file else { return };
        if file != fixes.file as usize {
            return;
        }
        let count = self.program.files[file].tree.nodes.len() as u32;
        let found = (1..count).map(|id| Node { file: fixes.file, id }).find(|&n| {
            self.end(n) == related.start + related.length && self.fix_start(n) == related.start
        });
        let Some(mut declaration) = found else { return };
        if self.kind(declaration) == k::IDENTIFIER && self.kind(self.parent(declaration)) == k::TYPE_PARAMETER {
            declaration = self.parent(declaration);
        }
        if self.kind(declaration) != k::TYPE_PARAMETER || self.kind(self.parent(declaration)) == k::MAPPED_TYPE {
            return;
        }
        let token = self.token_for(fixes, start);
        let constraint = self.constraint_for(token.node);
        let mut tracker = Tracker::default();
        let name = self.name(declaration);
        match constraint {
            Some(constraint) => {
                let printed = self.type_to_node_string(constraint, 0);
                let mut text = self.text_u16(name).to_vec();
                text.extend(units(" extends "));
                text.extend(self.formatted_type(fixes, &printed, self.fix_start(declaration)));
                let default = self.child(declaration, F::Default);
                if default.is_some() {
                    text.extend(units(" = "));
                    text.extend(self.node_text(default));
                }
                tracker.changes.push((fixes.file, self.fix_start(declaration), self.end(declaration), text));
            }
            None => return,
        }
        self.fix_if_changed(fixes, tracker, "addMissingConstraint", description(d::Add_extends_constraint, &[]), out);
    }

    /// `tryGetConstraintType`
    fn constraint_for(&mut self, node: Node) -> Option<TypeId> {
        let parent = self.parent(node);
        if parent.is_some() && super::signature_help::is_type_node_kind(self.kind(parent)) {
            // `getTypeArgumentConstraint`
            let reference = self.parent(parent);
            if !matches!(self.kind(reference), k::TYPE_REFERENCE | k::EXPRESSION_WITH_TYPE_ARGUMENTS | k::IMPORT_TYPE) {
                return None;
            }
            let t = self.get_type_from_type_node(reference);
            let parameters = self.get_type_parameters_for_type_reference(reference, t)?;
            let arguments = self.elements(reference, F::TypeArguments);
            let index = arguments.iter().position(|&a| a == parent)?;
            let constraint = self.get_constraint_of_type_parameter(*parameters.get(index)?)?;
            let given: Vec<TypeId> = arguments.iter().map(|&a| self.get_type_from_type_node(a)).collect();
            let mapper = self.create_type_mapper(parameters.clone(), Some(given.into()));
            return Some(self.instantiate_type(constraint, mapper));
        }
        if u::is_expression_node(self.tree(node), node.id) {
            if let Some(t) = self.get_contextual_type(node, 0) {
                return Some(t);
            }
        }
        Some(self.get_type_of_node(node))
    }
}
