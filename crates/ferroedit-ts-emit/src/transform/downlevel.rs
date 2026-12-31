//! The transforms for targets before ESNext: class fields, ES2021, ES2020, ES2019, ES2018,
//! ES2017 and ES2016. What they cannot write yet they report, and the file is then written as
//! nothing rather than wrongly.

use ferroedit_ts_syntax::ast::{bits, flags, NodeId, LIST_BIT};
use ferroedit_ts_syntax::hash::{HashMap, HashSet};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::{helpers, Options, Resolver};
use crate::paren::Paren;
use crate::factory::{visit_each_child, Factory, Visited, Visitor};
use crate::node::emit as ef;

#[path = "async_iteration.rs"]
mod async_iteration;
#[path = "class_fields.rs"]
pub(super) mod class_fields;
#[path = "destructuring.rs"]
mod destructuring;

/// What the `async` code of a method reads and writes of `super`.
#[derive(Default)]
struct SuperAccess {
    found: bool,
    assigns: bool,
    element: bool,
    names: Vec<Vec<u16>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Pass {
    ClassFields,
    /// The names that read a class through another, once its members are written.
    ClassAliases,
    LogicalAssignment,
    Optional,
    CatchBinding,
    ObjectRest,
    Spread,
    AsyncIteration,
    Async,
    Power,
}

struct Down<'a> {
    f: &'a mut Factory,
    resolver: &'a mut dyn Resolver,
    options: &'a Options,
    pass: Pass,
    /// The temporaries to declare in each function being visited.
    hoisted: Vec<Vec<NodeId>>,
    /// Inside the body of a function being made a generator.
    in_async: bool,
    /// Whether `this` means something where the visit is.
    has_this: bool,
    /// Inside the body of an async generator, and inside a `for`-`of`.
    in_generator: bool,
    in_for_of: bool,
    /// Where in the source what is being written stands, which orders its helpers.
    place: u32,
    /// The names that read `arguments` of an `async` function, by what they are read as.
    argument_aliases: HashMap<NodeId, NodeId>,
    /// The `super` accesses of the method being visited, where `async` code in it has any.
    super_access: Option<SuperAccess>,
    /// `_super` and `_superIndex`, or what stands in where the file has those names.
    super_object: String,
    super_index: String,
    /// The expressions whose value nothing reads.
    unused: HashSet<NodeId>,
    /// Inside the declarations of an exported variable statement.
    exported_variables: bool,
    classes: class_fields::Classes,
    unsupported: bool,
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub const AWAITER_PRIORITY: u8 = 5;

/// `false` where the file holds something that is not ported.
pub fn transform(f: &mut Factory, resolver: &mut dyn Resolver, options: &Options) -> bool {
    if f.tree.is_declaration_file {
        return true;
    }
    let target = options.target;
    let mut passes = Vec::new();
    if target < 99 || !options.use_define_for_class_fields {
        passes.push(Pass::ClassFields);
        passes.push(Pass::ClassAliases);
    }
    if target < 8 {
        passes.push(Pass::LogicalAssignment);
    }
    if target < 7 {
        passes.push(Pass::Optional);
    }
    if target < 6 {
        passes.push(Pass::CatchBinding);
    }
    if target < 5 {
        passes.push(Pass::ObjectRest);
        passes.push(Pass::Spread);
        passes.push(Pass::AsyncIteration);
    }
    if target < 4 {
        passes.push(Pass::Async);
    }
    if target < 3 {
        passes.push(Pass::Power);
    }
    // Names that are free before anything is made.
    let free = |base: &str| {
        let taken = |name: &str| f.tree.atoms.find(&units(name)).is_some();
        if !taken(base) { base.to_string() } else { (1..).map(|i| format!("{base}_{i}")).find(|n| !taken(n)).unwrap_or_default() }
    };
    let (super_object, super_index) = (free("_super"), free("_superIndex"));
    let mut ok = true;
    if target < 99 {
        ok &= !needs_more(f, options, f.tree.root);
    }
    if !ok {
        return false;
    }
    let mut classes = class_fields::Classes::default();
    for pass in passes {
        // At the top of a file that is not strict, `this` is the global object.
        let strict = options.always_strict
            || f.tree.external_module_indicator != 0
            || f.tree.elements(f.tree.root, F::Statements).first().is_some_and(|&s| {
                f.tree.kind(s) == k::EXPRESSION_STATEMENT && f.tree.text(f.tree.child(s, F::Expression)) == units("use strict").as_slice()
            });
        let mut t = Down { f, place: 0, in_generator: false, in_for_of: false, argument_aliases: HashMap::default(), super_access: None, super_object: super_object.clone(), super_index: super_index.clone(), unused: HashSet::default(), exported_variables: false, resolver: &mut *resolver, classes: std::mem::take(&mut classes), options, pass, hoisted: vec![Vec::new()], in_async: false, has_this: !strict, unsupported: false };
        let root = t.f.tree.root;
        let new = visit_each_child(&mut t, root);
        t.f.tree.root = new;
        let hoisted = t.hoisted.pop().unwrap_or_default();
        if !hoisted.is_empty() {
            let statements = t.elements(new, F::Statements);
            let statements = t.f.declare_variables(statements, hoisted);
            let list = t.f.tree.list(new, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
            let slot = t.f.list_at(statements, list.0, list.1);
            t.f.tree.root = t.f.update(new, &[(F::Statements, slot)]);
        }
        classes = std::mem::take(&mut t.classes);
        if t.unsupported {
            return false;
        }
    }
    true
}

/// What no pass here writes: `using` and standard decorators.
fn needs_more(f: &Factory, options: &Options, node: NodeId) -> bool {
    let tree = &f.tree;
    let kind = tree.kind(node);
    let here = match kind {
        k::VARIABLE_DECLARATION_LIST => tree.flags(node) & flags::USING != 0,
        k::DECORATOR => !options.experimental_decorators,
        _ => false,
    };
    here || tree.for_each_child(node, &mut |child| needs_more(f, options, child))
}

impl Visitor for Down<'_> {
    fn factory(&mut self) -> &mut Factory {
        self.f
    }

    fn visit(&mut self, n: NodeId) -> Visited {
        let kind = self.kind(n);
        if u::is_function_like_kind(kind) && self.child(n, F::Body) != 0 {
            return Visited::One(if self.pass == Pass::ClassFields { self.class_function(n) } else { self.function(n) });
        }
        match self.pass {
            Pass::ClassFields => self.class_visit(n),
            Pass::ClassAliases => {
                let alias = self.classes.aliases.get(&self.f.original(n)).copied();
                match alias {
                    Some(alias) if kind == k::IDENTIFIER => {
                        let node = self.f.make(k::PARTIALLY_EMITTED_EXPRESSION, &[(F::Expression, alias)]);
                        self.f.range_of(node, n);
                        Visited::One(node)
                    }
                    _ => Visited::One(visit_each_child(self, n)),
                }
            }
            Pass::LogicalAssignment => Visited::One(self.logical_assignment(n)),
            Pass::Optional => Visited::One(self.optional(n)),
            Pass::CatchBinding => {
                if kind == k::CATCH_CLAUSE && self.child(n, F::VariableDeclaration) == 0 {
                    let block = self.child(n, F::Block);
                    let block = self.one(block);
                    let name = self.temporary(false);
                    let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name)]);
                    return Visited::One(self.f.update(n, &[(F::VariableDeclaration, declaration), (F::Block, block)]));
                }
                Visited::One(visit_each_child(self, n))
            }
            Pass::ObjectRest => self.object_rest(n),
            Pass::Spread => Visited::One(self.spread(n)),
            Pass::AsyncIteration => self.async_iteration(n),
            Pass::Async => {
                if let Some(&alias) = self.argument_aliases.get(&n) {
                    return Visited::One(alias);
                }
                match kind {
                    k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::CALL_EXPRESSION if self.super_access.is_some() => {
                        Visited::One(self.super_expression(n))
                    }
                    // A class's own methods have their own `super`.
                    k::CLASS_DECLARATION | k::CLASS_EXPRESSION => {
                        let outer = self.super_access.take();
                        let new = visit_each_child(self, n);
                        self.super_access = outer;
                        Visited::One(new)
                    }
                    _ => Visited::One(self.await_expression(n)),
                }
            }
            Pass::Power => Visited::One(self.power(n)),
        }
    }
}

impl Down<'_> {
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

    // ---- the pieces --------------------------------------------------------------------------

    /// A temporary, declared in the function being visited when `declare`.
    fn temporary(&mut self, declare: bool) -> NodeId {
        let name = self.f.temporary();
        if declare {
            if let Some(scope) = self.hoisted.last_mut() {
                scope.push(name);
            }
        }
        name
    }

    fn binary(&mut self, left: NodeId, operator: u16, right: NodeId) -> NodeId {
        let token = self.f.token(operator);
        self.f.make(k::BINARY_EXPRESSION, &[(F::Left, left), (F::OperatorToken, token), (F::Right, right)])
    }

    fn assign(&mut self, left: NodeId, right: NodeId) -> NodeId {
        self.binary(left, k::EQUALS_TOKEN, right)
    }

    fn void_zero(&mut self) -> NodeId {
        let zero = self.f.number("0");
        self.f.make(k::VOID_EXPRESSION, &[(F::Expression, zero)])
    }

    fn identifier(&mut self, text: &str) -> NodeId {
        self.f.identifier(&units(text))
    }

    fn call(&mut self, callee: NodeId, arguments: Vec<NodeId>) -> NodeId {
        let arguments = self.f.list(arguments);
        self.f.make(k::CALL_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)])
    }

    fn method_call(&mut self, object: &str, name: &str, arguments: Vec<NodeId>) -> NodeId {
        let object = self.identifier(object);
        let name = self.identifier(name);
        let callee = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)]);
        self.call(callee, arguments)
    }

    fn conditional(&mut self, condition: NodeId, when_true: NodeId, when_false: NodeId) -> NodeId {
        let question = self.f.token(k::QUESTION_TOKEN);
        let colon = self.f.token(k::COLON_TOKEN);
        self.f.make(
            k::CONDITIONAL_EXPRESSION,
            &[(F::Condition, condition), (F::QuestionToken, question), (F::WhenTrue, when_true), (F::ColonToken, colon), (F::WhenFalse, when_false)],
        )
    }

    fn is_copiable(&self, n: NodeId) -> bool {
        let kind = self.kind(n);
        matches!(kind, k::IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL)
            || (k::BREAK_KEYWORD..=k::OF_KEYWORD).contains(&kind)
    }

    // ---- functions ---------------------------------------------------------------------------

    /// A function, whose temporaries are its own.
    fn function(&mut self, n: NodeId) -> NodeId {
        let kind = self.kind(n);
        let asynchronous = self.has_modifier(n, k::ASYNC_KEYWORD);
        let saved = (self.in_async, self.has_this);
        self.in_async = self.pass == Pass::Async && asynchronous;
        if kind != k::ARROW_FUNCTION {
            self.has_this = true;
        }
        let iteration = (self.in_generator, self.in_for_of);
        let generator = self.pass == Pass::AsyncIteration && self.is_async_generator(n);
        if self.pass == Pass::AsyncIteration {
            self.in_for_of = false;
            self.in_generator = generator;
        }
        // An `async` function that reads `arguments` keeps them in a variable for its body.
        let mut captured = None;
        let mut container = None;
        if self.pass == Pass::AsyncIteration {
            if matches!(kind, k::METHOD_DECLARATION | k::CONSTRUCTOR | k::GET_ACCESSOR | k::SET_ACCESSOR) {
                let mut access = SuperAccess::default();
                if generator {
                    self.async_super(self.child(n, F::Body), true, &mut access);
                }
                // Before ES2015 `super` is written another way, with the classes.
                let helpers = access.found && self.options.target >= 2;
                container = Some(std::mem::replace(&mut self.super_access, helpers.then_some(access)));
            } else if kind != k::ARROW_FUNCTION {
                container = Some(self.super_access.take());
            }
        }
        if self.pass == Pass::Async {
            if asynchronous && self.child(n, F::AsteriskToken) == 0 {
                let mut references = Vec::new();
                self.argument_references(self.child(n, F::Body), &mut references);
                references.retain(|r| !self.argument_aliases.contains_key(r));
                if !references.is_empty() {
                    // `createUniqueName`, which no two functions of the file share.
                    let text = self.f.unique_name("arguments");
                    let name = self.f.identifier(&text);
                    for reference in references {
                        self.argument_aliases.insert(reference, name);
                    }
                    captured = Some(name);
                }
            }
            if matches!(kind, k::METHOD_DECLARATION | k::CONSTRUCTOR | k::GET_ACCESSOR | k::SET_ACCESSOR) {
                let mut access = SuperAccess::default();
                self.async_super(self.child(n, F::Body), asynchronous, &mut access);
                if asynchronous && self.child(n, F::AsteriskToken) != 0 {
                    access.found = false;
                }
                // Before ES2015 `super` is written another way, with the classes.
                let helpers = access.found && self.options.target >= 2;
                container = Some(std::mem::replace(&mut self.super_access, helpers.then_some(access)));
            } else if kind != k::ARROW_FUNCTION {
                container = Some(self.super_access.take());
            }
        }
        self.hoisted.push(Vec::new());
        let mut new = visit_each_child(self, n);
        let hoisted = self.hoisted.pop().unwrap_or_default();
        if !hoisted.is_empty() {
            let (function, ahead) = self.move_defaults(new, &hoisted);
            new = function;
            let body = self.child(new, F::Body);
            let body = if self.kind(body) == k::BLOCK { body } else { self.f.return_block(body) };
            let mut statements = self.elements(body, F::Statements);
            let prologue = statements
                .iter()
                .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
                .count();
            statements.splice(prologue..prologue, ahead);
            let statements = self.f.declare_variables(statements, hoisted);
            let list = self.f.tree.list(body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
            let slot = self.f.list_at(statements, list.0, list.1);
            let body = self.f.update(body, &[(F::Statements, slot)]);
            new = self.f.update(new, &[(F::Body, body)]);
        }
        let this = self.has_this;
        (self.in_async, self.has_this) = saved;
        if self.pass == Pass::ObjectRest {
            new = self.rest_parameters(new, n);
        }
        if generator {
            new = self.async_generator(new, n);
        }
        (self.in_generator, self.in_for_of) = iteration;
        if self.pass == Pass::Async && asynchronous && self.child(n, F::AsteriskToken) == 0 {
            new = self.awaiter(new, n, this);
        }
        let access = match container {
            Some(outer) => std::mem::replace(&mut self.super_access, outer),
            None => None,
        };
        // The statements that stand ahead of the body: `var arguments_1 = arguments;` and
        // `const _super = …`.
        let mut ahead = Vec::new();
        if let Some(name) = captured {
            let value = self.identifier("arguments");
            let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name), (F::Initializer, value)]);
            let declarations = self.f.list(vec![declaration]);
            let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
            let statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)]);
            self.f.info(statement).starts_on_new_line = Some(true);
            self.f.custom_prologue.insert(statement);
            ahead.push(statement);
        }
        let access = access.filter(|_| kind != k::ARROW_FUNCTION);
        if let Some(access) = &access {
            if !access.names.is_empty() {
                ahead.push(self.super_variable(access));
            }
        }
        let element = access.filter(|a| a.element);
        if !ahead.is_empty() || element.is_some() {
            let body = self.child(new, F::Body);
            let concise = self.kind(body) != k::BLOCK;
            let body = if concise { self.f.return_block(body) } else { body };
            let mut statements = self.elements(body, F::Statements);
            let prologue = statements
                .iter()
                .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
                .count();
            statements.splice(prologue..prologue, ahead);
            // A list of its own, which has no place in the source.
            let slot = self.f.list(statements);
            let block = self.f.update(body, &[(F::Statements, slot)]);
            if let Some(access) = element {
                let index = self.super_index.clone();
                let text = if access.assigns {
                    format!(
                        "const {index} = (function (geti, seti) {{\n    const cache = Object.create(null);\n    return name => cache[name] || (cache[name] = {{ get value() {{ return geti(name); }}, set value(v) {{ seti(name, v); }} }});\n}})(name => super[name], (name, value) => super[name] = value);"
                    )
                } else {
                    format!("const {index} = name => super[name];")
                };
                self.f.block_helpers.insert(block, text);
            }
            new = self.f.update(new, &[(F::Body, block)]);
        }
        new
    }

    /// Where a temporary is declared for a parameter's default, which cannot see it, every
    /// default is given in the body instead (`addDefaultValueAssignmentsIfNeeded`).
    pub(super) fn move_defaults(&mut self, function: NodeId, hoisted: &[NodeId]) -> (NodeId, Vec<NodeId>) {
        let parameters = self.elements(function, F::Parameters);
        fn holds(f: &Factory, n: NodeId, names: &[NodeId]) -> bool {
            names.contains(&n) || f.tree.for_each_child(n, &mut |c| holds(f, c, names))
        }
        if self.options.target < 2 || !parameters.iter().any(|&p| holds(self.f, p, hoisted)) {
            return (function, Vec::new());
        }
        let mut ahead = Vec::new();
        let mut written = Vec::new();
        for parameter in parameters {
            let name = self.child(parameter, F::Name);
            let initializer = self.child(parameter, F::Initializer);
            if self.child(parameter, F::DotDotDotToken) != 0 {
                written.push(parameter);
                continue;
            }
            if matches!(self.kind(name), k::OBJECT_BINDING_PATTERN | k::ARRAY_BINDING_PATTERN) {
                let temporary = self.f.temporary();
                let value = if initializer != 0 {
                    let nothing = self.void_zero();
                    let test = self.binary(temporary, k::EQUALS_EQUALS_EQUALS_TOKEN, nothing);
                    self.conditional(test, initializer, temporary)
                } else {
                    temporary
                };
                let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name), (F::Initializer, value)]);
                let declarations = self.f.list(vec![declaration]);
                let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
                let statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)]);
                ahead.push(statement);
                written.push(self.f.update(parameter, &[(F::Name, temporary), (F::Initializer, 0)]));
            } else if initializer != 0 {
                let check = self.default_check(parameter, name, initializer);
                self.f.info(check).starts_on_new_line = None;
                self.f.set_range(check, crate::node::SYNTHESIZED, crate::node::SYNTHESIZED);
                ahead.push(check);
                written.push(self.f.update(parameter, &[(F::Initializer, 0)]));
            } else {
                written.push(parameter);
            }
        }
        for &statement in &ahead {
            self.f.custom_prologue.insert(statement);
        }
        let list = self.f.tree.list(function, F::Parameters).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(written, list.0, list.1);
        let mut new = self.f.update(function, &[(F::Parameters, slot)]);
        let body = self.child(new, F::Body);
        if !ahead.is_empty() && self.kind(body) != k::BLOCK {
            let block = self.f.return_block(body);
            self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
            new = self.f.update(new, &[(F::Body, block)]);
        }
        (new, ahead)
    }

    /// The reads of the surrounding function's `arguments` in `n`.
    fn argument_references(&self, n: NodeId, out: &mut Vec<NodeId>) {
        let kind = self.kind(n);
        if kind == k::IDENTIFIER {
            if self.f.tree.text(n) == units("arguments").as_slice() {
                out.push(n);
            }
            return;
        }
        if u::is_function_like_kind(kind) && kind != k::ARROW_FUNCTION {
            return;
        }
        // Names that only name.
        let name = match kind {
            k::PROPERTY_ACCESS_EXPRESSION | k::PROPERTY_ASSIGNMENT | k::PROPERTY_DECLARATION => self.child(n, F::Name),
            _ => 0,
        };
        self.f.tree.for_each_child(n, &mut |c| {
            if c != name {
                self.argument_references(c, out);
            }
            false
        });
    }

    fn is_super_access(&self, n: NodeId) -> bool {
        matches!(self.kind(n), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) && self.kind(self.child(n, F::Expression)) == k::SUPER_KEYWORD
    }

    /// Whether `async` code below `n` reads or writes `super`, and how.
    fn async_super(&self, n: NodeId, asynchronous: bool, access: &mut SuperAccess) {
        let kind = self.kind(n);
        if matches!(kind, k::CLASS_DECLARATION | k::CLASS_EXPRESSION) || u::is_function_like_kind(kind) && kind != k::ARROW_FUNCTION {
            return;
        }
        let asynchronous = asynchronous || kind == k::ARROW_FUNCTION && self.has_modifier(n, k::ASYNC_KEYWORD);
        if asynchronous {
            if self.is_super_access(n) {
                access.found = true;
            }
            let target = match kind {
                k::BINARY_EXPRESSION => {
                    let operator = self.kind(self.child(n, F::OperatorToken));
                    if (k::EQUALS_TOKEN..=k::CARET_EQUALS_TOKEN).contains(&operator) { self.child(n, F::Left) } else { 0 }
                }
                k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION
                    if matches!(self.f.tree.node(n).aux as u16, k::PLUS_PLUS_TOKEN | k::MINUS_MINUS_TOKEN) =>
                {
                    self.child(n, F::Operand)
                }
                _ => 0,
            };
            if target != 0 && self.is_super_access(self.skip_parentheses(target)) {
                access.assigns = true;
            }
        }
        self.f.tree.for_each_child(n, &mut |c| {
            self.async_super(c, asynchronous, access);
            false
        });
    }

    fn super_name(&mut self, text: &[u16]) {
        if let Some(access) = &mut self.super_access {
            if !access.names.iter().any(|n| n == text) {
                access.names.push(text.to_vec());
            }
        }
    }

    /// `super.x` as `_super.x`, `super[x]` as `_superIndex(x)`, and calls of either with `this`.
    fn super_expression(&mut self, n: NodeId) -> NodeId {
        match self.kind(n) {
            k::CALL_EXPRESSION => {
                let callee = self.child(n, F::Expression);
                if !self.is_super_access(callee) {
                    return self.await_expression(n);
                }
                let callee = self.super_expression(callee);
                let name = self.identifier("call");
                let callee = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, callee), (F::Name, name)]);
                let mut arguments = vec![self.f.token(k::THIS_KEYWORD)];
                for argument in self.elements(n, F::Arguments) {
                    arguments.push(self.one(argument));
                }
                self.call(callee, arguments)
            }
            _ if !self.is_super_access(n) => self.await_expression(n),
            k::PROPERTY_ACCESS_EXPRESSION => {
                let written = self.child(n, F::Name);
                let text = self.f.tree.text(written).to_vec();
                self.super_name(&text);
                let object = self.super_object.clone();
                let object = self.identifier(&object);
                let access = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, written)]);
                self.f.range_of(access, n);
                access
            }
            _ => {
                let mut assigns = false;
                if let Some(access) = &mut self.super_access {
                    access.element = true;
                    assigns = access.assigns;
                }
                let argument = self.child(n, F::ArgumentExpression);
                let argument = self.one(argument);
                let index = self.super_index.clone();
                let callee = self.identifier(&index);
                let mut access = self.call(callee, vec![argument]);
                if assigns {
                    let name = self.identifier("value");
                    access = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, access), (F::Name, name)]);
                }
                self.f.range_of(access, n);
                access
            }
        }
    }

    /// `const _super = Object.create(null, { x: { get: () => super.x } });`
    fn super_variable(&mut self, access: &SuperAccess) -> NodeId {
        let mut properties = Vec::new();
        for text in &access.names {
            let read = |t: &mut Self| {
                let object = t.f.token(k::SUPER_KEYWORD);
                let name = t.f.identifier(text);
                t.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)])
            };
            let parameters = self.f.list(Vec::new());
            let arrow = self.f.token(k::EQUALS_GREATER_THAN_TOKEN);
            let value = read(self);
            let getter = self.f.make(k::ARROW_FUNCTION, &[(F::Parameters, parameters), (F::EqualsGreaterThanToken, arrow), (F::Body, value)]);
            let get = self.identifier("get");
            let mut accessors = vec![self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, get), (F::Initializer, getter)])];
            if access.assigns {
                let name = self.identifier("v");
                let parameter = self.f.make(k::PARAMETER, &[(F::Name, name)]);
                let parameters = self.f.list(vec![parameter]);
                let arrow = self.f.token(k::EQUALS_GREATER_THAN_TOKEN);
                let target = read(self);
                let value = self.identifier("v");
                let value = self.assign(target, value);
                let setter = self.f.make(k::ARROW_FUNCTION, &[(F::Parameters, parameters), (F::EqualsGreaterThanToken, arrow), (F::Body, value)]);
                let set = self.identifier("set");
                accessors.push(self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, set), (F::Initializer, setter)]));
            }
            let accessors = self.f.list(accessors);
            let accessors = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, accessors)]);
            let name = self.f.identifier(text);
            properties.push(self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, name), (F::Initializer, accessors)]));
        }
        let properties = self.f.list(properties);
        let properties = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)]);
        self.f.tree.node_mut(properties).bits |= bits::MULTI_LINE;
        let null = self.f.token(k::NULL_KEYWORD);
        let create = self.method_call("Object", "create", vec![null, properties]);
        let object = self.super_object.clone();
        let name = self.identifier(&object);
        let declaration = self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name), (F::Initializer, create)]);
        let declarations = self.f.list(vec![declaration]);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        self.f.tree.node_mut(list).flags |= flags::CONST;
        self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)])
    }

    /// `__awaiter(this, void 0, void 0, function* () { ... })`
    fn awaiter(&mut self, n: NodeId, original: NodeId, this: bool) -> NodeId {
        let simple = self.f.tree.elements(original, F::Parameters).iter().all(|&p| {
            self.kind(self.child(p, F::Name)) == k::IDENTIFIER && self.child(p, F::Initializer) == 0
        });
        self.f.helper(AWAITER_PRIORITY, AWAITER);
        let arrow = self.kind(n) == k::ARROW_FUNCTION;
        let body = self.child(n, F::Body);
        let inner = if self.kind(body) == k::BLOCK { body } else { self.f.return_block(body) };
        let star = self.f.token(k::ASTERISK_TOKEN);
        let parameters = self.f.list(Vec::new());
        let arrow_arguments;
        let (parameters, outer) = if simple {
            arrow_arguments = None;
            (parameters, None)
        } else {
            let (outer, names) = self.outer_parameters(n, arrow);
            arrow_arguments = Some(names);
            let inner = self.f.tree.list(n, F::Parameters).map_or((-1, -1), |l| (l.pos, l.end));
            let inner_parameters = self.elements(n, F::Parameters);
            (self.f.list_at(inner_parameters, inner.0, inner.1), Some(outer))
        };
        let generator = self.f.make(k::FUNCTION_EXPRESSION, &[(F::AsteriskToken, star), (F::Parameters, parameters), (F::Body, inner)]);
        self.f.reuse_temporaries.insert(generator);
        let replaced = self.classes.lexical_this.get(&n).or_else(|| self.classes.lexical_this.get(&original)).copied();
        // A `this` made for a static member's arrow is substituted like a written one.
        let first = match replaced {
            _ if !this => self.void_zero(),
            Some(alias) => alias,
            None => self.f.token(k::THIS_KEYWORD),
        };
        let second = match arrow_arguments {
            None => self.void_zero(),
            Some(names) if arrow => {
                let slot = self.f.list(names);
                self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, slot)])
            }
            Some(_) => self.identifier("arguments"),
        };
        if let Some(alias) = replaced {
            self.f.static_this.insert(generator, alias);
        }
        let third = self.void_zero();
        let callee = self.f.helper_name("__awaiter");
        let call = self.call(callee, vec![first, second, third, generator]);
        let modifiers: Vec<NodeId> = self.elements(n, F::Modifiers).into_iter().filter(|&m| self.kind(m) != k::ASYNC_KEYWORD).collect();
        let modifiers = if modifiers.is_empty() { 0 } else { self.f.list(modifiers) };
        let new_body = if arrow {
            call
        } else {
            let statement = self.f.make(k::RETURN_STATEMENT, &[(F::Expression, call)]);
            let statements = self.f.list(vec![statement]);
            let block = self.f.make(k::BLOCK, &[(F::Statements, statements)]);
            self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
            self.f.range_of(block, body);
            block
        };
        match outer {
            None => self.f.update(n, &[(F::Modifiers, modifiers), (F::Body, new_body)]),
            Some(outer) => self.f.update(n, &[(F::Modifiers, modifiers), (F::Parameters, outer), (F::Body, new_body)]),
        }
    }

    /// The parameters left on an `async` function whose own need evaluating inside the
    /// generator, and what an arrow passes on to it.
    fn outer_parameters(&mut self, function: NodeId, arrow: bool) -> (u32, Vec<NodeId>) {
        let mut parameters = Vec::new();
        let mut names = Vec::new();
        for parameter in self.elements(function, F::Parameters) {
            let dots = self.child(parameter, F::DotDotDotToken);
            if dots != 0 || self.child(parameter, F::Initializer) != 0 {
                if arrow {
                    let name = self.f.unique_identifier(&units("args"));
                    let dots = self.f.token(k::DOT_DOT_DOT_TOKEN);
                    parameters.push(self.f.make(k::PARAMETER, &[(F::DotDotDotToken, dots), (F::Name, name)]));
                    names.push(self.f.make(k::SPREAD_ELEMENT, &[(F::Expression, name)]));
                }
                break;
            }
            let written = self.child(parameter, F::Name);
            let name = if self.kind(written) == k::IDENTIFIER {
                let base = self.f.tree.text(written).to_vec();
                self.f.unique_identifier(&base)
            } else {
                let name = self.f.temporary();
                self.f.reserved.insert(name);
                name
            };
            parameters.push(self.f.make(k::PARAMETER, &[(F::Name, name)]));
            names.push(name);
        }
        let range = self.f.tree.list(function, F::Parameters).map_or((-1, -1), |l| (l.pos, l.end));
        (self.f.list_at(parameters, range.0, range.1), names)
    }

    fn await_expression(&mut self, n: NodeId) -> NodeId {
        // (In any function, whether or not it may `await`.)
        if !self.in_async && self.hoisted.len() == 1 || self.kind(n) != k::AWAIT_EXPRESSION {
            return visit_each_child(self, n);
        }
        let expression = self.child(n, F::Expression);
        let expression = self.one(expression);
        let node = self.f.make(k::YIELD_EXPRESSION, &[(F::Expression, expression)]);
        self.f.range_of(node, n);
        self.f.set_original(node, n);
        node
    }

    // ---- ES2021, ES2016 ----------------------------------------------------------------------

    /// `a ||= b` as `a || (a = b)`.
    fn logical_assignment(&mut self, n: NodeId) -> NodeId {
        if self.kind(n) != k::BINARY_EXPRESSION {
            return visit_each_child(self, n);
        }
        let operator = match self.kind(self.child(n, F::OperatorToken)) {
            k::BAR_BAR_EQUALS_TOKEN => k::BAR_BAR_TOKEN,
            k::AMPERSAND_AMPERSAND_EQUALS_TOKEN => k::AMPERSAND_AMPERSAND_TOKEN,
            k::QUESTION_QUESTION_EQUALS_TOKEN => k::QUESTION_QUESTION_TOKEN,
            _ => return visit_each_child(self, n),
        };
        let (left, right) = (self.child(n, F::Left), self.child(n, F::Right));
        let mut left = self.one(left);
        while self.kind(left) == k::PARENTHESIZED_EXPRESSION {
            left = self.child(left, F::Expression);
        }
        let mut right = self.one(right);
        while self.kind(right) == k::PARENTHESIZED_EXPRESSION {
            right = self.child(right, F::Expression);
        }
        let mut target = left;
        let kind = self.kind(left);
        if matches!(kind, k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) {
            let object = self.child(left, F::Expression);
            let (object_again, object_first) = if self.is_copiable(object) {
                (object, object)
            } else {
                let temporary = self.temporary(true);
                (temporary, self.assign(temporary, object))
            };
            if kind == k::PROPERTY_ACCESS_EXPRESSION {
                let name = self.child(left, F::Name);
                target = self.f.make(kind, &[(F::Expression, object_again), (F::Name, name)]);
                left = self.f.make(kind, &[(F::Expression, object_first), (F::Name, name)]);
            } else {
                let argument = self.child(left, F::ArgumentExpression);
                let (argument_again, argument_first) = if self.is_copiable(argument) {
                    (argument, argument)
                } else {
                    let temporary = self.temporary(true);
                    (temporary, self.assign(temporary, argument))
                };
                target = self.f.make(kind, &[(F::Expression, object_again), (F::ArgumentExpression, argument_again)]);
                left = self.f.make(kind, &[(F::Expression, object_first), (F::ArgumentExpression, argument_first)]);
            }
        }
        let assignment = self.assign(target, right);
        let assignment = self.f.make(k::PARENTHESIZED_EXPRESSION, &[(F::Expression, assignment)]);
        self.binary(left, operator, assignment)
    }

    /// `a ** b` as `Math.pow(a, b)`.
    fn power(&mut self, n: NodeId) -> NodeId {
        if self.kind(n) != k::BINARY_EXPRESSION {
            return visit_each_child(self, n);
        }
        let operator = self.kind(self.child(n, F::OperatorToken));
        if !matches!(operator, k::ASTERISK_ASTERISK_TOKEN | k::ASTERISK_ASTERISK_EQUALS_TOKEN) {
            return visit_each_child(self, n);
        }
        let (left, right) = (self.child(n, F::Left), self.child(n, F::Right));
        let left = self.one(left);
        let right = self.one(right);
        if operator == k::ASTERISK_ASTERISK_TOKEN {
            let call = self.method_call("Math", "pow", vec![left, right]);
            self.f.range_of(call, n);
            return call;
        }
        let (mut target, mut value) = (left, left);
        match self.kind(left) {
            k::ELEMENT_ACCESS_EXPRESSION => {
                let object = self.temporary(true);
                let argument = self.temporary(true);
                let (o, a) = (self.child(left, F::Expression), self.child(left, F::ArgumentExpression));
                let first_object = self.assign(object, o);
                self.f.range_of(first_object, o);
                let first_argument = self.assign(argument, a);
                self.f.range_of(first_argument, a);
                target = self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, first_object), (F::ArgumentExpression, first_argument)]);
                value = self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, object), (F::ArgumentExpression, argument)]);
                self.f.range_of(target, left);
                self.f.range_of(value, left);
            }
            k::PROPERTY_ACCESS_EXPRESSION => {
                let object = self.temporary(true);
                let (o, name) = (self.child(left, F::Expression), self.child(left, F::Name));
                let first = self.assign(object, o);
                self.f.range_of(first, o);
                target = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, first), (F::Name, name)]);
                value = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)]);
                self.f.range_of(target, left);
                self.f.range_of(value, left);
            }
            _ => {}
        }
        let call = self.method_call("Math", "pow", vec![value, right]);
        self.f.range_of(call, n);
        let assignment = self.assign(target, call);
        self.f.range_of(assignment, n);
        assignment
    }

    // ---- ES2018 ------------------------------------------------------------------------------

    /// `{ ...a, b }` as `Object.assign(Object.assign({}, a), { b })`.
    fn spread(&mut self, n: NodeId) -> NodeId {
        if self.kind(n) != k::OBJECT_LITERAL_EXPRESSION
            || !self.f.tree.elements(n, F::Properties).iter().any(|&p| self.kind(p) == k::SPREAD_ASSIGNMENT)
        {
            return visit_each_child(self, n);
        }
        let mut segments = Vec::new();
        let mut properties = Vec::new();
        for property in self.elements(n, F::Properties) {
            if self.kind(property) == k::SPREAD_ASSIGNMENT {
                if !properties.is_empty() {
                    segments.push(self.object(std::mem::take(&mut properties)));
                }
                let expression = self.child(property, F::Expression);
                segments.push(self.one(expression));
            } else {
                properties.push(self.one(property));
            }
        }
        if !properties.is_empty() {
            segments.push(self.object(properties));
        }
        if self.kind(segments[0]) != k::OBJECT_LITERAL_EXPRESSION {
            let empty = self.object(Vec::new());
            segments.insert(0, empty);
        }
        let mut expression = segments[0];
        if segments.len() == 1 {
            return self.object_assign(segments);
        }
        for &segment in &segments[1..] {
            expression = self.object_assign(vec![expression, segment]);
        }
        expression
    }

    /// `createAssignHelper`: `Object.assign`, or `__assign` before ES2015.
    fn object_assign(&mut self, arguments: Vec<NodeId>) -> NodeId {
        if self.options.target >= 2 {
            return self.method_call("Object", "assign", arguments);
        }
        self.f.helper(helpers::ASSIGN_PRIORITY, helpers::ASSIGN);
        let callee = self.f.helper_name("__assign");
        self.call(callee, arguments)
    }

    fn object(&mut self, properties: Vec<NodeId>) -> NodeId {
        let properties = self.f.list(properties);
        self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)])
    }

    // ---- ES2020 ------------------------------------------------------------------------------

    fn is_optional_chain(&self, n: NodeId) -> bool {
        matches!(self.kind(n), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION | k::CALL_EXPRESSION)
            && self.f.tree.flags(n) & flags::OPTIONAL_CHAIN != 0
    }

    fn skip_parentheses(&self, mut n: NodeId) -> NodeId {
        while self.kind(n) == k::PARENTHESIZED_EXPRESSION {
            n = self.child(n, F::Expression);
        }
        n
    }

    /// `left !== null && right !== void 0`, or `===` and `||` when inverted.
    fn not_null(&mut self, left: NodeId, right: NodeId, invert: bool) -> NodeId {
        let equality = if invert { k::EQUALS_EQUALS_EQUALS_TOKEN } else { k::EXCLAMATION_EQUALS_EQUALS_TOKEN };
        let null = self.f.token(k::NULL_KEYWORD);
        let first = self.binary(left, equality, null);
        let zero = self.void_zero();
        let second = self.binary(right, equality, zero);
        self.binary(first, if invert { k::BAR_BAR_TOKEN } else { k::AMPERSAND_AMPERSAND_TOKEN }, second)
    }

    fn optional(&mut self, n: NodeId) -> NodeId {
        match self.kind(n) {
            k::CALL_EXPRESSION | k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION if self.is_optional_chain(n) => {
                self.optional_expression(n, false, false).0
            }
            k::CALL_EXPRESSION => {
                let callee = self.child(n, F::Expression);
                if self.kind(callee) == k::PARENTHESIZED_EXPRESSION && self.is_optional_chain(self.skip_parentheses(callee)) {
                    self.unsupported = true;
                }
                visit_each_child(self, n)
            }
            k::BINARY_EXPRESSION if self.kind(self.child(n, F::OperatorToken)) == k::QUESTION_QUESTION_TOKEN => {
                let (left, right) = (self.child(n, F::Left), self.child(n, F::Right));
                let mut left = self.one(left);
                let mut again = left;
                if !self.is_copiable(left) {
                    again = self.temporary(true);
                    left = self.assign(again, left);
                }
                let condition = self.not_null(left, again, false);
                let right = self.one(right);
                let node = self.conditional(condition, again, right);
                self.f.range_of(node, n);
                node
            }
            k::DELETE_EXPRESSION => {
                let expression = self.child(n, F::Expression);
                let inner = self.skip_parentheses(expression);
                if self.is_optional_chain(inner) {
                    let node = self.optional_expression(inner, false, true).0;
                    self.f.set_original(node, n);
                    return node;
                }
                visit_each_child(self, n)
            }
            _ => visit_each_child(self, n),
        }
    }

    /// The value of a chain's start, with what `this` is where it is then called.
    fn chain_left(&mut self, n: NodeId, capture: bool) -> (NodeId, NodeId) {
        match self.kind(n) {
            k::PARENTHESIZED_EXPRESSION => {
                let inner = self.child(n, F::Expression);
                let (value, this) = self.chain_left(inner, capture);
                (self.f.update(n, &[(F::Expression, value)]), this)
            }
            k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION => {
                if self.is_optional_chain(n) {
                    return self.optional_expression(n, capture, false);
                }
                let object = self.child(n, F::Expression);
                let mut object = self.one(object);
                let mut this = 0;
                if capture {
                    if self.is_copiable(object) {
                        this = object;
                    } else {
                        this = self.temporary(true);
                        object = self.assign(this, object);
                    }
                }
                let new = if self.kind(n) == k::PROPERTY_ACCESS_EXPRESSION {
                    self.f.update(n, &[(F::Expression, object)])
                } else {
                    let argument = self.child(n, F::ArgumentExpression);
                    let argument = self.one(argument);
                    self.f.update(n, &[(F::Expression, object), (F::ArgumentExpression, argument)])
                };
                (new, this)
            }
            k::CALL_EXPRESSION if self.is_optional_chain(n) => self.optional_expression(n, capture, false),
            _ => (self.one(n), 0),
        }
    }

    /// `restoreOuterExpressions` for what was partially emitted around `outer`.
    fn restore_partial(&mut self, outer: NodeId, inner: NodeId) -> NodeId {
        if self.kind(outer) != k::PARTIALLY_EMITTED_EXPRESSION {
            return inner;
        }
        let within = self.child(outer, F::Expression);
        let inner = self.restore_partial(within, inner);
        self.f.update(outer, &[(F::Expression, inner)])
    }

    fn optional_expression(&mut self, n: NodeId, capture: bool, delete: bool) -> (NodeId, NodeId) {
        // The links from the one with `?.` outwards.
        let mut links = vec![n];
        let mut first = n;
        while self.child(first, F::QuestionDotToken) == 0 {
            let mut inner = self.child(first, F::Expression);
            while self.kind(inner) == k::PARTIALLY_EMITTED_EXPRESSION {
                inner = self.child(inner, F::Expression);
            }
            if !self.is_optional_chain(inner) {
                self.unsupported = true;
                return (n, 0);
            }
            first = inner;
            links.insert(0, first);
        }
        let mut expression = self.child(first, F::Expression);
        while self.kind(expression) == k::PARTIALLY_EMITTED_EXPRESSION {
            expression = self.child(expression, F::Expression);
        }
        let is_call = self.kind(links[0]) == k::CALL_EXPRESSION;
        let (left, left_this) = self.chain_left(expression, is_call);
        let left = self.restore_partial(self.child(first, F::Expression), left);
        let mut captured = left;
        let mut left_expression = left;
        if !self.is_copiable(captured) {
            captured = self.temporary(true);
            left_expression = self.assign(captured, left_expression);
        }
        let mut right = captured;
        let mut this = 0;
        for (i, &segment) in links.iter().enumerate() {
            match self.kind(segment) {
                kind @ (k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION) => {
                    if i == links.len() - 1 && capture {
                        if self.is_copiable(right) {
                            this = right;
                        } else {
                            this = self.temporary(true);
                            right = self.assign(this, right);
                        }
                    }
                    right = if kind == k::PROPERTY_ACCESS_EXPRESSION {
                        let name = self.child(segment, F::Name);
                        self.f.make(kind, &[(F::Expression, right), (F::Name, name)])
                    } else {
                        let argument = self.child(segment, F::ArgumentExpression);
                        let argument = self.one(argument);
                        self.f.make(kind, &[(F::Expression, right), (F::ArgumentExpression, argument)])
                    };
                }
                _ => {
                    let mut arguments = Vec::new();
                    for argument in self.elements(segment, F::Arguments) {
                        arguments.push(self.one(argument));
                    }
                    if i == 0 && left_this != 0 {
                        let this_argument = if self.kind(left_this) == k::SUPER_KEYWORD {
                            self.f.token(k::THIS_KEYWORD)
                        } else if self.f.is_temporary(left_this) {
                            left_this
                        } else {
                            // A name of the source is passed on as a clone, which is not mapped.
                            let clone = self.f.clone_node(left_this);
                            if self.kind(clone) == k::IDENTIFIER {
                                self.f.reference_locations.insert(clone, left_this);
                            }
                            self.f.add_emit_flags(clone, ef::NO_COMMENTS);
                            clone
                        };
                        let name = self.identifier("call");
                        let callee = self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, right), (F::Name, name)]);
                        arguments.insert(0, this_argument);
                        right = self.call(callee, arguments);
                    } else {
                        right = self.call(right, arguments);
                    }
                }
            }
            self.f.set_original(right, segment);
        }
        let condition = self.not_null(left_expression, captured, true);
        let target = if delete {
            let yes = self.f.token(k::TRUE_KEYWORD);
            let remove = self.f.make(k::DELETE_EXPRESSION, &[(F::Expression, right)]);
            self.conditional(condition, yes, remove)
        } else {
            let zero = self.void_zero();
            self.conditional(condition, zero, right)
        };
        self.f.range_of(target, n);
        (target, this)
    }
}

const AWAITER: &str = r#"var __awaiter = (this && this.__awaiter) || function (thisArg, _arguments, P, generator) {
    function adopt(value) { return value instanceof P ? value : new P(function (resolve) { resolve(value); }); }
    return new (P || (P = Promise))(function (resolve, reject) {
        function fulfilled(value) { try { step(generator.next(value)); } catch (e) { reject(e); } }
        function rejected(value) { try { step(generator["throw"](value)); } catch (e) { reject(e); } }
        function step(result) { result.done ? resolve(result.value) : adopt(result.value).then(fulfilled, rejected); }
        step((generator = generator.apply(thisArg, _arguments || [])).next());
    });
};"#;
