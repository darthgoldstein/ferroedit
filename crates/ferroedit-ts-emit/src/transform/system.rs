//! `transformSystemModule`: the file as the body of a `System.register` call. Its variables are
//! declared ahead of the body, its functions are hoisted and exported at once, and what it
//! imports is assigned by the setters.

use ferroedit_ts_syntax::ast::{bits, flags, NodeId};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::{units, CommonJs, Info};
use crate::factory::visit_each_child;
use crate::node::emit as ef;
use crate::transform::flatten::Flattener;

/// The modules the file needs under one name, with what imports each.
struct Group {
    specifier: NodeId,
    imports: Vec<NodeId>,
}

impl CommonJs<'_> {
    pub(super) fn system(&mut self, external: bool) {
        let root = self.f.tree.root;
        let statements = self.elements(root, F::Statements);
        let info = self.collect(&statements);
        self.export_function = self.unique("exports");
        self.context = self.unique("context");
        let helper_import = if external || self.options.common_js { self.helper_import(&statements) } else { None };
        // `transformSystemModule` does not add the helpers that it asks for itself.
        let helpers = self.f.helpers.clone();

        // What the setters assign, the helpers first.
        let mut imports: Vec<NodeId> = helper_import.iter().map(|&(import, _)| import).collect();
        imports.extend(statements.iter().copied().filter(|&s| self.is_external_import(s)));
        // The names of the modules are given out in the order they are declared in.
        for &import in &imports {
            if self.kind(import) == k::IMPORT_DECLARATION && self.child(import, F::ImportClause) != 0 {
                self.local_name(import);
            }
        }
        let groups = self.group(&imports);

        let prologue = statements
            .iter()
            .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
            .count();
        // What an earlier transform put ahead of the statements is copied with the directives.
        let copied = prologue + statements[prologue..].iter().take_while(|&&s| self.f.custom_prologue.contains(&s)).count();
        let mut body = statements[..prologue].to_vec();
        let strict = units("use strict");
        if (self.options.always_strict || external) && !body.iter().any(|&s| self.f.tree.text(self.child(s, F::Expression)) == strict.as_slice()) {
            let text = self.f.string(&strict);
            let statement = self.statement(text);
            self.f.info(statement).starts_on_new_line = Some(true);
            body.push(statement);
        }
        let prologue_end = body.len();
        for &statement in &statements[prologue..copied] {
            self.system_statement(statement, true, &mut body);
        }

        let context = self.context_name();
        let again = self.context_name();
        let id = self.identifier("id");
        let id = self.access(again, id);
        let value = self.binary(context, k::AMPERSAND_AMPERSAND_TOKEN, id);
        let declaration = self.declaration(&units("__moduleName"), value);
        body.push(self.declarations(vec![declaration], false));

        let mut execute = Vec::new();
        if let Some((import, _)) = &helper_import {
            self.system_statement(*import, true, &mut execute);
        }
        for &statement in &statements[copied..] {
            self.system_statement(statement, true, &mut execute);
        }
        body.append(&mut self.functions);
        if !self.hoisted.is_empty() {
            let declarations = std::mem::take(&mut self.hoisted)
                .into_iter()
                .map(|name| self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name)]))
                .collect();
            let statement = self.declarations(declarations, false);
            body.insert(prologue_end, statement);
        }
        let export_star = self.export_star_if_needed(&info, &statements, &imports, &mut body);
        let setters = self.setters(export_star.as_deref(), &groups);

        // Where nothing was copied ahead of it, the body keeps the place of the statements it was
        // made from, which its closing brace is mapped to.
        let list = self.f.tree.list(root, F::Statements).filter(|_| copied == 0).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(execute, list.0, list.1);
        let block = self.f.make(k::BLOCK, &[(F::Statements, slot)]);
        self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
        let mut execute = self.function_of(Vec::new(), block);
        if statements.iter().any(|&s| self.awaits(s)) {
            let token = self.f.token(k::ASYNC_KEYWORD);
            let modifiers = self.f.list(vec![token]);
            execute = self.f.update(execute, &[(F::Modifiers, modifiers)]);
        }
        let setters = self.property("setters", setters);
        let execute = self.property("execute", execute);
        let module = self.object(vec![setters, execute], true);
        body.push(self.f.make(k::RETURN_STATEMENT, &[(F::Expression, module)]));

        // The helpers that were called are members of what was imported.
        if let Some((_, name)) = helper_import {
            for reference in std::mem::take(&mut self.f.helper_references) {
                let module = self.f.identifier(&name);
                let member = self.f.tree.text(reference).to_vec();
                let member = self.f.identifier(&member);
                let access = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, module), (F::Name, member)]);
                self.substitutions.insert(reference, access);
            }
        }

        self.f.helpers = helpers;
        let body = self.block(body, true);
        // The helpers stay at the head of the one file that the program is written as.
        if !self.options.bundle {
            self.f.module_body = body;
        }
        let export = self.f.identifier(&self.export_function.clone());
        let context = self.context_name();
        let parameters = vec![self.parameter(export), self.parameter(context)];
        let function = self.function_of(parameters, body);
        let dependencies: Vec<NodeId> = groups.iter().map(|g| g.specifier).collect();
        let dependencies = self.f.list(dependencies);
        let dependencies = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, dependencies)]);
        let name = self.options.bundle_name.clone().or_else(|| self.parsed.module_name.clone());
        let mut arguments: Vec<NodeId> = name.map(|name| self.f.string(&name)).into_iter().collect();
        arguments.push(dependencies);
        arguments.push(function);
        let register = self.method("System", "register", arguments);
        let register = self.statement(register);
        let list = self.f.tree.list(root, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(vec![register], list.0, list.1);
        self.f.tree.root = self.f.update(root, &[(F::Statements, slot)]);
        let root = self.f.tree.root;
        self.f.add_emit_flags(root, ef::NO_TRAILING_COMMENTS);
    }

    fn context_name(&mut self) -> NodeId {
        let name = self.context.clone();
        self.f.identifier(&name)
    }

    fn is_external_import(&self, statement: NodeId) -> bool {
        match self.kind(statement) {
            k::IMPORT_DECLARATION => true,
            k::IMPORT_EQUALS_DECLARATION => self.kind(self.child(statement, F::ModuleReference)) == k::EXTERNAL_MODULE_REFERENCE,
            k::EXPORT_DECLARATION => self.child(statement, F::ModuleSpecifier) != 0,
            _ => false,
        }
    }

    /// `getLocalNameForExternalImport`
    fn local_name(&mut self, import: NodeId) -> Option<Vec<u16>> {
        match self.kind(import) {
            k::IMPORT_DECLARATION => {
                let clause = self.child(import, F::ImportClause);
                if clause == 0 {
                    return None;
                }
                let bindings = self.child(clause, F::NamedBindings);
                if self.child(clause, F::Name) == 0 && bindings != 0 && self.kind(bindings) == k::NAMESPACE_IMPORT {
                    return Some(self.text(self.child(bindings, F::Name)));
                }
                Some(self.module_name(import))
            }
            k::IMPORT_EQUALS_DECLARATION => Some(self.text(self.child(import, F::Name))),
            _ => {
                let clause = self.child(import, F::ExportClause);
                if clause != 0 && self.kind(clause) == k::NAMESPACE_EXPORT {
                    let name = self.child(clause, F::Name);
                    if self.kind(name) != k::STRING_LITERAL && self.text(name) != units("default") {
                        return Some(self.text(name));
                    }
                }
                Some(self.module_name(import))
            }
        }
    }

    fn group(&mut self, imports: &[NodeId]) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        for &import in imports {
            let specifier = self.specifier_of(import);
            if specifier == 0 || self.kind(specifier) != k::STRING_LITERAL {
                continue;
            }
            // Grouped by the name the module is asked for by.
            let specifier = self.module_specifier(specifier);
            let text = self.text(specifier);
            match groups.iter_mut().find(|g| self.f.tree.text(g.specifier) == text.as_slice()) {
                Some(group) => group.imports.push(import),
                None => groups.push(Group { specifier, imports: vec![import] }),
            }
        }
        groups
    }

    // ---- export * ----------------------------------------------------------------------------

    /// `addExportStarIfNeeded`: the function a setter hands a whole module to, and its name.
    fn export_star_if_needed(&mut self, info: &Info, statements: &[NodeId], imports: &[NodeId], body: &mut Vec<NodeId>) -> Option<Vec<u16>> {
        if !statements.iter().any(|&s| self.exports_star(s)) {
            return None;
        }
        let none = info.names.is_empty() && info.functions.is_empty() && self.specifiers.is_empty();
        if none && !imports.iter().any(|&i| self.kind(i) == k::EXPORT_DECLARATION && self.child(i, F::ExportClause) != 0) {
            return Some(self.export_star(None, body));
        }
        let mut names = Vec::new();
        for &name in &info.names {
            if self.text(name) != units("default") {
                names.push(self.text(name));
            }
        }
        for &function in &info.functions {
            if !self.has_modifier(function, k::DEFAULT_KEYWORD) {
                names.push(self.text(self.child(function, F::Name)));
            }
        }
        let properties = names
            .into_iter()
            .map(|name| {
                let key = self.f.string(&name);
                let yes = self.f.token(k::TRUE_KEYWORD);
                self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, key), (F::Initializer, yes)])
            })
            .collect();
        let object = self.object(properties, true);
        let storage = self.unique("exportedNames");
        let declaration = self.declaration(&storage, object);
        body.push(self.declarations(vec![declaration], false));
        Some(self.export_star(Some(storage), body))
    }

    fn export_star(&mut self, local_names: Option<Vec<u16>>, body: &mut Vec<NodeId>) -> Vec<u16> {
        let name = self.unique("exportStar");
        let n = self.identifier("n");
        let default = self.string("default");
        let mut condition = self.binary(n, k::EXCLAMATION_EQUALS_EQUALS_TOKEN, default);
        if let Some(storage) = local_names {
            let storage = self.f.identifier(&storage);
            let has = self.identifier("hasOwnProperty");
            let has = self.access(storage, has);
            let n = self.identifier("n");
            let call = self.call(has, vec![n]);
            let token = k::EXCLAMATION_TOKEN;
            let not = self.f.make(k::PREFIX_UNARY_EXPRESSION, &[(F::Operand, call)]);
            self.f.tree.node_mut(not).aux = u32::from(token);
            condition = self.binary(condition, k::AMPERSAND_AMPERSAND_TOKEN, not);
        }
        let element = |t: &mut Self, object: &str| {
            let object = t.identifier(object);
            let n = t.identifier("n");
            t.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, object), (F::ArgumentExpression, n)])
        };
        let target = element(self, "exports");
        let value = element(self, "m");
        let assignment = self.assign(target, value);
        let assignment = self.statement(assignment);
        let test = self.f.make(k::IF_STATEMENT, &[(F::Expression, condition), (F::ThenStatement, assignment)]);
        self.f.add_emit_flags(test, ef::SINGLE_LINE);

        let empty = self.object(Vec::new(), false);
        let exports = self.declaration(&units("exports"), empty);
        let exports = self.declarations(vec![exports], false);
        let n = self.identifier("n");
        let n = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, n)]);
        let list = self.f.list(vec![n]);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, list)]);
        let m = self.identifier("m");
        let inner = self.block(vec![test], true);
        let each = self.f.make(k::FOR_IN_STATEMENT, &[(F::Initializer, list), (F::Expression, m), (F::Statement, inner)]);
        let export = self.f.identifier(&self.export_function.clone());
        let exports_name = self.identifier("exports");
        let publish = self.call(export, vec![exports_name]);
        let publish = self.statement(publish);
        let block = self.block(vec![exports, each, publish], true);
        let m = self.identifier("m");
        let parameter = self.parameter(m);
        let parameters = self.f.list(vec![parameter]);
        let function_name = self.f.identifier(&name);
        body.push(self.f.make(k::FUNCTION_DECLARATION, &[(F::Name, function_name), (F::Parameters, parameters), (F::Body, block)]));
        name
    }

    // ---- setters -----------------------------------------------------------------------------

    fn setters(&mut self, export_star: Option<&[u16]>, groups: &[Group]) -> NodeId {
        let mut setters = Vec::new();
        for group in groups {
            let mut local = None;
            for &import in &group.imports {
                local = self.local_name(import);
                if local.is_some() {
                    break;
                }
            }
            let parameter = self.unique(&local.map(|l| String::from_utf16_lossy(&l)).unwrap_or_default());
            let mut statements = Vec::new();
            for &import in &group.imports {
                match self.kind(import) {
                    k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION => {
                        let Some(name) = self.local_name(import) else { continue };
                        let target = self.f.identifier(&name);
                        let value = self.f.identifier(&parameter);
                        let assignment = self.assign(target, value);
                        statements.push(self.statement(assignment));
                        if self.has_modifier(import, k::EXPORT_KEYWORD) {
                            let key = self.f.string(&name);
                            let value = self.f.identifier(&parameter);
                            let call = self.export_call(key, value);
                            statements.push(self.statement(call));
                        }
                    }
                    _ => {
                        let clause = self.child(import, F::ExportClause);
                        let call = if clause == 0 {
                            let Some(star) = export_star else { continue };
                            let callee = self.f.identifier(star);
                            let value = self.f.identifier(&parameter);
                            self.call(callee, vec![value])
                        } else if self.kind(clause) == k::NAMED_EXPORTS {
                            let mut properties = Vec::new();
                            for specifier in self.elements(clause, F::Elements) {
                                let name = self.child(specifier, F::Name);
                                let property = self.child(specifier, F::PropertyName);
                                let property = if property != 0 { property } else { name };
                                let key = self.text(name);
                                let key = self.f.string(&key);
                                let member = self.text(property);
                                let member = self.f.string(&member);
                                let object = self.f.identifier(&parameter);
                                let value = self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, object), (F::ArgumentExpression, member)]);
                                properties.push(self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, key), (F::Initializer, value)]));
                            }
                            let object = self.object(properties, true);
                            let callee = self.f.identifier(&self.export_function.clone());
                            self.call(callee, vec![object])
                        } else {
                            let name = self.text(self.child(clause, F::Name));
                            let key = self.f.string(&name);
                            let value = self.f.identifier(&parameter);
                            self.export_call(key, value)
                        };
                        statements.push(self.statement(call));
                    }
                }
            }
            let body = self.block(statements, true);
            let name = self.f.identifier(&parameter);
            let parameter = self.parameter(name);
            setters.push(self.function_of(vec![parameter], body));
        }
        let list = self.f.list(setters);
        let array = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, list)]);
        self.f.tree.node_mut(array).bits |= bits::MULTI_LINE;
        array
    }

    /// `exports_1(name, value)`
    pub(super) fn export_call(&mut self, name: NodeId, value: NodeId) -> NodeId {
        let callee = self.f.identifier(&self.export_function.clone());
        self.call(callee, vec![name, value])
    }

    /// `createExportExpression`: the call keeps the comments of what it exports.
    pub(super) fn system_export(&mut self, name: NodeId, value: NodeId) -> NodeId {
        let key = if self.kind(name) == k::STRING_LITERAL {
            name
        } else {
            let text = self.text(name);
            self.f.string(&text)
        };
        let range = {
            let node = self.f.tree.node(value);
            self.f.nodes.get(&value).and_then(|e| e.comment_range).unwrap_or((node.pos, node.end))
        };
        self.f.add_emit_flags(value, ef::NO_COMMENTS);
        let call = self.export_call(key, value);
        if range.0 as i32 >= 0 {
            self.f.info(call).comment_range = Some(range);
        }
        call
    }

    // ---- statements --------------------------------------------------------------------------

    /// Whether the statement awaits outside of a function (`ContainsAwait`).
    fn awaits(&self, n: NodeId) -> bool {
        let kind = self.kind(n);
        if kind == k::AWAIT_EXPRESSION || kind == k::FOR_OF_STATEMENT && self.child(n, F::AwaitModifier) != 0 {
            return true;
        }
        !ferroedit_ts_syntax::utilities::is_function_like_kind(kind) && self.f.tree.for_each_child(n, &mut |child| self.awaits(child))
    }

    /// Whether the variables of a list are declared ahead of the body. A list of the file is;
    /// one of a block or a loop is where it is not block scoped.
    fn hoists(&self, list: NodeId, at_file: bool) -> bool {
        at_file || self.f.tree.flags(list) & flags::BLOCK_SCOPED == 0
    }

    /// What a statement of the file is written as, and of the statements within it
    /// (`topLevelNestedVisitor`).
    pub(super) fn system_statement(&mut self, n: NodeId, at_file: bool, out: &mut Vec<NodeId>) {
        match self.kind(n) {
            k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION => {
                if self.kind(n) == k::IMPORT_DECLARATION && self.child(n, F::ImportClause) == 0 {
                    return;
                }
                if let Some(name) = self.local_name(n) {
                    let name = self.f.identifier(&name);
                    self.hoisted.push(name);
                }
                self.exports_of_import(n, out);
            }
            k::EXPORT_DECLARATION => {}
            k::EXPORT_ASSIGNMENT => {
                if self.f.tree.node(n).bits & bits::EXPORT_EQUALS == 0 {
                    let expression = self.child(n, F::Expression);
                    let value = self.one(expression);
                    let name = self.identifier("default");
                    let statement = self.export_statement(name, value, 0, true, false);
                    out.push(statement);
                }
            }
            k::VARIABLE_STATEMENT => self.system_variables(n, at_file, out),
            k::FUNCTION_DECLARATION => {
                let new = self.function_declaration(n);
                self.functions.push(new);
                let mut exports = std::mem::take(&mut self.functions);
                self.exports_of_hoisted(n, &mut exports);
                self.functions = exports;
            }
            k::CLASS_DECLARATION => self.system_class(n, out),
            k::FOR_STATEMENT => {
                let initializer = self.child(n, F::Initializer);
                let mut new = n;
                if initializer != 0 {
                    let value = if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST && self.hoists(initializer, false) {
                        self.for_initializer(initializer)
                    } else if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST {
                        self.one(initializer)
                    } else {
                        let holder = self.expression_field(n, F::Initializer, true);
                        self.child(holder, F::Initializer)
                    };
                    new = self.f.update(new, &[(F::Initializer, value)]);
                }
                let condition = self.child(n, F::Condition);
                if condition != 0 {
                    let condition = self.one(condition);
                    new = self.f.update(new, &[(F::Condition, condition)]);
                }
                if self.child(n, F::Incrementor) != 0 {
                    new = self.expression_field(new, F::Incrementor, true);
                }
                new = self.lifted_field(new, F::Statement);
                out.push(new);
            }
            k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT => {
                let initializer = self.child(n, F::Initializer);
                let value = if self.kind(initializer) == k::VARIABLE_DECLARATION_LIST && self.hoists(initializer, false) {
                    self.for_initializer(initializer)
                } else {
                    self.one(initializer)
                };
                let expression = self.child(n, F::Expression);
                let expression = self.one(expression);
                let new = self.f.update(n, &[(F::Initializer, value), (F::Expression, expression)]);
                out.push(self.lifted_field(new, F::Statement));
            }
            _ => self.nested_statement(n, at_file, out),
        }
    }

    /// `appendExportsOfImportDeclaration` and `appendExportsOfImportEqualsDeclaration`
    fn exports_of_import(&mut self, n: NodeId, out: &mut Vec<NodeId>) {
        if self.export_equals != 0 {
            return;
        }
        let mut names = Vec::new();
        if self.kind(n) == k::IMPORT_EQUALS_DECLARATION {
            names.push(self.child(n, F::Name));
        } else {
            let clause = self.child(n, F::ImportClause);
            let default = self.child(clause, F::Name);
            if default != 0 {
                names.push(default);
            }
            let bindings = self.child(clause, F::NamedBindings);
            if bindings != 0 && self.kind(bindings) == k::NAMESPACE_IMPORT {
                names.push(self.child(bindings, F::Name));
            } else if bindings != 0 {
                for element in self.elements(bindings, F::Elements) {
                    names.push(self.child(element, F::Name));
                }
            }
        }
        for name in names {
            let text = self.text(name);
            self.exports_of(&text, name, &mut Default::default(), false, out);
        }
    }

    /// `visitVariableStatement`
    fn system_variables(&mut self, n: NodeId, at_file: bool, out: &mut Vec<NodeId>) {
        let list = self.child(n, F::DeclarationList);
        if !self.hoists(list, at_file) {
            out.push(self.one(n));
            return;
        }
        if self.f.tree.flags(list) & flags::USING != 0 {
            self.unsupported = true;
        }
        let exported = self.has_modifier(n, k::EXPORT_KEYWORD);
        let declarations = self.elements(list, F::Declarations);
        let mut expressions = Vec::new();
        for &declaration in &declarations {
            if self.child(declaration, F::Initializer) != 0 {
                expressions.extend(self.initialized(declaration, exported));
            } else {
                self.hoist_binding(declaration);
            }
        }
        if !expressions.is_empty() {
            let mut value = expressions[0];
            for &next in &expressions[1..] {
                value = self.binary(value, k::COMMA_TOKEN, next);
            }
            let statement = self.statement(value);
            self.f.range_of(statement, n);
            out.push(statement);
        }
        if self.export_equals == 0 {
            for declaration in declarations {
                if self.child(declaration, F::Initializer) != 0 {
                    self.exports_of_binding(declaration, out);
                }
            }
        }
    }

    fn exports_of_binding(&mut self, declaration: NodeId, out: &mut Vec<NodeId>) {
        let name = self.child(declaration, F::Name);
        if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
            for element in self.elements(name, F::Elements) {
                if self.kind(element) == k::BINDING_ELEMENT {
                    self.exports_of_binding(element, out);
                }
            }
        } else if !self.f.is_temporary(name) {
            let text = self.text(name);
            let location = if self.parsed_node(name) { name } else { 0 };
            self.exports_of(&text, location, &mut Default::default(), false, out);
        }
    }

    /// The names a declaration without a value binds.
    fn hoist_binding(&mut self, declaration: NodeId) {
        let name = self.child(declaration, F::Name);
        if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
            for element in self.elements(name, F::Elements) {
                if self.kind(element) == k::BINDING_ELEMENT {
                    self.hoist_binding(element);
                }
            }
        } else {
            let name = self.hoisted_name(name);
            self.hoisted.push(name);
        }
    }

    fn hoisted_name(&mut self, name: NodeId) -> NodeId {
        if self.f.is_temporary(name) { name } else { self.f.clone_node(name) }
    }

    /// `transformInitializedVariable`: the assignments a declaration with a value is.
    fn initialized(&mut self, declaration: NodeId, exported: bool) -> Vec<NodeId> {
        let name = self.child(declaration, F::Name);
        if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
            self.declaring = exported;
            self.system_declaring = true;
            let expressions = self.flatten_declaration(declaration);
            self.system_declaring = false;
            self.declaring = false;
            return expressions;
        }
        let initializer = self.child(declaration, F::Initializer);
        let value = self.one(initializer);
        let hoisted = self.hoisted_name(name);
        self.hoisted.push(hoisted);
        let assignment = self.assign(name, value);
        vec![if exported { self.system_export(name, assignment) } else { assignment }]
    }

    /// `createVariableAssignment`, for a part of a pattern.
    pub(super) fn system_declared(&mut self, target: NodeId, value: NodeId, location: NodeId) -> NodeId {
        let hoisted = self.hoisted_name(target);
        self.hoisted.push(hoisted);
        let assignment = self.assign(target, value);
        if location != 0 {
            self.f.range_of(assignment, location);
        }
        if self.declaring { self.system_export(target, assignment) } else { assignment }
    }

    fn for_initializer(&mut self, list: NodeId) -> NodeId {
        let mut expressions = Vec::new();
        for declaration in self.elements(list, F::Declarations) {
            if self.child(declaration, F::Initializer) != 0 {
                expressions.extend(self.initialized(declaration, false));
                continue;
            }
            // A pattern without a value is taken apart from nothing.
            let name = self.child(declaration, F::Name);
            if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
                expressions.extend(self.initialized(declaration, false));
            } else {
                expressions.push(name);
            }
            self.hoist_binding(declaration);
        }
        let Some((&first, rest)) = expressions.split_first() else { return self.f.make(k::OMITTED_EXPRESSION, &[]) };
        rest.iter().fold(first, |joined, &next| self.binary(joined, k::COMMA_TOKEN, next))
    }

    /// `visitClassDeclaration`: `C = class C {}`
    fn system_class(&mut self, n: NodeId, out: &mut Vec<NodeId>) {
        let name = self.child(n, F::Name);
        let local = if name != 0 { self.text(name) } else { self.default_name(n) };
        let hoisted = self.f.identifier(&local);
        self.hoisted.push(hoisted);
        let new = visit_each_child(self, n);
        let modifiers: Vec<NodeId> =
            self.elements(new, F::Modifiers).into_iter().filter(|&m| !matches!(self.kind(m), k::EXPORT_KEYWORD | k::DEFAULT_KEYWORD)).collect();
        let modifiers = if modifiers.is_empty() { 0 } else { self.f.list(modifiers) };
        let heritage = self.f.tree.slot(new, F::HeritageClauses);
        let members = self.f.tree.slot(new, F::Members);
        let class_name = self.child(new, F::Name);
        let class = self.f.make(k::CLASS_EXPRESSION, &[(F::Modifiers, modifiers), (F::Name, class_name), (F::HeritageClauses, heritage), (F::Members, members)]);
        self.f.range_of(class, n);
        let target = self.f.identifier(&local);
        let assignment = self.assign(target, class);
        let statement = self.statement(assignment);
        self.f.range_of(statement, n);
        out.push(statement);
        self.exports_of_hoisted(n, out);
    }
}
