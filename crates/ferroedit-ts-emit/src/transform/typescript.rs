//! `transformTypeScript`: the type syntax goes, and `enum`, `namespace`, parameter properties
//! and `import =` are written as JavaScript. Decorators are not transformed yet.

use ferroedit_ts_syntax::ast::{bits, flags, NodeId, LIST_BIT};
use ferroedit_ts_syntax::hash::HashMap;
use ferroedit_ts_syntax::chars::skip_trivia;
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;

use super::{Constant, Options, Resolver};
use crate::factory::{visit_each_child, visit_list, Factory, Visited, Visitor};
use crate::node::{emit as ef, Substitutions, SYNTHESIZED};

struct TypeScript<'a> {
    f: &'a mut Factory,
    substitutions: &'a mut Substitutions,
    text: &'a [u16],
    resolver: &'a mut dyn Resolver,
    options: &'a Options,
    /// The namespace being written, or 0, and the name its function gives it.
    namespace: NodeId,
    container_name: Vec<u16>,
    /// The nearest file or block, and the first `enum` or namespace of each name in it.
    scope: NodeId,
    declared: HashMap<Vec<u16>, NodeId>,
    /// The names given so far to the objects of enums and namespaces.
    names: HashMap<NodeId, Vec<u16>>,
    /// Whether a name may refer to a member of an enclosing enum or namespace.
    inside: u32,
}

pub fn transform(f: &mut Factory, substitutions: &mut Substitutions, text: &[u16], resolver: &mut dyn Resolver, options: &Options) {
    let root = f.tree.root;
    if f.tree.is_declaration_file {
        return;
    }
    let mut t = TypeScript {
        f,
        substitutions,
        text,
        resolver,
        options,
        namespace: 0,
        container_name: Vec::new(),
        scope: root,
        declared: HashMap::default(),
        names: HashMap::default(),
        inside: 0,
    };
    let new = visit_each_child(&mut t, root);
    t.f.tree.root = new;
    t.use_strict(new);
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

impl Visitor for TypeScript<'_> {
    fn factory(&mut self) -> &mut Factory {
        self.f
    }

    fn visit(&mut self, node: NodeId) -> Visited {
        self.node(node)
    }
}

impl TypeScript<'_> {
    fn kind(&self, n: NodeId) -> u16 {
        self.f.tree.kind(n)
    }

    fn child(&self, n: NodeId, field: F) -> NodeId {
        self.f.tree.child(n, field)
    }

    fn elements(&self, n: NodeId, field: F) -> Vec<NodeId> {
        self.f.tree.elements(n, field).to_vec()
    }

    fn has_modifier(&self, n: NodeId, kind: u16) -> bool {
        self.f.tree.elements(n, F::Modifiers).iter().any(|&m| self.kind(m) == kind)
    }

    fn text_of(&self, n: NodeId) -> Vec<u16> {
        self.f.tree.text(n).to_vec()
    }

    /// One node visited, 0 where it goes.
    fn one(&mut self, n: NodeId) -> NodeId {
        if n == 0 {
            return 0;
        }
        match self.node(n) {
            Visited::Removed => 0,
            Visited::One(new) => new,
            Visited::Many(new) => new.first().copied().unwrap_or(0),
        }
    }

    fn each(&mut self, n: NodeId) -> NodeId {
        visit_each_child(self, n)
    }

    /// The node with these properties gone and the rest visited.
    fn without(&mut self, n: NodeId, gone: &[F]) -> NodeId {
        let fields = ferroedit_ts_syntax::schema::slots(self.kind(n));
        let values = self.f.tree.slot_values(n).to_vec();
        let mut changes = Vec::new();
        for (&field, value) in fields.iter().zip(values) {
            if value == 0 {
                continue;
            }
            let new = if gone.contains(&field) {
                0
            } else if value & LIST_BIT != 0 {
                visit_list(self, value, |t, n| t.node(n))
            } else {
                self.one(value)
            };
            if new != value {
                changes.push((field, new));
            }
        }
        self.f.update(n, &changes)
    }

    fn not_emitted(&mut self, original: NodeId) -> NodeId {
        let node = self.f.make(k::NOT_EMITTED_STATEMENT, &[]);
        self.f.range_of(node, original);
        self.f.set_original(node, original);
        node
    }

    fn partial(&mut self, original: NodeId) -> Visited {
        let expression = self.child(original, F::Expression);
        let expression = self.one(expression);
        let node = self.f.make(k::PARTIALLY_EMITTED_EXPRESSION, &[(F::Expression, expression)]);
        self.f.range_of(node, original);
        self.f.set_original(node, original);
        Visited::One(node)
    }

    fn is_statement_like(kind: u16) -> bool {
        (k::VARIABLE_STATEMENT..=k::DEBUGGER_STATEMENT).contains(&kind)
            || matches!(
                kind,
                k::BLOCK | k::EMPTY_STATEMENT | k::FUNCTION_DECLARATION | k::CLASS_DECLARATION | k::INTERFACE_DECLARATION
                    | k::TYPE_ALIAS_DECLARATION | k::ENUM_DECLARATION | k::MODULE_DECLARATION | k::IMPORT_DECLARATION
                    | k::IMPORT_EQUALS_DECLARATION | k::EXPORT_DECLARATION | k::EXPORT_ASSIGNMENT
            )
    }

    fn node(&mut self, n: NodeId) -> Visited {
        let kind = self.kind(n);
        if Self::is_statement_like(kind) && self.has_modifier(n, k::DECLARE_KEYWORD) {
            return Visited::One(self.not_emitted(n));
        }
        match kind {
            k::EXPORT_KEYWORD | k::DEFAULT_KEYWORD => {
                if self.namespace != 0 { Visited::Removed } else { Visited::One(n) }
            }
            k::PUBLIC_KEYWORD | k::PRIVATE_KEYWORD | k::PROTECTED_KEYWORD | k::ABSTRACT_KEYWORD | k::OVERRIDE_KEYWORD
            | k::CONST_KEYWORD | k::DECLARE_KEYWORD | k::READONLY_KEYWORD | k::IN_KEYWORD | k::OUT_KEYWORD
            | k::ANY_KEYWORD | k::UNKNOWN_KEYWORD | k::BOOLEAN_KEYWORD | k::STRING_KEYWORD | k::NUMBER_KEYWORD
            | k::NEVER_KEYWORD | k::VOID_KEYWORD | k::SYMBOL_KEYWORD | k::OBJECT_KEYWORD | k::BIG_INT_KEYWORD
            | k::UNDEFINED_KEYWORD | k::INDEX_SIGNATURE | k::TYPE_PARAMETER => {
                if kind == k::IN_KEYWORD && self.kind(self.f.tree.node(n).parent) == k::BINARY_EXPRESSION {
                    return Visited::One(n);
                }
                Visited::Removed
            }
            _ if (k::TYPE_PREDICATE..=k::IMPORT_TYPE).contains(&kind) && kind != k::EXPRESSION_WITH_TYPE_ARGUMENTS => Visited::Removed,
            k::TYPE_ALIAS_DECLARATION | k::INTERFACE_DECLARATION => Visited::One(self.not_emitted(n)),
            k::NAMESPACE_EXPORT_DECLARATION => Visited::Removed,
            k::CLASS_DECLARATION => self.class_declaration(n),
            k::CLASS_EXPRESSION => Visited::One(self.class_like(n)),
            k::HERITAGE_CLAUSE => {
                if self.f.tree.node(n).aux as u16 == k::IMPLEMENTS_KEYWORD {
                    Visited::Removed
                } else {
                    Visited::One(self.each(n))
                }
            }
            k::EXPRESSION_WITH_TYPE_ARGUMENTS => Visited::One(self.without(n, &[F::TypeArguments])),
            k::PROPERTY_DECLARATION => {
                if self.has_modifier(n, k::DECLARE_KEYWORD) || self.has_modifier(n, k::ABSTRACT_KEYWORD) || self.f.tree.flags(n) & flags::AMBIENT != 0 {
                    Visited::Removed
                } else {
                    Visited::One(self.without(n, &[F::QuestionToken, F::ExclamationToken, F::Type]))
                }
            }
            k::CONSTRUCTOR => self.constructor(n),
            k::METHOD_DECLARATION => {
                if self.child(n, F::Body) == 0 {
                    Visited::Removed
                } else {
                    Visited::One(self.without(n, &[F::QuestionToken, F::ExclamationToken, F::TypeParameters, F::Type]))
                }
            }
            k::GET_ACCESSOR | k::SET_ACCESSOR => {
                if self.child(n, F::Body) == 0 && self.has_modifier(n, k::ABSTRACT_KEYWORD) {
                    Visited::Removed
                } else {
                    let mut new = self.without(n, &[F::TypeParameters, F::Type]);
                    if self.child(new, F::Body) == 0 {
                        let block = self.empty_block();
                        new = self.f.update(new, &[(F::Body, block)]);
                    }
                    Visited::One(new)
                }
            }
            k::FUNCTION_DECLARATION => {
                self.record_declared(n);
                if self.child(n, F::Body) == 0 {
                    return Visited::One(self.not_emitted(n));
                }
                let new = self.without(n, &[F::TypeParameters, F::Type]);
                if self.is_namespace_export(n) {
                    let assignment = self.export_member_assignment(n);
                    return Visited::Many(vec![new, assignment]);
                }
                Visited::One(new)
            }
            k::FUNCTION_EXPRESSION => Visited::One(self.without(n, &[F::TypeParameters, F::Type])),
            k::ARROW_FUNCTION => Visited::One(self.without(n, &[F::TypeParameters, F::Type])),
            k::PARAMETER => self.parameter(n),
            k::PARENTHESIZED_EXPRESSION => {
                let mut inner = self.child(n, F::Expression);
                while matches!(self.kind(inner), k::PARENTHESIZED_EXPRESSION | k::NON_NULL_EXPRESSION | k::EXPRESSION_WITH_TYPE_ARGUMENTS) {
                    inner = self.child(inner, F::Expression);
                }
                if matches!(self.kind(inner), k::TYPE_ASSERTION_EXPRESSION | k::AS_EXPRESSION | k::SATISFIES_EXPRESSION) {
                    self.partial(n)
                } else {
                    Visited::One(self.each(n))
                }
            }
            k::TYPE_ASSERTION_EXPRESSION | k::AS_EXPRESSION | k::NON_NULL_EXPRESSION | k::SATISFIES_EXPRESSION => self.partial(n),
            k::CALL_EXPRESSION | k::NEW_EXPRESSION | k::TAGGED_TEMPLATE_EXPRESSION | k::JSX_SELF_CLOSING_ELEMENT | k::JSX_OPENING_ELEMENT => {
                Visited::One(self.without(n, &[F::TypeArguments]))
            }
            k::ENUM_DECLARATION => self.enum_declaration(n),
            k::VARIABLE_STATEMENT => self.variable_statement(n),
            k::VARIABLE_DECLARATION => {
                let type_node = self.child(n, F::Type);
                let new = self.without(n, &[F::ExclamationToken, F::Type]);
                if type_node != 0 {
                    let range = (self.f.tree.node(type_node).pos, self.f.tree.node(type_node).end);
                    let name = self.child(new, F::Name);
                    self.f.info(name).type_range = Some(range);
                }
                Visited::One(new)
            }
            k::MODULE_DECLARATION => self.module_declaration(n),
            k::IMPORT_EQUALS_DECLARATION => self.import_equals(n),
            k::IMPORT_DECLARATION => {
                if self.namespace != 0 { Visited::Removed } else { self.import_declaration(n) }
            }
            k::EXPORT_ASSIGNMENT => {
                if self.options.verbatim_module_syntax || self.resolver.is_value_alias_declaration(self.f.original(n)) {
                    Visited::One(self.each(n))
                } else {
                    Visited::Removed
                }
            }
            k::EXPORT_DECLARATION => {
                if self.namespace != 0 { Visited::Removed } else { self.export_declaration(n) }
            }
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => {
                let new = self.each(n);
                Visited::One(self.constant_access(n, new))
            }
            k::SHORTHAND_PROPERTY_ASSIGNMENT => Visited::One(self.shorthand(n)),
            k::IDENTIFIER => {
                self.substitute_name(n);
                Visited::One(n)
            }
            k::BLOCK | k::CASE_BLOCK | k::MODULE_BLOCK => {
                let saved = (self.scope, std::mem::take(&mut self.declared));
                self.scope = n;
                let new = self.each(n);
                (self.scope, self.declared) = saved;
                Visited::One(new)
            }
            _ => Visited::One(self.each(n)),
        }
    }

    /// A name that refers to an export of the namespace or enum around it is written through it.
    fn substitute_name(&mut self, n: NodeId) {
        if self.inside == 0 || n >= self.f.parsed {
            return;
        }
        let container = self.resolver.referenced_export_container(n);
        if container == 0 || !matches!(self.f.tree.kind(container), k::MODULE_DECLARATION | k::ENUM_DECLARATION) {
            return;
        }
        let name = self.generated_name(container);
        let object = self.f.identifier(&name);
        let access = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, n)]);
        self.f.range_of(access, n);
        self.substitutions.insert(n, access);
    }

    fn shorthand(&mut self, n: NodeId) -> NodeId {
        let name = self.child(n, F::Name);
        self.substitute_name(name);
        let initializer = self.child(n, F::ObjectAssignmentInitializer);
        let initializer = self.one(initializer);
        let Some(&exported) = self.substitutions.get(&name) else {
            return self.f.update(n, &[(F::ObjectAssignmentInitializer, initializer)]);
        };
        let value = if initializer != 0 {
            let equals = self.f.token(k::EQUALS_TOKEN);
            self.f.make(k::BINARY_EXPRESSION, &[(F::Left, exported), (F::OperatorToken, equals), (F::Right, initializer)])
        } else {
            exported
        };
        let property = self.f.clone_node(name);
        self.f.range_of(property, name);
        let assignment = self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, property), (F::Initializer, value)]);
        self.f.range_of(assignment, n);
        assignment
    }

    fn empty_block(&mut self) -> NodeId {
        let statements = self.f.list(Vec::new());
        self.f.make(k::BLOCK, &[(F::Statements, statements)])
    }

    fn parameter(&mut self, n: NodeId) -> Visited {
        let name = self.child(n, F::Name);
        if self.kind(name) == k::IDENTIFIER && self.f.tree.text(name) == units("this").as_slice() || self.kind(name) == k::THIS_KEYWORD {
            return Visited::Removed;
        }
        // Only decorators stay of the modifiers.
        let new = self.without(n, &[F::QuestionToken, F::Type]);
        if new != n {
            // The range begins past the modifiers.
            let last = self.elements(n, F::Modifiers).last().map(|&m| self.f.tree.node(m).end);
            if let Some(end) = last.filter(|&e| e != SYNTHESIZED) {
                self.f.tree.node_mut(new).pos = end;
                self.f.info(new).comment_range = Some((self.f.tree.node(n).pos, self.f.tree.node(n).end));
            }
            // The name of a changed parameter is not mapped where it ends, wherever it is used.
            let name = self.child(new, F::Name);
            self.f.add_emit_flags(name, ef::NO_TRAILING_SOURCE_MAP);
        }
        Visited::One(new)
    }

    fn is_parameter_property(&self, parameter: NodeId) -> bool {
        [k::PUBLIC_KEYWORD, k::PRIVATE_KEYWORD, k::PROTECTED_KEYWORD, k::READONLY_KEYWORD, k::OVERRIDE_KEYWORD]
            .iter()
            .any(|&m| self.has_modifier(parameter, m))
    }

    fn parameter_properties(&self, constructor: NodeId) -> Vec<NodeId> {
        self.elements(constructor, F::Parameters).into_iter().filter(|&p| self.is_parameter_property(p)).collect()
    }

    fn record_declared(&mut self, n: NodeId) {
        let name = self.child(n, F::Name);
        if name != 0 {
            let text = self.text_of(name);
            self.declared.entry(text).or_insert(n);
        }
    }

    /// Whether a declaration is a member of the namespace being written. The inner names of
    /// `namespace A.B` are.
    fn is_namespace_export(&self, n: NodeId) -> bool {
        self.namespace != 0
            && (self.has_modifier(n, k::EXPORT_KEYWORD)
                || self.kind(n) == k::MODULE_DECLARATION && self.kind(self.f.tree.node(n).parent) == k::MODULE_DECLARATION)
    }

    fn class_declaration(&mut self, n: NodeId) -> Visited {
        self.record_declared(n);
        let new = self.class_like(n);
        // Statements may follow the class for its static properties: its end is not mapped.
        let initialized = self.elements(n, F::Members).into_iter().any(|m| {
            self.kind(m) == k::PROPERTY_DECLARATION && self.child(m, F::Initializer) != 0 && self.has_modifier(m, k::STATIC_KEYWORD)
        });
        let mut new = new;
        if initialized {
            self.f.add_emit_flags(new, ef::NO_TRAILING_SOURCE_MAP);
        }
        // What follows the class for its static properties needs a name to read it by, as
        // does what the standard's decorators are written with.
        let standard = !self.options.experimental_decorators;
        let decorated_member = standard
            && self.elements(n, F::Members).into_iter().any(|m| {
                self.has_modifier(m, k::DECORATOR)
                    && (self.kind(m) == k::PROPERTY_DECLARATION && !self.has_modifier(m, k::ABSTRACT_KEYWORD) && !self.has_modifier(m, k::DECLARE_KEYWORD)
                        || matches!(self.kind(m), k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR) && self.child(m, F::Body) != 0)
            });
        if (initialized || decorated_member) && self.child(new, F::Name) == 0 && (standard || !self.has_modifier(new, k::DECORATOR)) {
            let text = self.f.default_name(n);
            let name = self.f.identifier(&text);
            new = self.f.update(new, &[(F::Name, name)]);
        }
        // Before ES2015 a class that statements follow is wrapped with them in a function.
        let decorated = self.has_modifier(n, k::DECORATOR) || self.elements(n, F::Members).into_iter().any(|m| self.is_decorated(m));
        if self.options.target < 2 && (initialized || decorated) {
            return self.wrapped_class(n, new);
        }
        if self.is_namespace_export(n) {
            let assignment = self.export_member_assignment(n);
            return Visited::Many(vec![new, assignment]);
        }
        Visited::One(new)
    }

    /// Whether a member or one of its parameters has a decorator.
    fn is_decorated(&self, member: NodeId) -> bool {
        self.has_modifier(member, k::DECORATOR)
            || matches!(self.kind(member), k::CONSTRUCTOR | k::METHOD_DECLARATION | k::SET_ACCESSOR)
                && self.child(member, F::Body) != 0
                && self.f.tree.elements(member, F::Parameters).iter().any(|&p| self.has_modifier(p, k::DECORATOR))
    }

    /// `let C = (() => { class C {}; …; return C; })();`
    fn wrapped_class(&mut self, n: NodeId, mut class: NodeId) -> Visited {
        let exported = self.has_modifier(n, k::EXPORT_KEYWORD);
        let default = self.has_modifier(n, k::DEFAULT_KEYWORD);
        let namespace = self.is_namespace_export(n);
        // A class that nothing was done to is the node that what holds it is made from, and the
        // wrapper's statements leave out the trailing mapping with it.
        let untouched = class == n && !exported && self.child(n, F::Name) != 0;
        let modifiers: Vec<NodeId> = self.elements(class, F::Modifiers).into_iter().filter(|&m| self.kind(m) == k::DECORATOR).collect();
        let modifiers = if modifiers.is_empty() { 0 } else { self.f.list(modifiers) };
        class = self.f.update(class, &[(F::Modifiers, modifiers)]);
        if self.child(class, F::Name) == 0 {
            let text = self.f.default_name(n);
            let name = self.f.identifier(&text);
            class = self.f.update(class, &[(F::Name, name)]);
        }
        let name = self.child(class, F::Name);
        let text = self.f.tree.text(name).to_vec();
        let (members_end, end) = (self.f.tree.list(n, F::Members).map_or(-1, |l| l.end), self.f.tree.node(n).end);
        let _ = end;
        let closing = if members_end >= 0 { skip_trivia(self.text, members_end as usize) as u32 } else { SYNTHESIZED };
        let returned = self.f.identifier(&text);
        self.f.add_emit_flags(returned, ef::LOCAL_NAME | ef::INTERNAL_NAME);
        let outer = self.f.make(k::PARTIALLY_EMITTED_EXPRESSION, &[(F::Expression, returned)]);
        if closing != SYNTHESIZED {
            self.f.set_range(outer, SYNTHESIZED, closing + 1);
        }
        self.f.add_emit_flags(outer, ef::NO_COMMENTS);
        let statement = self.f.make(k::RETURN_STATEMENT, &[(F::Expression, outer)]);
        self.f.set_range(statement, closing, SYNTHESIZED);
        self.f.add_emit_flags(statement, ef::NO_COMMENTS | ef::NO_TOKEN_LEADING_SOURCE_MAPS | ef::NO_TOKEN_TRAILING_SOURCE_MAPS);
        let statements = self.f.list(vec![class, statement]);
        let body = self.f.make(k::BLOCK, &[(F::Statements, statements)]);
        self.f.tree.node_mut(body).bits |= bits::MULTI_LINE;
        let parameters = self.f.list(Vec::new());
        let arrow_token = self.f.token(k::EQUALS_GREATER_THAN_TOKEN);
        let arrow = self.f.make(k::ARROW_FUNCTION, &[(F::Parameters, parameters), (F::EqualsGreaterThanToken, arrow_token), (F::Body, body)]);
        let arguments = self.f.list(Vec::new());
        let call = self.f.make(k::CALL_EXPRESSION, &[(F::Expression, arrow), (F::Arguments, arguments)]);
        self.f.info(call).class_wrapper = true;
        let local = self.f.identifier(&text);
        self.f.add_emit_flags(local, ef::LOCAL_NAME | ef::NO_COMMENTS | ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
        if self.child(n, F::Name) != 0 {
            let from = self.child(n, F::Name);
            self.f.range_of(local, from);
            self.f.set_original(local, from);
        }
        let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, local), (F::Initializer, call)]);
        self.f.set_original(declaration, n);
        let declarations = self.f.list(vec![declaration]);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        self.f.tree.node_mut(list).flags |= flags::LET;
        let variable = self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)]);
        self.f.set_original(variable, n);
        let range = (self.f.tree.node(n).pos, self.f.tree.node(n).end);
        // (`moveRangePastDecorators`)
        let mapped = self.elements(n, F::Modifiers).into_iter().rfind(|&m| self.kind(m) == k::DECORATOR).map_or(range.0, |m| self.f.tree.node(m).end);
        let info = self.f.info(variable);
        info.comment_range = Some(range);
        info.source_map_range = Some((mapped, range.1));
        info.starts_on_new_line = Some(true);
        if !untouched {
            info.flags &= !ef::NO_TRAILING_SOURCE_MAP;
            self.f.info(declaration).flags &= !ef::NO_TRAILING_SOURCE_MAP;
        }
        let mut out = vec![variable];
        if namespace {
            out.push(self.export_member_assignment(n));
        } else if exported {
            let value = self.f.identifier(&text);
            self.f.add_emit_flags(value, ef::LOCAL_NAME);
            let written = self.child(n, F::Name);
            if written != 0 {
                self.f.range_of(value, written);
                self.f.set_original(value, written);
            }
            out.push(if default {
                self.f.make(k::EXPORT_ASSIGNMENT, &[(F::Expression, value)])
            } else {
                let specifier = self.f.make(k::EXPORT_SPECIFIER, &[(F::Name, value)]);
                let specifiers = self.f.list(vec![specifier]);
                let exports = self.f.make(k::NAMED_EXPORTS, &[(F::Elements, specifiers)]);
                self.f.make(k::EXPORT_DECLARATION, &[(F::ExportClause, exports)])
            });
        }
        Visited::Many(out)
    }

    /// A class without its type parameters, with its parameter properties declared before the
    /// members.
    fn class_like(&mut self, n: NodeId) -> NodeId {
        let new = self.without(n, &[F::TypeParameters]);
        let constructor = self.elements(n, F::Members).into_iter().find(|&m| self.kind(m) == k::CONSTRUCTOR && self.child(m, F::Body) != 0);
        let Some(constructor) = constructor else { return new };
        let mut declarations = Vec::new();
        for parameter in self.parameter_properties(constructor) {
            let name = self.child(parameter, F::Name);
            let property = self.f.make(k::PROPERTY_DECLARATION, &[(F::Name, name)]);
            self.f.set_original(property, parameter);
            declarations.push(property);
        }
        if declarations.is_empty() {
            return new;
        }
        let list = self.f.tree.list(n, F::Members).map_or((-1, -1), |l| (l.pos, l.end));
        declarations.extend(self.elements(new, F::Members));
        let members = self.f.list_at(declarations, list.0, list.1);
        self.f.update(new, &[(F::Members, members)])
    }

    /// `N.x = x;` after an exported declaration of a namespace.
    fn export_member_assignment(&mut self, n: NodeId) -> NodeId {
        let name = self.child(n, F::Name);
        let text = self.text_of(name);
        let container = self.container_name.clone();
        let object = self.f.identifier(&container);
        let member = self.f.identifier(&text);
        let target = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, member)]);
        if name != 0 {
            let at = (self.f.tree.node(name).pos, self.f.tree.node(name).end);
            self.f.info(target).source_map_range = Some(at);
        }
        let value = self.f.identifier(&text);
        let assignment = self.assign(target, value);
        let from = if name != 0 { name } else { n };
        let range = (self.f.tree.node(from).pos, self.f.tree.node(n).end);
        self.f.info(assignment).source_map_range = Some(range);
        let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, assignment)]);
        self.f.info(statement).source_map_range = Some((SYNTHESIZED, self.f.tree.node(n).end));
        statement
    }

    fn assign(&mut self, left: NodeId, right: NodeId) -> NodeId {
        self.binary(left, k::EQUALS_TOKEN, right)
    }

    fn binary(&mut self, left: NodeId, operator: u16, right: NodeId) -> NodeId {
        let token = self.f.token(operator);
        self.f.make(k::BINARY_EXPRESSION, &[(F::Left, left), (F::OperatorToken, token), (F::Right, right)])
    }

    fn constructor(&mut self, n: NodeId) -> Visited {
        if self.child(n, F::Body) == 0 {
            return Visited::Removed;
        }
        let properties = self.parameter_properties(n);
        let new = self.without(n, &[F::Modifiers, F::TypeParameters, F::Type]);
        if properties.is_empty() {
            return Visited::One(new);
        }
        let old_body = self.child(n, F::Body);
        let body = self.child(new, F::Body);
        let statements = self.elements(body, F::Statements);
        let mut assignments = Vec::new();
        for parameter in properties {
            let name = self.child(parameter, F::Name);
            if self.kind(name) != k::IDENTIFIER {
                continue;
            }
            let text = self.text_of(name);
            let property = self.f.identifier(&text);
            self.f.range_of(property, name);
            self.f.tree.node_mut(property).parent = self.f.tree.node(name).parent;
            self.f.add_emit_flags(property, ef::NO_COMMENTS | 96);
            let local = self.f.identifier(&text);
            self.f.range_of(local, name);
            self.f.tree.node_mut(local).parent = self.f.tree.node(name).parent;
            self.f.add_emit_flags(local, ef::NO_COMMENTS);
            let this = self.f.token(k::THIS_KEYWORD);
            let target = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, this), (F::Name, property)]);
            self.f.range_of(target, name);
            let value = self.assign(target, local);
            let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, value)]);
            self.f.set_original(statement, parameter);
            let (_, end) = (self.f.tree.node(parameter).pos, self.f.tree.node(parameter).end);
            self.f.set_range(statement, SYNTHESIZED, end);
            self.f.add_emit_flags(statement, ef::NO_COMMENTS);
            self.f.info(statement).starts_on_new_line = Some(true);
            assignments.push(statement);
        }
        // After the prologue, and after `super(...)` where there is one.
        let prologue = statements
            .iter()
            .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
            .count();
        let at = self.after_super(&statements, prologue).unwrap_or(prologue);
        let mut all = statements.clone();
        if let Some(at_try) = statements.iter().position(|&s| self.kind(s) == k::TRY_STATEMENT && self.try_holds_super(s)) {
            all[at_try] = self.into_try(all[at_try], &assignments);
        } else {
            all.splice(at..at, assignments);
        }
        let list = self.f.tree.list(old_body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(all, list.0, list.1);
        let block = self.f.make(k::BLOCK, &[(F::Statements, slot)]);
        self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
        self.f.range_of(block, old_body);
        self.f.set_original(block, old_body);
        Visited::One(self.f.update(new, &[(F::Body, block)]))
    }

    fn is_super_call(&self, statement: NodeId) -> bool {
        if self.kind(statement) != k::EXPRESSION_STATEMENT {
            return false;
        }
        let mut e = self.child(statement, F::Expression);
        while matches!(self.kind(e), k::PARENTHESIZED_EXPRESSION | k::PARTIALLY_EMITTED_EXPRESSION) {
            e = self.child(e, F::Expression);
        }
        self.kind(e) == k::CALL_EXPRESSION && self.kind(self.child(e, F::Expression)) == k::SUPER_KEYWORD
    }

    fn after_super(&self, statements: &[NodeId], from: usize) -> Option<usize> {
        statements.iter().enumerate().skip(from).find(|(_, &s)| self.is_super_call(s)).map(|(i, _)| i + 1)
    }

    fn try_holds_super(&self, statement: NodeId) -> bool {
        let block = self.child(statement, F::TryBlock);
        let statements = self.elements(block, F::Statements);
        statements.iter().any(|&s| self.is_super_call(s) || self.kind(s) == k::TRY_STATEMENT && self.try_holds_super(s))
    }

    fn into_try(&mut self, statement: NodeId, assignments: &[NodeId]) -> NodeId {
        let block = self.child(statement, F::TryBlock);
        let mut statements = self.elements(block, F::Statements);
        if let Some(at) = self.after_super(&statements, 0) {
            statements.splice(at..at, assignments.iter().copied());
        } else if let Some(i) = statements.iter().position(|&s| self.kind(s) == k::TRY_STATEMENT && self.try_holds_super(s)) {
            statements[i] = self.into_try(statements[i], assignments);
        }
        // The statements of a rewritten `try` block have no range.
        let slot = self.f.list(statements);
        let new_block = self.f.update(block, &[(F::Statements, slot)]);
        self.f.update(statement, &[(F::TryBlock, new_block)])
    }

    fn variable_statement(&mut self, n: NodeId) -> Visited {
        if !(self.namespace != 0 && self.has_modifier(n, k::EXPORT_KEYWORD)) {
            return Visited::One(self.each(n));
        }
        // `export let a = 1` of a namespace assigns its member.
        let list = self.child(n, F::DeclarationList);
        let mut assignments = Vec::new();
        for declaration in self.elements(list, F::Declarations) {
            let (name, initializer) = (self.child(declaration, F::Name), self.child(declaration, F::Initializer));
            if initializer == 0 || self.kind(name) != k::IDENTIFIER {
                continue;
            }
            let text = self.text_of(name);
            let container = self.container_name.clone();
            let object = self.f.identifier(&container);
            let member = self.f.identifier(&text);
            let target = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, member)]);
            self.f.range_of(target, name);
            self.f.add_emit_flags(target, ef::NO_COMMENTS);
            let initializer = self.one(initializer);
            let assignment = self.assign(target, initializer);
            self.f.range_of(assignment, declaration);
            assignments.push(assignment);
        }
        if assignments.is_empty() {
            return Visited::Removed;
        }
        let mut expression = assignments[0];
        for &next in &assignments[1..] {
            expression = self.binary(expression, k::COMMA_TOKEN, next);
        }
        let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, expression)]);
        self.f.range_of(statement, n);
        Visited::One(statement)
    }

    /// The name the function of an `enum` or namespace gives its object.
    fn generated_name(&mut self, declaration: NodeId) -> Vec<u16> {
        if let Some(name) = self.names.get(&declaration) {
            return name.clone();
        }
        let name = self.new_name(declaration);
        self.names.insert(declaration, name.clone());
        name
    }

    fn new_name(&mut self, declaration: NodeId) -> Vec<u16> {
        let name = self.child(declaration, F::Name);
        let text = self.text_of(name);
        if self.resolver.is_unique_local_name(&text, declaration) {
            return text;
        }
        for i in 1.. {
            let candidate = [text.clone(), units(&format!("_{i}"))].concat();
            if self.f.tree.atoms.find(&candidate).is_none() {
                return candidate;
            }
        }
        unreachable!()
    }

    /// `var E;` before the first `enum` or namespace of a name in its block.
    fn declare(&mut self, n: NodeId, statements: &mut Vec<NodeId>) -> bool {
        let name = self.child(n, F::Name);
        let text = self.text_of(name);
        let first = *self.declared.entry(text.clone()).or_insert(n);
        if first != n {
            return false;
        }
        let local = self.f.identifier(&text);
        self.f.range_of(local, name);
        self.f.add_emit_flags(local, ef::NO_COMMENTS);
        let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, local)]);
        let declarations = self.f.list(vec![declaration]);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        if self.kind(self.scope) != k::SOURCE_FILE {
            self.f.tree.node_mut(list).flags |= flags::LET;
        }
        let modifiers: Vec<NodeId> = self
            .elements(n, F::Modifiers)
            .into_iter()
            .filter(|&m| matches!(self.kind(m), k::EXPORT_KEYWORD | k::DEFAULT_KEYWORD) && self.namespace == 0)
            .collect();
        let modifiers = if modifiers.is_empty() { 0 } else { self.f.list(modifiers) };
        let statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::Modifiers, modifiers), (F::DeclarationList, list)]);
        self.f.set_original(declaration, n);
        self.f.set_original(statement, n);
        let range = (self.f.tree.node(n).pos, self.f.tree.node(n).end);
        self.f.info(statement).comment_range = Some(range);
        let mapped = if self.kind(n) == k::ENUM_DECLARATION { list } else { statement };
        self.f.info(mapped).source_map_range = Some(range);
        self.f.add_emit_flags(statement, ef::NO_TRAILING_COMMENTS);
        statements.push(statement);
        true
    }

    /// `(function (N) { ... })(N || (N = {}));`
    fn immediately_invoked(&mut self, n: NodeId, parameter: &[u16], body: NodeId, added: bool, statements: &mut Vec<NodeId>) {
        let name = self.child(n, F::Name);
        let text = self.text_of(name);
        let exported = self.is_namespace_export(n);
        // What is written for the declared name is mapped to it.
        let export_name = |t: &mut Self| {
            let id = if exported {
                let container = t.container_name.clone();
                let object = t.f.identifier(&container);
                let member = t.f.identifier(&text);
                t.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, member)])
            } else {
                t.f.identifier(&text)
            };
            t.f.range_of(id, name);
            t.f.add_emit_flags(id, ef::NO_COMMENTS);
            id
        };
        let empty = {
            let properties = self.f.list(Vec::new());
            self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)])
        };
        let left = export_name(self);
        let target = export_name(self);
        let target_name = target;
        let assignment = self.assign(target, empty);
        let mut argument = self.binary(left, k::BAR_BAR_TOKEN, assignment);
        if exported {
            let local = self.f.identifier(&text);
            self.f.range_of(local, name);
            self.f.add_emit_flags(local, ef::NO_COMMENTS);
            argument = self.assign(local, argument);
        }
        // At the top of a module, the object may be assigned to exports as well.
        if self.namespace == 0 {
            let exports = if self.has_modifier(n, k::EXPORT_KEYWORD) { vec![self.f.identifier(&text)] } else { Vec::new() };
            self.f.exported_locals.insert(target_name, exports);
        }
        let parameter_name = self.f.identifier(parameter);
        let at = (self.f.tree.node(name).pos, self.f.tree.node(name).end);
        self.f.info(parameter_name).source_map_range = Some(at);
        let declaration = self.f.make(k::PARAMETER, &[(F::Name, parameter_name)]);
        let parameters = self.f.list(vec![declaration]);
        let function = self.f.make(k::FUNCTION_EXPRESSION, &[(F::Parameters, parameters), (F::Body, body)]);
        let arguments = self.f.list(vec![argument]);
        let call = self.f.make(k::CALL_EXPRESSION, &[(F::Expression, function), (F::Arguments, arguments)]);
        let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, call)]);
        self.f.set_original(statement, n);
        self.f.range_of(statement, n);
        let mut emit_flags = 4;
        if added && (self.options.module != 4 || self.kind(self.scope) != k::SOURCE_FILE) {
            emit_flags |= ef::NO_LEADING_COMMENTS;
        }
        self.f.add_emit_flags(statement, emit_flags);
        statements.push(statement);
    }

    fn enum_declaration(&mut self, n: NodeId) -> Visited {
        if self.has_modifier(n, k::CONST_KEYWORD) && !(self.options.preserve_const_enums || self.options.isolated_modules) {
            return Visited::One(self.not_emitted(n));
        }
        let mut statements = Vec::new();
        let added = self.declare(n, &mut statements);
        let parameter = self.generated_name(n);
        self.inside += 1;
        let mut members = Vec::new();
        for member in self.elements(n, F::Members) {
            members.push(self.enum_member(member, &parameter));
        }
        self.inside -= 1;
        let list = self.f.tree.list(n, F::Members).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(members, list.0, list.1);
        let body = self.f.make(k::BLOCK, &[(F::Statements, slot)]);
        self.f.tree.node_mut(body).bits |= bits::MULTI_LINE;
        self.immediately_invoked(n, &parameter, body, added, &mut statements);
        Visited::Many(statements)
    }

    fn constant(&mut self, value: &Constant) -> NodeId {
        match value {
            Constant::String(text) => self.f.string(text),
            Constant::Number(number) if *number < 0.0 => {
                let operand = self.f.number(&number_text(-number));
                let node = self.f.make(k::PREFIX_UNARY_EXPRESSION, &[(F::Operand, operand)]);
                self.f.tree.node_mut(node).aux = u32::from(k::MINUS_TOKEN);
                node
            }
            Constant::Number(number) => self.f.number(&number_text(*number)),
        }
    }

    fn enum_member(&mut self, member: NodeId, container: &[u16]) -> NodeId {
        let name = self.child(member, F::Name);
        let name_expression = |t: &mut Self| match t.kind(name) {
            k::COMPUTED_PROPERTY_NAME => t.child(name, F::Expression),
            k::IDENTIFIER => {
                let text = t.text_of(name);
                t.f.string(&text)
            }
            k::PRIVATE_IDENTIFIER => t.f.identifier(&[]),
            _ => t.f.clone_node(name),
        };
        let (value, is_string) = self.resolver.enum_member_value(self.f.original(member));
        let initializer = self.child(member, F::Initializer);
        let expression = match &value {
            Some(value) => self.constant(value),
            None if initializer != 0 => self.one(initializer),
            None => {
                let zero = self.f.number("0");
                self.f.make(k::VOID_EXPRESSION, &[(F::Expression, zero)])
            }
        };
        let object = self.f.identifier(container);
        let key = name_expression(self);
        let access = self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, object), (F::ArgumentExpression, key)]);
        let inner = self.assign(access, expression);
        let outer = if matches!(value, Some(Constant::String(_))) || is_string {
            inner
        } else {
            let object = self.f.identifier(container);
            let access = self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, object), (F::ArgumentExpression, inner)]);
            let key = name_expression(self);
            self.assign(access, key)
        };
        self.f.range_of(outer, member);
        let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, outer)]);
        self.f.range_of(statement, member);
        statement
    }

    /// Whether a namespace has anything that runs (`isInstantiatedModule`).
    fn instantiated(&self, n: NodeId) -> bool {
        let body = self.child(n, F::Body);
        if body == 0 {
            return true;
        }
        if self.kind(body) == k::MODULE_DECLARATION {
            return self.instantiated(body);
        }
        self.elements(body, F::Statements).iter().any(|&s| match self.kind(s) {
            k::INTERFACE_DECLARATION | k::TYPE_ALIAS_DECLARATION => false,
            k::ENUM_DECLARATION => !self.has_modifier(s, k::CONST_KEYWORD) || self.options.preserve_const_enums || self.options.isolated_modules,
            k::IMPORT_DECLARATION | k::IMPORT_EQUALS_DECLARATION => self.has_modifier(s, k::EXPORT_KEYWORD),
            k::MODULE_DECLARATION => self.instantiated(s),
            _ => true,
        })
    }

    fn module_declaration(&mut self, n: NodeId) -> Visited {
        let name = self.child(n, F::Name);
        if self.kind(name) != k::IDENTIFIER || !self.instantiated(n) {
            return Visited::One(self.not_emitted(n));
        }
        let mut statements = Vec::new();
        let added = self.declare(n, &mut statements);
        let parameter = self.generated_name(n);
        let saved = (self.namespace, std::mem::replace(&mut self.container_name, parameter.clone()), std::mem::take(&mut self.declared), self.scope);
        self.namespace = n;
        self.inside += 1;
        let body = self.child(n, F::Body);
        let mut inner = Vec::new();
        let (mut list_range, mut block_range) = ((-1, -1), (SYNTHESIZED, SYNTHESIZED));
        if body != 0 {
            if self.kind(body) == k::MODULE_BLOCK {
                self.scope = body;
                for statement in self.elements(body, F::Statements) {
                    match self.node(statement) {
                        Visited::Removed => {}
                        Visited::One(s) => inner.push(s),
                        Visited::Many(s) => inner.extend(s),
                    }
                }
                list_range = self.f.tree.list(body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
                block_range = (self.f.tree.node(body).pos, self.f.tree.node(body).end);
            } else {
                match self.module_declaration(body) {
                    Visited::Removed => {}
                    Visited::One(s) => inner.push(s),
                    Visited::Many(s) => inner.extend(s),
                }
                let mut innermost = body;
                while self.kind(self.child(innermost, F::Body)) == k::MODULE_DECLARATION {
                    innermost = self.child(innermost, F::Body);
                }
                let block = self.child(innermost, F::Body);
                list_range = self.f.tree.list(block, F::Statements).map_or((-1, -1), |l| (-1, l.end));
            }
        }
        self.inside -= 1;
        (self.namespace, self.container_name, self.declared, self.scope) = saved;
        let slot = self.f.list_at(inner, list_range.0, list_range.1);
        let block = self.f.make(k::BLOCK, &[(F::Statements, slot)]);
        self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
        self.f.set_range(block, block_range.0, block_range.1);
        if body == 0 || self.kind(body) != k::MODULE_BLOCK {
            self.f.add_emit_flags(block, ef::NO_COMMENTS);
        }
        self.immediately_invoked(n, &parameter, block, added, &mut statements);
        Visited::Many(statements)
    }

    fn import_equals(&mut self, n: NodeId) -> Visited {
        if self.f.tree.node(n).bits & bits::TYPE_ONLY != 0 {
            return Visited::Removed;
        }
        let original = self.f.original(n);
        let referenced = self.options.verbatim_module_syntax || self.resolver.is_referenced_alias_declaration(original);
        let reference = self.child(n, F::ModuleReference);
        if self.kind(reference) == k::EXTERNAL_MODULE_REFERENCE {
            return if referenced { Visited::One(self.each(n)) } else { Visited::Removed };
        }
        let external = self.f.tree.external_module_indicator != 0;
        if !referenced && !(!external && self.resolver.is_top_level_value_import_equals(original)) {
            return Visited::Removed;
        }
        let value = self.entity_expression(reference);
        self.f.add_emit_flags(value, ef::NO_COMMENTS | ef::NO_NESTED_COMMENTS);
        let name = self.child(n, F::Name);
        let exported = self.has_modifier(n, k::EXPORT_KEYWORD);
        if exported && self.namespace != 0 {
            let text = self.text_of(name);
            let container = self.container_name.clone();
            let object = self.f.identifier(&container);
            let member = self.f.identifier(&text);
            let target = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, member)]);
            self.f.range_of(target, name);
            let assignment = self.assign(target, value);
            let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, assignment)]);
            self.f.range_of(statement, n);
            self.f.set_original(statement, n);
            return Visited::One(statement);
        }
        let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name), (F::Initializer, value)]);
        self.f.set_original(declaration, n);
        let declarations = self.f.list(vec![declaration]);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        let modifiers: Vec<NodeId> = self.elements(n, F::Modifiers).into_iter().filter(|&m| self.kind(m) == k::EXPORT_KEYWORD && self.namespace == 0).collect();
        let modifiers = if modifiers.is_empty() { 0 } else { self.f.list(modifiers) };
        let statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::Modifiers, modifiers), (F::DeclarationList, list)]);
        self.f.range_of(statement, n);
        self.f.set_original(statement, n);
        Visited::One(statement)
    }

    /// `createExpressionFromEntityName`
    fn entity_expression(&mut self, n: NodeId) -> NodeId {
        if self.kind(n) == k::QUALIFIED_NAME {
            let (left, right) = (self.child(n, F::Left), self.child(n, F::Right));
            let left = self.entity_expression(left);
            let access = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, left), (F::Name, right)]);
            self.f.range_of(access, n);
            return access;
        }
        self.substitute_name(n);
        self.substitutions.get(&n).copied().unwrap_or(n)
    }

    fn keeps_alias(&mut self, n: NodeId) -> bool {
        self.options.verbatim_module_syntax || self.resolver.is_referenced_alias_declaration(self.f.original(n))
    }

    fn import_declaration(&mut self, n: NodeId) -> Visited {
        let clause = self.child(n, F::ImportClause);
        if clause == 0 {
            return Visited::One(n);
        }
        if self.f.tree.node(clause).bits & bits::TYPE_ONLY != 0 || self.f.tree.node(clause).aux as u16 == k::TYPE_KEYWORD {
            return Visited::Removed;
        }
        let in_js = self.f.tree.script_kind == 1 || self.f.tree.script_kind == 2;
        let name = self.child(clause, F::Name);
        let name = if name != 0 && (in_js || self.keeps_alias(clause)) { name } else { 0 };
        let mut bindings = self.child(clause, F::NamedBindings);
        if bindings != 0 {
            if self.kind(bindings) == k::NAMESPACE_IMPORT {
                if !in_js && !self.keeps_alias(bindings) {
                    bindings = 0;
                }
            } else {
                let elements = self.elements(bindings, F::Elements);
                let mut kept = Vec::new();
                for &element in &elements {
                    if self.f.tree.node(element).bits & bits::TYPE_ONLY == 0 && (in_js || self.keeps_alias(element)) {
                        kept.push(element);
                    }
                }
                if kept.is_empty() && !self.options.verbatim_module_syntax {
                    bindings = 0;
                } else if kept != elements {
                    let list = self.f.tree.list(bindings, F::Elements).cloned().unwrap_or_default();
                    let comma = list.has_trailing_comma && kept.last() == elements.last();
                    let slot = self.f.tree.add_list(ferroedit_ts_syntax::ast::NodeList { nodes: kept, has_trailing_comma: comma, ..list });
                    bindings = self.f.update(bindings, &[(F::Elements, slot)]);
                }
            }
        }
        if name == 0 && bindings == 0 {
            return Visited::Removed;
        }
        let clause = self.f.update(clause, &[(F::Name, name), (F::NamedBindings, bindings)]);
        Visited::One(self.f.update(n, &[(F::ImportClause, clause)]))
    }

    fn export_declaration(&mut self, n: NodeId) -> Visited {
        if self.f.tree.node(n).bits & bits::TYPE_ONLY != 0 {
            return Visited::Removed;
        }
        let clause = self.child(n, F::ExportClause);
        if clause == 0 || self.kind(clause) == k::NAMESPACE_EXPORT {
            return Visited::One(n);
        }
        let elements = self.elements(clause, F::Elements);
        let mut kept = Vec::new();
        for &element in &elements {
            if self.f.tree.node(element).bits & bits::TYPE_ONLY == 0
                && (self.options.verbatim_module_syntax || self.resolver.is_value_alias_declaration(self.f.original(element)))
            {
                kept.push(element);
            }
        }
        if kept.is_empty() && !self.options.verbatim_module_syntax {
            return Visited::Removed;
        }
        let mut new = clause;
        if kept != elements {
            let list = self.f.tree.list(clause, F::Elements).cloned().unwrap_or_default();
            let comma = list.has_trailing_comma && kept.last() == elements.last();
            let slot = self.f.tree.add_list(ferroedit_ts_syntax::ast::NodeList { nodes: kept, has_trailing_comma: comma, ..list });
            new = self.f.update(clause, &[(F::Elements, slot)]);
        }
        Visited::One(self.f.update(n, &[(F::ExportClause, new)]))
    }

    /// An access to a member of a `const` enum is written as its value, with a comment.
    fn constant_access(&mut self, original: NodeId, new: NodeId) -> NodeId {
        if self.options.isolated_modules || original >= self.f.parsed {
            return new;
        }
        let Some(value) = self.resolver.constant_value(original) else { return new };
        let node = self.constant(&value);
        if !self.options.remove_comments {
            let (pos, end) = (self.f.tree.node(original).pos as usize, self.f.tree.node(original).end as usize);
            let start = ferroedit_ts_syntax::chars::skip_trivia(self.text, pos);
            let mut comment = units(" ");
            let source = String::from_utf16_lossy(&self.text[start..end]).replace("*/", "*_/");
            comment.extend(units(&source));
            comment.push(32);
            self.f.info(node).trailing_comments.push(comment);
        }
        node
    }

    /// `"use strict"` at the top, where `alwaysStrict` asks for it.
    fn use_strict(&mut self, root: NodeId) {
        let module = self.f.tree.external_module_indicator != 0 && self.options.module_option >= 5;
        if !self.options.always_strict || module || self.f.tree.script_kind == 6 {
            return;
        }
        let mut statements = self.elements(root, F::Statements);
        for &s in &statements {
            if self.kind(s) != k::EXPRESSION_STATEMENT || self.kind(self.child(s, F::Expression)) != k::STRING_LITERAL {
                break;
            }
            if self.f.tree.text(self.child(s, F::Expression)) == units("use strict").as_slice() {
                return;
            }
        }
        // Ahead of the other directives.
        let text = self.f.string(&units("use strict"));
        let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, text)]);
        self.f.info(statement).starts_on_new_line = Some(true);
        statements.insert(0, statement);
        let list = self.f.tree.list(root, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(statements, list.0, list.1);
        self.f.tree.root = self.f.update(root, &[(F::Statements, slot)]);
    }
}

/// A number as `String(value)` writes it.
fn number_text(value: f64) -> String {
    if value.is_infinite() {
        return if value > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if value.is_nan() {
        return "NaN".into();
    }
    if value == 0.0 {
        return "0".into();
    }
    let magnitude = value.abs();
    if (1e-7..1e21).contains(&magnitude) {
        return format!("{value}");
    }
    let text = format!("{value:e}");
    match text.split_once('e') {
        Some((mantissa, exponent)) if !exponent.starts_with('-') => format!("{mantissa}e+{exponent}"),
        _ => text,
    }
}
