//! `transformLegacyDecorators`: `experimentalDecorators` written as calls of `__decorate`.

use ferroedit_ts_syntax::ast::{bits, flags, NodeId};
use ferroedit_ts_syntax::hash::HashSet;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::{Options, Resolver};
use crate::factory::{visit_each_child, Factory, Visited, Visitor};
use crate::node::{emit as ef, Substitutions, SYNTHESIZED};

pub(super) struct Decorators<'a> {
    pub(super) f: &'a mut Factory,
    pub(super) options: &'a Options,
    /// The references to the temporaries the metadata is written with.
    pub(super) temporary_names: HashSet<NodeId>,
    substitutions: &'a mut Substitutions,
    pub(super) resolver: &'a mut dyn Resolver,
    /// The variables to declare at the top of each function or file being visited.
    hoisted: Vec<Vec<NodeId>>,
    temporaries: u32,
}

pub(super) fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub fn transform<'a>(f: &'a mut Factory, substitutions: &'a mut Substitutions, resolver: &'a mut dyn Resolver, options: &'a Options) {
    if !options.experimental_decorators || f.tree.is_declaration_file {
        return;
    }
    let mut t = Decorators { f, substitutions, resolver, options, temporary_names: HashSet::default(), hoisted: vec![Vec::new()], temporaries: 0 };
    let root = t.f.tree.root;
    let new = visit_each_child(&mut t, root);
    t.f.tree.root = new;
    let hoisted = t.hoisted.pop().unwrap_or_default();
    if !hoisted.is_empty() {
        let statement = t.declarations(hoisted);
        t.f.custom_prologue.insert(statement);
        let mut statements = t.elements(new, F::Statements);
        let prologue = statements
            .iter()
            .take_while(|&&s| t.kind(s) == k::EXPRESSION_STATEMENT && t.kind(t.child(s, F::Expression)) == k::STRING_LITERAL)
            .count();
        statements.insert(prologue, statement);
        let list = t.f.tree.list(new, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = t.f.list_at(statements, list.0, list.1);
        t.f.tree.root = t.f.update(new, &[(F::Statements, slot)]);
    }
}

impl Visitor for Decorators<'_> {
    fn factory(&mut self) -> &mut Factory {
        self.f
    }

    fn visit(&mut self, n: NodeId) -> Visited {
        match self.kind(n) {
            k::DECORATOR => Visited::Removed,
            k::CLASS_DECLARATION => self.class_declaration(n),
            k::PARAMETER => {
                let new = visit_each_child(self, n);
                if new != n {
                    let last = self.elements(n, F::Modifiers).last().map(|&m| self.f.tree.node(m).end);
                    if let Some(end) = last.filter(|&e| e != SYNTHESIZED) {
                        let range = (self.f.tree.node(n).pos, self.f.tree.node(n).end);
                        self.f.tree.node_mut(new).pos = end;
                        self.f.info(new).comment_range = Some(range);
                    }
                    let name = self.child(new, F::Name);
                    self.f.add_emit_flags(name, ef::NO_TRAILING_SOURCE_MAP);
                }
                Visited::One(new)
            }
            k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR | k::PROPERTY_DECLARATION => {
                let new = visit_each_child(self, n);
                if new != n {
                    let range = self.past_modifiers(n);
                    self.f.info(new).source_map_range = Some(range);
                }
                Visited::One(new)
            }
            _ => Visited::One(visit_each_child(self, n)),
        }
    }
}

impl Decorators<'_> {
    fn kind(&self, n: NodeId) -> u16 {
        self.f.tree.kind(n)
    }

    fn child(&self, n: NodeId, field: F) -> NodeId {
        self.f.tree.child(n, field)
    }

    fn elements(&self, n: NodeId, field: F) -> Vec<NodeId> {
        self.f.tree.elements(n, field).to_vec()
    }

    pub(super) fn has_modifier(&self, n: NodeId, kind: u16) -> bool {
        self.f.tree.elements(n, F::Modifiers).iter().any(|&m| self.kind(m) == kind)
    }

    /// `moveRangePastModifiers`
    fn past_modifiers(&self, n: NodeId) -> (u32, u32) {
        let tree = &self.f.tree;
        let (pos, end) = (tree.node(n).pos, tree.node(n).end);
        let kind = self.kind(n);
        if matches!(kind, k::PROPERTY_DECLARATION | k::METHOD_DECLARATION) {
            return (tree.node(self.child(n, F::Name)).pos, end);
        }
        let mut modifiers = tree.elements(n, F::Modifiers).to_vec();
        // Metadata is added to the decorators, with no place in the source. After it only what
        // followed a decorator counts.
        let typed = self.options.emit_decorator_metadata
            && (matches!(kind, k::GET_ACCESSOR | k::SET_ACCESSOR)
                || matches!(kind, k::CLASS_DECLARATION | k::CLASS_EXPRESSION) && self.constructor_with_body(n) != 0 && self.class_is_decorated(n));
        if typed {
            let leading = modifiers.iter().take_while(|&&m| matches!(self.kind(m), k::EXPORT_KEYWORD | k::DEFAULT_KEYWORD)).count();
            modifiers.drain(..leading);
            modifiers.retain(|&m| self.kind(m) != k::DECORATOR);
        }
        let last = modifiers.last().map(|&m| tree.node(m).end);
        (last.filter(|&e| e != SYNTHESIZED).unwrap_or(pos), end)
    }

    fn decorators(&self, n: NodeId) -> Vec<NodeId> {
        self.elements(n, F::Modifiers).into_iter().filter(|&m| self.kind(m) == k::DECORATOR).collect()
    }

    fn declarations(&mut self, names: Vec<NodeId>) -> NodeId {
        let declarations = names.into_iter().map(|name| self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name)])).collect();
        let declarations = self.f.list(declarations);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)])
    }

    fn hoist(&mut self, name: &[u16]) {
        let name = self.f.identifier(name);
        if let Some(scope) = self.hoisted.last_mut() {
            scope.push(name);
        }
    }

    fn unique(&self, base: &str) -> Vec<u16> {
        let mut i = 1;
        loop {
            let name = units(&format!("{base}_{i}"));
            if self.f.tree.atoms.find(&name).is_none() {
                return name;
            }
            i += 1;
        }
    }

    /// A temporary declared at the top of the function or file being visited.
    pub(super) fn hoisted_temporary(&mut self) -> Vec<u16> {
        let name = self.temporary();
        self.hoist(&name);
        name
    }

    fn temporary(&mut self) -> Vec<u16> {
        loop {
            let i = self.temporaries;
            self.temporaries += 1;
            // `_i` and `_n` are kept for loops.
            if i == 8 || i == 13 {
                continue;
            }
            let name = if i < 26 { format!("_{}", char::from(b'a' + i as u8)) } else { format!("_{}", i - 26) };
            let name = units(&name);
            if self.f.tree.atoms.find(&name).is_none() {
                return name;
            }
        }
    }

    fn has_parameter_decorators(&self, member: NodeId) -> bool {
        self.f.tree.elements(member, F::Parameters).iter().any(|&p| !self.decorators(p).is_empty())
    }

    fn constructor_with_body(&self, class: NodeId) -> NodeId {
        self.elements(class, F::Members).into_iter().find(|&m| self.kind(m) == k::CONSTRUCTOR && self.child(m, F::Body) != 0).unwrap_or(0)
    }

    fn class_is_decorated(&self, class: NodeId) -> bool {
        let constructor = self.constructor_with_body(class);
        !self.decorators(class).is_empty() || constructor != 0 && self.has_parameter_decorators(constructor)
    }

    /// The expressions of `__decorate` for the decorators of a declaration and of its parameters.
    fn expressions(&mut self, decorators: &[NodeId], parameters: &[NodeId], metadata: Vec<NodeId>) -> Vec<NodeId> {
        let mut out = Vec::new();
        for &decorator in decorators {
            let expression = self.child(decorator, F::Expression);
            out.push(match self.visit(expression) {
                Visited::One(e) => e,
                _ => expression,
            });
        }
        let mut index = 0;
        for &parameter in parameters {
            let name = self.child(parameter, F::Name);
            if self.kind(name) == k::THIS_KEYWORD || self.kind(name) == k::IDENTIFIER && self.f.tree.text(name) == units("this").as_slice() {
                continue;
            }
            for decorator in self.decorators(parameter) {
                self.f.helper(4, PARAM);
                let expression = self.child(decorator, F::Expression);
                let value = match self.visit(expression) {
                    Visited::One(e) => e,
                    _ => expression,
                };
                let callee = self.f.helper_name("__param");
                let position = self.f.number(&index.to_string());
                let arguments = self.f.list(vec![position, value]);
                let call = self.f.make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)]);
                self.f.range_of(call, expression);
                self.f.add_emit_flags(call, ef::NO_LEADING_COMMENTS | ef::NO_TRAILING_COMMENTS);
                out.push(call);
            }
            index += 1;
        }
        out.extend(metadata);
        out
    }

    fn decorate(&mut self, expressions: Vec<NodeId>, target: NodeId, rest: &[NodeId]) -> NodeId {
        self.f.helper(2, DECORATE);
        let elements = self.f.list(expressions);
        let array = self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, elements)]);
        self.f.tree.node_mut(array).bits |= bits::MULTI_LINE;
        let mut arguments = vec![array, target];
        arguments.extend_from_slice(rest);
        let arguments = self.f.list(arguments);
        let callee = self.f.helper_name("__decorate");
        self.f.make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)])
    }

    /// The statements that decorate the members: the instance ones, then the static ones.
    fn member_statements(&mut self, class: NodeId, class_name: &[u16], names: &[(NodeId, NodeId)]) -> Vec<NodeId> {
        let members = self.elements(class, F::Members);
        let mut out = Vec::new();
        for statics in [false, true] {
            for &member in &members {
                if self.has_modifier(member, k::STATIC_KEYWORD) != statics {
                    continue;
                }
                let kind = self.kind(member);
                let name = self.child(member, F::Name);
                if name == 0 || self.kind(name) == k::PRIVATE_IDENTIFIER {
                    continue;
                }
                let (decorators, parameters) = match kind {
                    k::PROPERTY_DECLARATION => (self.decorators(member), Vec::new()),
                    k::METHOD_DECLARATION if self.child(member, F::Body) != 0 => (self.decorators(member), self.elements(member, F::Parameters)),
                    k::GET_ACCESSOR | k::SET_ACCESSOR if self.child(member, F::Body) != 0 => {
                        // One of the pair carries the decorators: the first that has any.
                        let text = self.f.tree.text(name).to_vec();
                        let pair: Vec<NodeId> = members
                            .iter()
                            .copied()
                            .filter(|&m| {
                                matches!(self.kind(m), k::GET_ACCESSOR | k::SET_ACCESSOR)
                                    && self.has_modifier(m, k::STATIC_KEYWORD) == statics
                                    && (m == member || !text.is_empty() && self.f.tree.text(self.child(m, F::Name)) == text.as_slice())
                            })
                            .collect();
                        if pair.iter().copied().find(|&m| !self.decorators(m).is_empty()) != Some(member) {
                            continue;
                        }
                        let setter = pair.iter().copied().find(|&m| self.kind(m) == k::SET_ACCESSOR);
                        (self.decorators(member), setter.map_or(Vec::new(), |s| self.elements(s, F::Parameters)))
                    }
                    _ => continue,
                };
                if decorators.is_empty() && parameters.iter().all(|&p| self.decorators(p).is_empty()) {
                    continue;
                }
                let metadata = self.metadata(member, class);
                let expressions = self.expressions(&decorators, &parameters, metadata);
                let class = self.f.identifier(class_name);
                let prefix = if statics {
                    class
                } else {
                    let prototype = self.f.identifier(&units("prototype"));
                    self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, class), (F::Name, prototype)])
                };
                let key = match self.kind(name) {
                    k::COMPUTED_PROPERTY_NAME => match names.iter().find(|(m, _)| *m == member) {
                        Some(&(_, temporary)) => temporary,
                        None => self.child(name, F::Expression),
                    },
                    k::IDENTIFIER => {
                        let text = self.f.tree.text(name).to_vec();
                        self.f.string(&text)
                    }
                    _ => self.f.clone_node(name),
                };
                let descriptor = if kind == k::PROPERTY_DECLARATION && !self.has_modifier(member, k::ACCESSOR_KEYWORD) {
                    let zero = self.f.number("0");
                    self.f.make(k::VOID_EXPRESSION, &[(F::Expression, zero)])
                } else {
                    self.f.token(k::NULL_KEYWORD)
                };
                let call = self.decorate(expressions, prefix, &[key, descriptor]);
                self.f.add_emit_flags(call, ef::NO_LEADING_COMMENTS | ef::NO_TRAILING_COMMENTS);
                let range = self.past_modifiers(member);
                self.f.info(call).source_map_range = Some(range);
                out.push(self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, call)]));
            }
        }
        out
    }

    /// `[_a = key]` for each decorated member whose computed name is not safe to write twice.
    fn computed_names(&mut self, class: NodeId) -> (NodeId, Vec<(NodeId, NodeId)>) {
        let mut names = Vec::new();
        let mut members = self.elements(class, F::Members);
        let mut changed = false;
        for member in &mut members {
            let name = self.child(*member, F::Name);
            if name == 0 || self.kind(name) != k::COMPUTED_PROPERTY_NAME || self.decorators(*member).is_empty() && !self.has_parameter_decorators(*member) {
                continue;
            }
            let expression = self.child(name, F::Expression);
            if matches!(self.kind(expression), k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL)
                || (k::BREAK_KEYWORD..=k::OF_KEYWORD).contains(&self.kind(expression))
            {
                continue;
            }
            // Shared with the lowering of the field, which reads the same name.
            let temporary = self.f.temporary();
            self.f.reserved.insert(temporary);
            if let Some(scope) = self.hoisted.last_mut() {
                scope.push(temporary);
            }
            let target = temporary;
            let equals = self.f.token(k::EQUALS_TOKEN);
            let value = self.f.make(k::BINARY_EXPRESSION, &[(F::Left, target), (F::OperatorToken, equals), (F::Right, expression)]);
            let new_name = self.f.update(name, &[(F::Expression, value)]);
            let original = *member;
            *member = self.f.update(original, &[(F::Name, new_name)]);
            names.push((original, temporary));
            changed = true;
        }
        if !changed {
            return (class, names);
        }
        let list = self.f.tree.list(class, F::Members).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(members, list.0, list.1);
        (self.f.update(class, &[(F::Members, slot)]), names)
    }

    fn class_declaration(&mut self, n: NodeId) -> Visited {
        let constructor = self.constructor_with_body(n);
        let decorated_class = self.class_is_decorated(n);
        let decorated_member = self.elements(n, F::Members).into_iter().any(|m| {
            matches!(self.kind(m), k::PROPERTY_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR)
                && (!self.decorators(m).is_empty() || self.kind(m) != k::PROPERTY_DECLARATION && self.has_parameter_decorators(m))
        });
        if !decorated_class && !decorated_member {
            return Visited::One(visit_each_child(self, n));
        }
        let mut name = self.child(n, F::Name);
        if name == 0 {
            let text = self.unique("default");
            self.f.set_default_name(n, text.clone());
            name = self.f.identifier(&text);
        }
        let class_name = self.f.tree.text(name).to_vec();
        let (with_names, names) = self.computed_names(n);
        let visited = visit_each_child(self, with_names);
        let original_members = self.member_statements(n, &class_name, &names);

        if !decorated_class {
            let updated = if self.child(n, F::Name) == 0 { self.f.update(visited, &[(F::Name, name)]) } else { visited };
            let mut statements = vec![updated];
            statements.extend(original_members);
            return Visited::Many(statements);
        }

        // `let C = C_1 = class C { ... };`
        let references = self.resolver.class_references(self.f.original(n));
        let alias = if references.is_empty() {
            None
        } else {
            let text = String::from_utf16_lossy(&class_name);
            let alias = self.unique(&text);
            self.hoist(&alias);
            for (reference, _) in references {
                let replacement = self.f.identifier(&alias);
                self.f.range_of(replacement, reference);
                self.substitutions.insert(reference, replacement);
            }
            Some(alias)
        };
        let export = self.has_modifier(n, k::EXPORT_KEYWORD);
        let default = self.has_modifier(n, k::DEFAULT_KEYWORD);
        let modifiers: Vec<NodeId> = self
            .elements(visited, F::Modifiers)
            .into_iter()
            .filter(|&m| !matches!(self.kind(m), k::EXPORT_KEYWORD | k::DEFAULT_KEYWORD | k::DECORATOR))
            .collect();
        let range = (self.f.tree.node(n).pos, self.f.tree.node(n).end);
        let location = self.past_modifiers(n);
        let heritage = self.f.tree.slot(visited, F::HeritageClauses);
        let mut members = self.f.tree.slot(visited, F::Members);
        // With static members of its own that stay in it, the class sets its alias in one of them.
        let in_block = self.options.target >= 9
            && alias.is_some()
            && self.elements(visited, F::Members).into_iter().any(|m| {
                self.kind(m) == k::CLASS_STATIC_BLOCK_DECLARATION
                    || self.kind(m) == k::PROPERTY_DECLARATION && self.has_modifier(m, k::STATIC_KEYWORD)
            });
        if let (true, Some(alias)) = (in_block, &alias) {
            let target = self.f.identifier(alias);
            let this = self.f.token(k::THIS_KEYWORD);
            let assignment = self.assign(target, this);
            let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, assignment)]);
            let statements = self.f.list(vec![statement]);
            let body = self.f.make(k::BLOCK, &[(F::Statements, statements)]);
            let block = self.f.make(k::CLASS_STATIC_BLOCK_DECLARATION, &[(F::Body, body)]);
            let written = self.f.tree.list(visited, F::Members).map_or((-1, -1), |l| (l.pos, l.end));
            let mut all = vec![block];
            all.extend(self.elements(visited, F::Members));
            members = self.f.list_at(all, written.0, written.1);
        }
        let modifiers = if modifiers.is_empty() { 0 } else { self.f.list(modifiers) };
        let class_name_node = if self.child(n, F::Name) == 0 { 0 } else { name };
        let class = self.f.make(
            k::CLASS_EXPRESSION,
            &[(F::Modifiers, modifiers), (F::Name, class_name_node), (F::HeritageClauses, heritage), (F::Members, members)],
        );
        self.f.tree.node_mut(class).bits |= self.f.tree.node(n).bits & bits::MULTI_LINE;
        self.f.set_original(class, n);
        self.f.set_range(class, location.0, location.1);
        let initializer = match alias.as_ref().filter(|_| !in_block) {
            Some(alias) => {
                let target = self.f.identifier(alias);
                self.assign(target, class)
            }
            None => class,
        };
        let local = self.f.identifier(&class_name);
        let written = self.child(n, F::Name);
        if written != 0 {
            self.f.range_of(local, written);
            self.f.add_emit_flags(local, ef::NO_COMMENTS);
        }
        let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, local), (F::Initializer, initializer)]);
        self.f.set_original(declaration, n);
        let declarations = self.f.list(vec![declaration]);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        self.f.tree.node_mut(list).flags |= flags::LET;
        let statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)]);
        self.f.set_original(statement, n);
        self.f.set_range(statement, location.0, location.1);
        self.f.info(statement).comment_range = Some(range);
        let mut statements = vec![statement];
        statements.extend(original_members);

        // `C = __decorate([...], C);`
        let decorators = self.decorators(n);
        let parameters = if constructor != 0 { self.elements(constructor, F::Parameters) } else { Vec::new() };
        let metadata = self.metadata(n, n);
        let expressions = self.expressions(&decorators, &parameters, metadata);
        if !expressions.is_empty() {
            let target = self.f.identifier(&class_name);
            if written != 0 {
                self.f.range_of(target, written);
                self.f.add_emit_flags(target, ef::NO_COMMENTS);
            }
            let mut value = self.decorate(expressions, target, &[]);
            if let Some(alias) = &alias {
                let target = self.f.identifier(alias);
                value = self.assign(target, value);
            }
            let target = self.f.identifier(&class_name);
            // It is the class's name, and mapped to it.
            if written != 0 {
                self.f.range_of(target, written);
                self.f.add_emit_flags(target, ef::NO_COMMENTS);
            }
            // The module transform assigns the class's exports with it.
            self.f.exported_locals.insert(target, Vec::new());
            let assignment = self.assign(target, value);
            self.f.add_emit_flags(assignment, ef::NO_LEADING_COMMENTS | ef::NO_TRAILING_COMMENTS);
            let range = self.past_modifiers(n);
            self.f.info(assignment).source_map_range = Some(range);
            let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, assignment)]);
            self.f.set_original(statement, n);
            statements.push(statement);
        }
        if export {
            let exported = self.f.identifier(&class_name);
            // The module transform maps what it writes for the export to the class's name.
            if written != 0 {
                self.f.range_of(exported, written);
                self.f.add_emit_flags(exported, ef::NO_COMMENTS);
                if !default {
                    self.f.add_emit_flags(exported, ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
                }
            }
            let statement = if default {
                self.f.make(k::EXPORT_ASSIGNMENT, &[(F::Expression, exported)])
            } else {
                let specifier = self.f.make(k::EXPORT_SPECIFIER, &[(F::Name, exported)]);
                let elements = self.f.list(vec![specifier]);
                let clause = self.f.make(k::NAMED_EXPORTS, &[(F::Elements, elements)]);
                self.f.make(k::EXPORT_DECLARATION, &[(F::ExportClause, clause)])
            };
            statements.push(statement);
        }
        Visited::Many(statements)
    }

    fn assign(&mut self, left: NodeId, right: NodeId) -> NodeId {
        let equals = self.f.token(k::EQUALS_TOKEN);
        self.f.make(k::BINARY_EXPRESSION, &[(F::Left, left), (F::OperatorToken, equals), (F::Right, right)])
    }
}

const DECORATE: &str = r#"var __decorate = (this && this.__decorate) || function (decorators, target, key, desc) {
    var c = arguments.length, r = c < 3 ? target : desc === null ? desc = Object.getOwnPropertyDescriptor(target, key) : desc, d;
    if (typeof Reflect === "object" && typeof Reflect.decorate === "function") r = Reflect.decorate(decorators, target, key, desc);
    else for (var i = decorators.length - 1; i >= 0; i--) if (d = decorators[i]) r = (c < 3 ? d(r) : c > 3 ? d(target, key, r) : d(target, key)) || r;
    return c > 3 && r && Object.defineProperty(target, key, r), r;
};"#;

const PARAM: &str = r#"var __param = (this && this.__param) || function (paramIndex, decorator) {
    return function (target, key) { decorator(target, key, paramIndex); }
};"#;
