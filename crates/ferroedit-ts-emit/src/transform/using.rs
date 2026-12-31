//! `using` and `await using` for targets that have neither (`transformESNext`): the statements
//! that follow one run in a `try` whose `finally` disposes of what was declared.

use ferroedit_ts_syntax::ast::{bits, flags, NodeId};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::helpers as h;
use super::Options;
use crate::factory::{visit_each_child, Factory, Visited, Visitor};

const ESNEXT: u32 = 99;

struct Using<'a> {
    f: &'a mut Factory,
    /// The names the file's statements were moved into its `try` with: those hoisted by `var`,
    /// those declared by `export let`, and those an `export { }` lists, by their text.
    hoisted: Vec<NodeId>,
    exported: Vec<NodeId>,
    specifiers: Vec<(Vec<u16>, NodeId)>,
    default_binding: Option<Vec<u16>>,
    export_equals: Option<Vec<u16>>,
    unsupported: bool,
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Whether the file was transformed as far as it asks: `false` where a construct is not ported.
pub fn transform(f: &mut Factory, options: &Options) -> bool {
    let root = f.tree.root;
    if options.target >= ESNEXT || f.tree.is_declaration_file || !holds_using(f, root) {
        return true;
    }
    let mut t = Using { f, hoisted: Vec::new(), exported: Vec::new(), specifiers: Vec::new(), default_binding: None, export_equals: None, unsupported: false };
    t.source_file();
    !t.unsupported
}

fn holds_using(f: &Factory, node: NodeId) -> bool {
    f.tree.kind(node) == k::VARIABLE_DECLARATION_LIST && f.tree.flags(node) & flags::USING != 0
        || f.tree.for_each_child(node, &mut |child| holds_using(f, child))
}

impl Visitor for Using<'_> {
    fn factory(&mut self) -> &mut Factory {
        self.f
    }

    fn visit(&mut self, n: NodeId) -> Visited {
        match self.kind(n) {
            k::BLOCK => Visited::One(self.block_statements(n)),
            k::FOR_STATEMENT => Visited::One(self.for_statement(n)),
            k::FOR_OF_STATEMENT => Visited::One(self.for_of_statement(n)),
            k::SWITCH_STATEMENT => self.switch_statement(n),
            _ => Visited::One(visit_each_child(self, n)),
        }
    }
}

impl Using<'_> {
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

    fn visit_into(&mut self, n: NodeId, out: &mut Vec<NodeId>) {
        match self.visit(n) {
            Visited::One(e) => out.push(e),
            Visited::Many(e) => out.extend(e),
            Visited::Removed => {}
        }
    }

    // ---- the pieces --------------------------------------------------------------------------

    fn identifier(&mut self, text: &str) -> NodeId {
        self.f.identifier(&units(text))
    }

    fn name(&mut self, text: &[u16]) -> NodeId {
        self.f.identifier(text)
    }

    fn assign(&mut self, left: NodeId, right: NodeId) -> NodeId {
        let token = self.f.token(k::EQUALS_TOKEN);
        self.f.make(k::BINARY_EXPRESSION, &[(F::Left, left), (F::OperatorToken, token), (F::Right, right)])
    }

    fn statement(&mut self, expression: NodeId) -> NodeId {
        self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, expression)])
    }

    fn property(&mut self, name: &str, value: NodeId) -> NodeId {
        let name = self.identifier(name);
        self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, name), (F::Initializer, value)])
    }

    fn member(&mut self, object: usize, name: &str) -> NodeId {
        let object = self.f.ordered_identifier(object);
        let name = self.identifier(name);
        self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)])
    }

    fn block(&mut self, statements: Vec<NodeId>, multi_line: bool) -> NodeId {
        let statements = self.f.list(statements);
        let block = self.f.make(k::BLOCK, &[(F::Statements, statements)]);
        if multi_line {
            self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
        }
        block
    }

    fn variables(&mut self, declarations: Vec<NodeId>, flag: u32) -> NodeId {
        let declarations = self.f.list(declarations);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        self.f.tree.node_mut(list).flags |= flag;
        list
    }

    fn variable_statement(&mut self, declarations: Vec<NodeId>, flag: u32) -> NodeId {
        let list = self.variables(declarations, flag);
        self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)])
    }

    fn declaration(&mut self, name: NodeId, value: NodeId) -> NodeId {
        self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name), (F::Initializer, value)])
    }

    // ---- what declares with `using` ----------------------------------------------------------

    /// 0 for a list of another kind, 1 for `using` and 2 for `await using`.
    fn list_kind(&self, list: NodeId) -> u8 {
        if list == 0 || self.kind(list) != k::VARIABLE_DECLARATION_LIST {
            return 0;
        }
        match self.f.tree.flags(list) & flags::BLOCK_SCOPED {
            value if value == flags::USING | flags::CONST => 2,
            value if value == flags::USING => 1,
            _ => 0,
        }
    }

    fn using_kind(&self, statement: NodeId) -> u8 {
        if self.kind(statement) != k::VARIABLE_STATEMENT {
            return 0;
        }
        self.list_kind(self.child(statement, F::DeclarationList))
    }

    fn kind_of(&self, statements: &[NodeId]) -> u8 {
        statements.iter().map(|&s| self.using_kind(s)).max().unwrap_or(0)
    }

    /// `countPrologueStatements`, which counts none where there is nothing else.
    fn prologue(&self, statements: &[NodeId]) -> usize {
        statements
            .iter()
            .position(|&s| {
                !(self.f.custom_prologue.contains(&s)
                    || self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
            })
            .unwrap_or(0)
    }

    fn source_file(&mut self) {
        let root = self.f.tree.root;
        let statements = self.elements(root, F::Statements);
        let kind = self.kind_of(&statements);
        if kind == 0 {
            self.f.tree.root = visit_each_child(self, root);
            return;
        }
        let prologue = self.prologue(&statements);
        let mut top = Vec::new();
        for &statement in &statements[..prologue] {
            self.visit_into(statement, &mut top);
        }
        let Some(first) = (prologue..statements.len()).find(|&i| self.using_kind(statements[i]) != 0) else { return };
        for &statement in &statements[prologue..first] {
            self.visit_into(statement, &mut top);
        }
        let env = self.f.ordered_name("env");
        let body = self.transform_using(&statements[first..], env, Some(&mut top));
        if !self.specifiers.is_empty() {
            let specifiers = std::mem::take(&mut self.specifiers).into_iter().map(|(_, s)| s).collect();
            let elements = self.f.list(specifiers);
            let named = self.f.make(k::NAMED_EXPORTS, &[(F::Elements, elements)]);
            top.push(self.f.make(k::EXPORT_DECLARATION, &[(F::ExportClause, named)]));
        }
        if !self.hoisted.is_empty() {
            let names = std::mem::take(&mut self.hoisted);
            let declarations = names.into_iter().map(|name| self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name)])).collect();
            let statement = self.variable_statement(declarations, 0);
            self.f.custom_prologue.insert(statement);
            top.push(statement);
        }
        if !self.exported.is_empty() {
            let declarations = std::mem::take(&mut self.exported);
            let list = self.variables(declarations, flags::LET);
            let modifier = self.f.token(k::EXPORT_KEYWORD);
            let modifiers = self.f.list(vec![modifier]);
            top.push(self.f.make(k::VARIABLE_STATEMENT, &[(F::Modifiers, modifiers), (F::DeclarationList, list)]));
        }
        let disposed = self.disposing(body, env, kind == 2);
        top.extend(disposed);
        if let Some(name) = self.export_equals.take() {
            let value = self.name(&name);
            let assignment = self.f.make(k::EXPORT_ASSIGNMENT, &[(F::Expression, value)]);
            self.f.tree.node_mut(assignment).bits |= bits::EXPORT_EQUALS;
            top.push(assignment);
        }
        let slot = self.f.list(top);
        self.f.tree.root = self.f.update(root, &[(F::Statements, slot)]);
    }

    /// A block with a `using` in it.
    fn block_statements(&mut self, n: NodeId) -> NodeId {
        let statements = self.elements(n, F::Statements);
        let kind = self.kind_of(&statements);
        if kind == 0 {
            return visit_each_child(self, n);
        }
        let prologue = self.prologue(&statements);
        let mut out = Vec::new();
        for &statement in &statements[..prologue] {
            self.visit_into(statement, &mut out);
        }
        let env = self.f.ordered_name("env");
        let body = self.transform_using(&statements[prologue..], env, None);
        let disposed = self.disposing(body, env, kind == 2);
        out.extend(disposed);
        let slot = self.f.list(out);
        self.f.update(n, &[(F::Statements, slot)])
    }

    /// `for (using a = b; ;)` as a block that declares ahead of the loop.
    fn for_statement(&mut self, n: NodeId) -> NodeId {
        let initializer = self.child(n, F::Initializer);
        if self.list_kind(initializer) == 0 {
            return visit_each_child(self, n);
        }
        let declare = self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, initializer)]);
        let each = self.f.update(n, &[(F::Initializer, 0)]);
        let block = self.block(vec![declare, each], false);
        self.one(block)
    }

    /// `for (using a of b)` binds a name of its own, which the body declares `a` with.
    fn for_of_statement(&mut self, n: NodeId) -> NodeId {
        let initializer = self.child(n, F::Initializer);
        let kind = self.list_kind(initializer);
        if kind == 0 {
            return visit_each_child(self, n);
        }
        let Some(&declaration) = self.elements(initializer, F::Declarations).first() else {
            self.unsupported = true;
            return n;
        };
        let name = self.child(declaration, F::Name);
        if self.kind(name) != k::IDENTIFIER {
            self.unsupported = true;
            return n;
        }
        let base = String::from_utf16_lossy(&self.text(name));
        let temporary = self.f.ordered_name(&base);
        let value = self.f.ordered_identifier(temporary);
        let declared = self.f.update(declaration, &[(F::Initializer, value)]);
        let flag = if kind == 2 { flags::USING | flags::CONST } else { flags::USING };
        let using = self.variable_statement(vec![declared], flag);
        let bound = self.f.ordered_identifier(temporary);
        let bound = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, bound)]);
        let list = self.variables(vec![bound], flags::CONST);
        let body = self.child(n, F::Statement);
        let body = if self.kind(body) == k::BLOCK {
            let mut statements = vec![using];
            statements.extend(self.elements(body, F::Statements));
            let slot = self.f.list(statements);
            self.f.update(body, &[(F::Statements, slot)])
        } else {
            self.block(vec![using, body], true)
        };
        let new = self.f.update(n, &[(F::Initializer, list), (F::Statement, body)]);
        visit_each_child(self, new)
    }

    fn switch_statement(&mut self, n: NodeId) -> Visited {
        let case_block = self.child(n, F::CaseBlock);
        let clauses = self.elements(case_block, F::Clauses);
        let kind = clauses.iter().map(|&c| self.kind_of(&self.elements(c, F::Statements))).max().unwrap_or(0);
        if kind == 0 {
            return Visited::One(visit_each_child(self, n));
        }
        let env = self.f.ordered_name("env");
        let expression = self.child(n, F::Expression);
        let expression = self.one(expression);
        let mut new = Vec::new();
        for clause in clauses {
            let statements = self.elements(clause, F::Statements);
            if self.kind_of(&statements) == 0 {
                new.push(self.one(clause));
                continue;
            }
            let label = self.child(clause, F::Expression);
            let label = self.one(label);
            let body = self.transform_using(&statements, env, None);
            let slot = self.f.list(body);
            let mut changes = vec![(F::Statements, slot)];
            if label != 0 {
                changes.push((F::Expression, label));
            }
            new.push(self.f.update(clause, &changes));
        }
        let slot = self.f.list(new);
        let case_block = self.f.update(case_block, &[(F::Clauses, slot)]);
        let switch = self.f.update(n, &[(F::Expression, expression), (F::CaseBlock, case_block)]);
        Visited::Many(self.disposing(vec![switch], env, kind == 2))
    }

    /// `transformUsingDeclarations`: the statements of the `try`. Those of the file (`top`) leave
    /// their declarations outside of it.
    fn transform_using(&mut self, statements: &[NodeId], env: usize, mut top: Option<&mut Vec<NodeId>>) -> Vec<NodeId> {
        let mut out = Vec::new();
        for &statement in statements {
            let kind = self.using_kind(statement);
            if kind != 0 {
                if let Some(new) = self.resources(statement, env, kind == 2) {
                    self.append(new, &mut top, &mut out);
                    continue;
                }
            }
            let mut visited = Vec::new();
            self.visit_into(statement, &mut visited);
            for node in visited {
                self.append(node, &mut top, &mut out);
            }
        }
        out
    }

    /// `const a = __addDisposableResource(env_1, b, false);`, where every name is one.
    fn resources(&mut self, statement: NodeId, env: usize, asynchronous: bool) -> Option<NodeId> {
        let list = self.child(statement, F::DeclarationList);
        let declarations = self.elements(list, F::Declarations);
        if declarations.is_empty() || declarations.iter().any(|&d| self.kind(self.child(d, F::Name)) != k::IDENTIFIER) {
            return None;
        }
        let mut new = Vec::new();
        for declaration in declarations {
            let initializer = self.child(declaration, F::Initializer);
            // A class without a name would be given the variable's, which is not ported.
            if initializer != 0 && self.is_anonymous_class(initializer) {
                self.unsupported = true;
            }
            let value = if initializer != 0 {
                self.one(initializer)
            } else {
                let zero = self.f.number("0");
                self.f.make(k::VOID_EXPRESSION, &[(F::Expression, zero)])
            };
            self.f.helper(u8::MAX, h::ADD_DISPOSABLE_RESOURCE);
            let callee = self.f.helper_name("__addDisposableResource");
            let env = self.f.ordered_identifier(env);
            let flag = self.f.token(if asynchronous { k::TRUE_KEYWORD } else { k::FALSE_KEYWORD });
            let arguments = self.f.list(vec![env, value, flag]);
            let call = self.f.make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)]);
            new.push(self.f.update(declaration, &[(F::Initializer, call)]));
        }
        let constant = self.variables(new, flags::CONST);
        self.f.set_original(constant, list);
        self.f.range_of(constant, list);
        Some(self.f.update(statement, &[(F::Modifiers, 0), (F::DeclarationList, constant)]))
    }

    fn is_anonymous_class(&self, n: NodeId) -> bool {
        match self.kind(n) {
            k::PARENTHESIZED_EXPRESSION => self.is_anonymous_class(self.child(n, F::Expression)),
            k::CLASS_EXPRESSION => self.child(n, F::Name) == 0,
            _ => false,
        }
    }

    // ---- what leaves the `try` ---------------------------------------------------------------

    fn append(&mut self, node: NodeId, top: &mut Option<&mut Vec<NodeId>>, out: &mut Vec<NodeId>) {
        let Some(top) = top else {
            out.push(node);
            return;
        };
        match self.kind(node) {
            k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION | k::EXPORT_DECLARATION | k::FUNCTION_DECLARATION => top.push(node),
            k::EXPORT_ASSIGNMENT => {
                let new = self.export_assignment(node);
                out.push(new);
            }
            k::CLASS_DECLARATION => {
                let new = self.class_declaration(node);
                out.push(new);
            }
            k::VARIABLE_STATEMENT => {
                if let Some(new) = self.moved_variables(node) {
                    out.push(new);
                }
            }
            _ => out.push(node),
        }
    }

    /// `_default`, or `_default_1` where the file has that name.
    fn default_name(&mut self) -> Vec<u16> {
        self.f.optimistic_name("_default", "")
    }

    fn export_assignment(&mut self, node: NodeId) -> NodeId {
        let equals = self.f.tree.node(node).bits & bits::EXPORT_EQUALS != 0;
        if equals && self.export_equals.is_some() || !equals && self.default_binding.is_some() {
            return node;
        }
        let expression = self.child(node, F::Expression);
        if self.is_anonymous_class(expression) {
            self.unsupported = true;
        }
        let name = self.default_name();
        if equals {
            self.export_equals = Some(name.clone());
            let hoisted = self.name(&name);
            self.hoisted.push(hoisted);
        } else {
            self.default_binding = Some(name.clone());
            let binding = self.name(&name);
            self.bind_default(binding);
        }
        let target = self.name(&name);
        if !equals {
            self.f.exported_locals.insert(target, Vec::new());
        }
        let assignment = self.assign(target, expression);
        self.statement(assignment)
    }

    /// `export { _default as default }` of a hoisted name.
    fn bind_default(&mut self, name: NodeId) {
        let local = self.text(name);
        let property = self.name(&local);
        let exported = self.identifier("default");
        let specifier = self.f.make(k::EXPORT_SPECIFIER, &[(F::PropertyName, property), (F::Name, exported)]);
        self.specifiers.push((local, specifier));
        self.hoisted.push(name);
    }

    /// `export { a }` of a hoisted name.
    fn bind_export(&mut self, name: &[u16], source: NodeId) {
        let exported = self.name(name);
        if source != 0 {
            // The export is of what the source declares by this name.
            self.f.reference_locations.insert(exported, source);
        }
        let specifier = self.f.make(k::EXPORT_SPECIFIER, &[(F::Name, exported)]);
        match self.specifiers.iter_mut().find(|(text, _)| text == name) {
            Some(entry) => entry.1 = specifier,
            None => self.specifiers.push((name.to_vec(), specifier)),
        }
    }

    fn class_declaration(&mut self, node: NodeId) -> NodeId {
        let name = self.child(node, F::Name);
        if name == 0 && self.default_binding.is_some() {
            return node;
        }
        let exported = self.has_modifier(node, k::EXPORT_KEYWORD);
        let default = self.has_modifier(node, k::DEFAULT_KEYWORD);
        let modifiers: Vec<NodeId> =
            self.elements(node, F::Modifiers).into_iter().filter(|&m| !matches!(self.kind(m), k::EXPORT_KEYWORD | k::DEFAULT_KEYWORD)).collect();
        let modifiers = if modifiers.is_empty() { 0 } else { self.f.list(modifiers) };
        let heritage = self.f.tree.slot(node, F::HeritageClauses);
        let members = self.f.tree.slot(node, F::Members);
        let class = self.f.make(k::CLASS_EXPRESSION, &[(F::Modifiers, modifiers), (F::Name, name), (F::HeritageClauses, heritage), (F::Members, members)]);
        self.f.set_original(class, node);
        self.f.range_of(class, node);
        let mut expression = class;
        if name != 0 {
            let text = self.text(name);
            if exported && !default {
                self.bind_export(&text, name);
            }
            let hoisted = self.f.clone_node(name);
            self.hoisted.push(hoisted);
            let target = self.f.clone_node(name);
            self.f.reference_locations.insert(target, name);
            expression = self.assign(target, expression);
            self.f.set_original(expression, node);
            self.mapped_to(expression, node);
        }
        if default && self.default_binding.is_none() {
            if name == 0 {
                self.unsupported = true;
            }
            let binding = self.default_name();
            self.default_binding = Some(binding.clone());
            let declared = self.name(&binding);
            self.bind_default(declared);
            let target = self.name(&binding);
            self.f.exported_locals.insert(target, Vec::new());
            expression = self.assign(target, expression);
            self.f.set_original(expression, node);
        }
        self.statement(expression)
    }

    /// `hoistVariableStatement`: the values are assigned in the `try`, the names declared
    /// outside of it.
    fn moved_variables(&mut self, node: NodeId) -> Option<NodeId> {
        let exported = self.has_modifier(node, k::EXPORT_KEYWORD);
        let list = self.child(node, F::DeclarationList);
        let mut expressions = Vec::new();
        for declaration in self.elements(list, F::Declarations) {
            self.hoist_binding(declaration, exported);
            let initializer = self.child(declaration, F::Initializer);
            if initializer == 0 {
                continue;
            }
            let name = self.child(declaration, F::Name);
            let target = if self.kind(name) == k::IDENTIFIER {
                let target = self.f.clone_node(name);
                self.f.reference_locations.insert(target, name);
                target
            } else {
                self.assignment_pattern(name)
            };
            let assignment = self.assign(target, initializer);
            self.f.set_original(assignment, declaration);
            self.mapped_to(assignment, declaration);
            expressions.push(assignment);
        }
        let (&first, rest) = expressions.split_first()?;
        let mut value = first;
        for &next in rest {
            let token = self.f.token(k::COMMA_TOKEN);
            value = self.f.make(k::BINARY_EXPRESSION, &[(F::Left, value), (F::OperatorToken, token), (F::Right, next)]);
        }
        let statement = self.statement(value);
        self.f.set_original(statement, node);
        self.mapped_to(statement, node);
        Some(statement)
    }

    /// The comments and the source map of `from`, without its place (`setCommentRange` and
    /// `setSourceMapRange`).
    fn mapped_to(&mut self, n: NodeId, from: NodeId) {
        let node = self.f.tree.node(from);
        let range = (node.pos, node.end);
        let info = self.f.info(n);
        info.comment_range = Some(range);
        info.source_map_range = Some(range);
    }

    fn hoist_binding(&mut self, declaration: NodeId, exported: bool) {
        let name = self.child(declaration, F::Name);
        if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
            for element in self.elements(name, F::Elements) {
                if self.kind(element) == k::BINDING_ELEMENT {
                    self.hoist_binding(element, exported);
                }
            }
            return;
        }
        // The name of an `enum` or namespace is one of its own file, listed in `export { }`.
        let local = name >= self.f.parsed;
        let clone = self.f.clone_node(name);
        if exported && !local {
            self.f.reference_locations.insert(clone, name);
            self.f.plain_names.insert(clone);
            let declared = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, clone)]);
            self.exported.push(declared);
            return;
        }
        if exported {
            let text = self.text(name);
            self.bind_export(&text, 0);
        }
        self.hoisted.push(clone);
    }

    /// `convertToAssignmentPattern`
    fn assignment_pattern(&mut self, pattern: NodeId) -> NodeId {
        let object = self.kind(pattern) == k::OBJECT_BINDING_PATTERN;
        let mut elements = Vec::new();
        for element in self.elements(pattern, F::Elements) {
            if self.kind(element) != k::BINDING_ELEMENT {
                elements.push(element);
                continue;
            }
            let name = self.child(element, F::Name);
            let rest = self.child(element, F::DotDotDotToken) != 0;
            let initializer = self.child(element, F::Initializer);
            let property = self.child(element, F::PropertyName);
            let target = if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
                self.assignment_pattern(name)
            } else {
                // A copy that reads what the source declares, where that is exported.
                let target = self.f.clone_node(name);
                self.f.range_of(target, name);
                self.f.reference_locations.insert(target, name);
                target
            };
            let made = if rest {
                let kind = if object { k::SPREAD_ASSIGNMENT } else { k::SPREAD_ELEMENT };
                self.f.make(kind, &[(F::Expression, target)])
            } else if !object {
                if initializer != 0 { self.assign(target, initializer) } else { target }
            } else if property != 0 {
                let value = if initializer != 0 { self.assign(target, initializer) } else { target };
                self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, property), (F::Initializer, value)])
            } else {
                self.f.make(k::SHORTHAND_PROPERTY_ASSIGNMENT, &[(F::Name, target), (F::ObjectAssignmentInitializer, initializer)])
            };
            self.f.set_original(made, element);
            self.f.range_of(made, element);
            elements.push(made);
        }
        let list = self.f.list(elements);
        let made = if object {
            self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, list)])
        } else {
            self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, list)])
        };
        self.f.set_original(made, pattern);
        self.f.range_of(made, pattern);
        made
    }

    // ---- the `try` ---------------------------------------------------------------------------

    /// `createDownlevelUsingStatements`
    fn disposing(&mut self, body: Vec<NodeId>, env: usize, asynchronous: bool) -> Vec<NodeId> {
        let elements = self.f.list(Vec::new());
        let stack = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, elements)]);
        let stack = self.property("stack", stack);
        let zero = self.f.number("0");
        let nothing = self.f.make(k::VOID_EXPRESSION, &[(F::Expression, zero)]);
        let error = self.property("error", nothing);
        let no = self.f.token(k::FALSE_KEYWORD);
        let has_error = self.property("hasError", no);
        let properties = self.f.list(vec![stack, error, has_error]);
        let object = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)]);
        let name = self.f.ordered_identifier(env);
        let declaration = self.declaration(name, object);
        let declare = self.variable_statement(vec![declaration], flags::CONST);

        let block = self.block(body, true);
        let caught = self.f.ordered_name("e");
        let target = self.member(env, "error");
        let value = self.f.ordered_identifier(caught);
        let assignment = self.assign(target, value);
        let first = self.statement(assignment);
        let target = self.member(env, "hasError");
        let yes = self.f.token(k::TRUE_KEYWORD);
        let assignment = self.assign(target, yes);
        let second = self.statement(assignment);
        let handler = self.block(vec![first, second], true);
        let binding = self.f.ordered_identifier(caught);
        let binding = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, binding)]);
        let clause = self.f.make(k::CATCH_CLAUSE, &[(F::VariableDeclaration, binding), (F::Block, handler)]);

        let result = asynchronous.then(|| self.f.ordered_name("result"));
        self.f.helper(u8::MAX, h::DISPOSE_RESOURCES);
        let callee = self.f.helper_name("__disposeResources");
        let argument = self.f.ordered_identifier(env);
        let arguments = self.f.list(vec![argument]);
        let call = self.f.make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)]);
        let finally = match result {
            Some(result) => {
                let name = self.f.ordered_identifier(result);
                let declaration = self.declaration(name, call);
                let declare = self.variable_statement(vec![declaration], flags::CONST);
                let test = self.f.ordered_identifier(result);
                let value = self.f.ordered_identifier(result);
                let awaited = self.f.make(k::AWAIT_EXPRESSION, &[(F::Expression, value)]);
                let awaited = self.statement(awaited);
                let wait = self.f.make(k::IF_STATEMENT, &[(F::Expression, test), (F::ThenStatement, awaited)]);
                self.block(vec![declare, wait], true)
            }
            None => {
                let statement = self.statement(call);
                self.block(vec![statement], true)
            }
        };
        let attempt = self.f.make(k::TRY_STATEMENT, &[(F::TryBlock, block), (F::CatchClause, clause), (F::FinallyBlock, finally)]);
        vec![declare, attempt]
    }
}
