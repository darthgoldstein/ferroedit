//! The transforms for targets before ESNext: class fields, ES2021, ES2020, ES2019, ES2018,
//! ES2017 and ES2016. What they cannot write yet they report, and the file is then written as
//! nothing rather than wrongly.

use ferroedit_ts_syntax::ast::{bits, flags, NodeId, LIST_BIT};
use ferroedit_ts_syntax::hash::{HashMap, HashSet};
use ferroedit_ts_syntax::kind as k;
use ferroedit_ts_syntax::schema::F;
use ferroedit_ts_syntax::utilities as u;

use super::{Options, Resolver};
use crate::paren::Paren;
use crate::factory::{visit_each_child, Factory, Visited, Visitor};
use crate::node::emit as ef;

#[path = "async_iteration.rs"]
mod async_iteration;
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
    /// Whether the class whose static members are being moved keeps a lexical environment,
    /// which maps what they assign to their names.
    static_facts: bool,
    /// The names that refer to a class expression, which are read through its temporary.
    class_aliases: HashMap<NodeId, NodeId>,
    options: &'a Options,
    pass: Pass,
    /// The temporaries to declare in each function being visited.
    hoisted: Vec<Vec<NodeId>>,
    /// Inside the body of a function being made a generator.
    in_async: bool,
    /// Whether `this` means something where the visit is.
    has_this: bool,
    /// What `this` is read as in the static member being moved out of its class, and whether
    /// that is mapped to the `this` it replaces.
    this_alias: Option<(NodeId, bool)>,
    /// Inside a `static` block, where the replacement is not mapped.
    in_static_block: bool,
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
    /// The class expression being visited that is named by where it is written.
    assigned_name: Option<(NodeId, Vec<u16>)>,
    /// What follows the variable statement a decorated class declaration became.
    after_decorated: Option<Vec<NodeId>>,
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
    if target < 9 || !options.use_define_for_class_fields {
        passes.push(Pass::ClassFields);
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
    for pass in passes {
        // At the top of a file that is not strict, `this` is the global object.
        let strict = options.always_strict
            || f.tree.external_module_indicator != 0
            || f.tree.elements(f.tree.root, F::Statements).first().is_some_and(|&s| {
                f.tree.kind(s) == k::EXPRESSION_STATEMENT && f.tree.text(f.tree.child(s, F::Expression)) == units("use strict").as_slice()
            });
        let mut t = Down { f, place: 0, in_generator: false, in_for_of: false, argument_aliases: HashMap::default(), super_access: None, super_object: super_object.clone(), super_index: super_index.clone(), unused: HashSet::default(), exported_variables: false, static_facts: false, resolver: &mut *resolver, class_aliases: HashMap::default(), options, pass, hoisted: vec![Vec::new()], in_async: false, has_this: !strict, this_alias: None, in_static_block: false, assigned_name: None, after_decorated: None, unsupported: false };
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
        if t.unsupported {
            return false;
        }
    }
    true
}

/// What no pass here writes: `using`, standard decorators and private names.
fn needs_more(f: &Factory, options: &Options, node: NodeId) -> bool {
    let tree = &f.tree;
    let target = options.target;
    let kind = tree.kind(node);
    let here = match kind {
        k::VARIABLE_DECLARATION_LIST => tree.flags(node) & flags::USING != 0,
        k::DECORATOR => !options.experimental_decorators,
        k::PRIVATE_IDENTIFIER => target < 9,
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
            return Visited::One(self.function(n));
        }
        match self.pass {
            Pass::ClassFields => {
                self.name_class(n);
                match kind {
                    k::CLASS_DECLARATION => {
                        let alias = self.this_alias.take();
                        let visited = self.class(n, false);
                        self.this_alias = alias;
                        visited
                    }
                    k::CLASS_EXPRESSION => {
                        let alias = self.this_alias.take();
                        let visited = self.class(n, true);
                        self.this_alias = alias;
                        visited
                    }
                    k::THIS_KEYWORD => Visited::One(match self.this_alias {
                        Some((alias, true)) if !self.in_static_block => self.read_as(alias, n),
                        Some((alias, _)) => alias,
                        None => n,
                    }),
                    k::IDENTIFIER => Visited::One(self.class_aliases.get(&n).copied().map_or(n, |alias| self.read_as(alias, n))),
                    k::VARIABLE_STATEMENT if self.decorated_declaration(n) => {
                        let outer = self.after_decorated.replace(Vec::new());
                        let statement = visit_each_child(self, n);
                        let after = std::mem::replace(&mut self.after_decorated, outer).unwrap_or_default();
                        if after.is_empty() {
                            Visited::One(statement)
                        } else {
                            let mut out = vec![statement];
                            out.extend(after);
                            Visited::Many(out)
                        }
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
        let outer_alias = self.this_alias;
        if kind != k::ARROW_FUNCTION {
            self.has_this = true;
            self.this_alias = None;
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
                container = Some(std::mem::replace(&mut self.super_access, access.found.then_some(access)));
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
                container = Some(std::mem::replace(&mut self.super_access, access.found.then_some(access)));
            } else if kind != k::ARROW_FUNCTION {
                container = Some(self.super_access.take());
            }
        }
        self.hoisted.push(Vec::new());
        let mut new = visit_each_child(self, n);
        let hoisted = self.hoisted.pop().unwrap_or_default();
        if !hoisted.is_empty() {
            let body = self.child(new, F::Body);
            let body = if self.kind(body) == k::BLOCK { body } else { self.f.return_block(body) };
            let statements = self.elements(body, F::Statements);
            let statements = self.f.declare_variables(statements, hoisted);
            let list = self.f.tree.list(body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
            let slot = self.f.list_at(statements, list.0, list.1);
            let body = self.f.update(body, &[(F::Statements, slot)]);
            new = self.f.update(new, &[(F::Body, body)]);
        }
        let this = self.has_this;
        (self.in_async, self.has_this) = saved;
        self.this_alias = outer_alias;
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
        let first = if this { self.f.token(k::THIS_KEYWORD) } else { self.void_zero() };
        let second = match arrow_arguments {
            None => self.void_zero(),
            Some(names) if arrow => {
                let slot = self.f.list(names);
                self.f.make(k::ARRAY_LITERAL_EXPRESSION, &[(F::Elements, slot)])
            }
            Some(_) => self.identifier("arguments"),
        };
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
        if !self.in_async || self.kind(n) != k::AWAIT_EXPRESSION {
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
            return self.method_call("Object", "assign", segments);
        }
        for &segment in &segments[1..] {
            expression = self.method_call("Object", "assign", vec![expression, segment]);
        }
        expression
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

    // ---- class fields ------------------------------------------------------------------------

    fn is_field(&self, member: NodeId) -> bool {
        self.kind(member) == k::PROPERTY_DECLARATION
    }

    fn has_fields(&self, class: NodeId) -> bool {
        self.f.tree.elements(class, F::Members).iter().any(|&m| self.is_field(m))
    }

    /// `Object.defineProperty(object, "name", { … value })`, which is how a field is written
    /// with `useDefineForClassFields`.
    fn define_property(&mut self, object: NodeId, name: NodeId, value: NodeId) -> NodeId {
        let name = match self.kind(name) {
            k::IDENTIFIER => {
                let text = self.f.tree.text(name).to_vec();
                self.f.string(&text)
            }
            k::STRING_LITERAL | k::NUMERIC_LITERAL => name,
            _ => {
                self.unsupported = true;
                name
            }
        };
        let mut properties = Vec::new();
        for key in ["enumerable", "configurable", "writable", "value"] {
            let initializer = if key == "value" { value } else { self.f.token(k::TRUE_KEYWORD) };
            let key = self.identifier(key);
            properties.push(self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, key), (F::Initializer, initializer)]));
        }
        let properties = self.f.list(properties);
        let descriptor = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)]);
        self.f.tree.node_mut(descriptor).bits |= bits::MULTI_LINE;
        self.method_call("Object", "defineProperty", vec![object, name, descriptor])
    }

    /// The field a parameter property declares, defined to the parameter's value.
    fn parameter_statement(&mut self, field: NodeId, parameter: NodeId) -> NodeId {
        let name = self.child(field, F::Name);
        let text = self.f.tree.text(name).to_vec();
        let local = self.f.identifier(&text);
        let written = self.child(parameter, F::Name);
        let at = (self.f.tree.node(written).pos, self.f.tree.node(written).end);
        self.f.info(local).source_map_range = Some(at);
        self.f.add_emit_flags(local, ef::NO_COMMENTS);
        let this = self.f.token(k::THIS_KEYWORD);
        let call = self.define_property(this, name, local);
        let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, call)]);
        self.f.set_original(statement, parameter);
        let whole = (self.f.tree.node(parameter).pos, self.f.tree.node(parameter).end);
        self.f.info(statement).source_map_range = Some(whole);
        statement
    }

    /// `this.name = value;` or `C.name = value;`
    fn field_statement(&mut self, object: NodeId, field: NodeId, value: NodeId) -> NodeId {
        let name = self.child(field, F::Name);
        let define = self.options.use_define_for_class_fields;
        let target = match self.kind(name) {
            k::IDENTIFIER => self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, object), (F::Name, name)]),
            k::STRING_LITERAL | k::NUMERIC_LITERAL => {
                self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, object), (F::ArgumentExpression, name)])
            }
            _ => {
                self.unsupported = true;
                object
            }
        };
        self.f.add_emit_flags(target, ef::NO_COMMENTS | ef::NO_NESTED_SOURCE_MAPS);
        // The member is mapped to the field's name, the statement to the field past its modifiers.
        let at = (self.f.tree.node(name).pos, self.f.tree.node(name).end);
        self.f.info(target).source_map_range = Some(at);
        let past = self.f.tree.elements(field, F::Modifiers).last().map(|&m| self.f.tree.node(m).end);
        let whole = (past.unwrap_or(self.f.tree.node(field).pos), self.f.tree.node(field).end);
        let assignment = if define {
            let value = if value != 0 { value } else { self.void_zero() };
            self.define_property(object, name, value)
        } else {
            self.assign(target, value)
        };
        // After the class, not in a `static` block of it.
        if self.has_modifier(field, k::STATIC_KEYWORD) && self.static_facts {
            self.f.info(assignment).source_map_range = Some(at);
        }
        let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, assignment)]);
        self.f.range_of(statement, field);
        self.f.set_original(statement, field);
        self.f.info(statement).source_map_range = Some(whole);
        statement
    }

    /// Whether a variable statement is what the decorators made of a class declaration.
    fn decorated_declaration(&self, statement: NodeId) -> bool {
        let list = self.child(statement, F::DeclarationList);
        let declarations = self.f.tree.elements(list, F::Declarations);
        declarations.len() == 1 && {
            let value = self.child(declarations[0], F::Initializer);
            value != 0 && self.kind(value) == k::CLASS_EXPRESSION && self.kind(self.f.original(value)) == k::CLASS_DECLARATION
        }
    }

    /// Remembers the name an anonymous class expression takes from where it is written.
    fn name_class(&mut self, n: NodeId) {
        let (name, value) = match self.kind(n) {
            k::VARIABLE_DECLARATION | k::PROPERTY_ASSIGNMENT | k::PARAMETER | k::BINDING_ELEMENT | k::PROPERTY_DECLARATION => {
                (self.child(n, F::Name), self.child(n, F::Initializer))
            }
            k::BINARY_EXPRESSION => {
                let operator = self.kind(self.child(n, F::OperatorToken));
                if !matches!(operator, k::EQUALS_TOKEN | k::BAR_BAR_EQUALS_TOKEN | k::AMPERSAND_AMPERSAND_EQUALS_TOKEN | k::QUESTION_QUESTION_EQUALS_TOKEN) {
                    return;
                }
                (self.child(n, F::Left), self.child(n, F::Right))
            }
            k::EXPORT_ASSIGNMENT => (0, self.child(n, F::Expression)),
            _ => return,
        };
        if value == 0 {
            return;
        }
        let mut value = value;
        while matches!(self.kind(value), k::PARENTHESIZED_EXPRESSION | k::PARTIALLY_EMITTED_EXPRESSION) {
            value = self.child(value, F::Expression);
        }
        if self.kind(value) != k::CLASS_EXPRESSION || self.child(value, F::Name) != 0 {
            return;
        }
        let text = match (name, if name == 0 { 0 } else { self.kind(name) }) {
            (0, _) if self.kind(n) == k::EXPORT_ASSIGNMENT => units("default"),
            (_, k::IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL) => self.f.tree.text(name).to_vec(),
            // A name that has to be computed is not ported.
            (_, k::COMPUTED_PROPERTY_NAME) => Vec::new(),
            _ => return,
        };
        self.assigned_name = Some((value, text));
    }

    /// The temporary `alias` where `written` is, and mapped to it.
    fn read_as(&mut self, alias: NodeId, written: NodeId) -> NodeId {
        let node = self.f.make(k::PARTIALLY_EMITTED_EXPRESSION, &[(F::Expression, alias)]);
        self.f.range_of(node, written);
        node
    }

    fn has_async_arrow(&self, n: NodeId) -> bool {
        self.kind(n) == k::ARROW_FUNCTION && self.has_modifier(n, k::ASYNC_KEYWORD)
            || self.f.tree.for_each_child(n, &mut |c| self.has_async_arrow(c))
    }

    /// Whether `this` or `super` of the surrounding scope is read in `n`.
    fn reads_lexically(&self, n: NodeId, kind: u16) -> bool {
        let here = self.kind(n);
        if here == kind {
            return true;
        }
        if here != k::ARROW_FUNCTION && (u::is_function_like_kind(here) || matches!(here, k::CLASS_DECLARATION | k::CLASS_EXPRESSION)) {
            return false;
        }
        self.f.tree.for_each_child(n, &mut |c| self.reads_lexically(c, kind))
    }

    fn reads_name(&self, n: NodeId, name: &[u16]) -> bool {
        self.kind(n) == k::IDENTIFIER && self.f.tree.text(n) == name || self.f.tree.for_each_child(n, &mut |c| self.reads_name(c, name))
    }

    /// `(() => { … })()`, which a `static` block is written as before ES2022.
    fn static_block(&mut self, block: NodeId) -> NodeId {
        let body = self.child(block, F::Body);
        self.hoisted.push(Vec::new());
        let was = std::mem::replace(&mut self.has_this, true);
        let was_in_block = std::mem::replace(&mut self.in_static_block, true);
        let new = self.one(body);
        self.has_this = was;
        self.in_static_block = was_in_block;
        let hoisted = self.hoisted.pop().unwrap_or_default();
        let mut statements = self.elements(new, F::Statements);
        if !hoisted.is_empty() {
            statements = self.f.declare_variables(statements, hoisted);
        }
        let list = self.f.tree.list(body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(statements, list.0, list.1);
        let body = self.f.make(k::BLOCK, &[(F::Statements, slot)]);
        self.f.tree.node_mut(body).bits |= bits::MULTI_LINE;
        let parameters = self.f.list(Vec::new());
        let arrow = self.f.token(k::EQUALS_GREATER_THAN_TOKEN);
        let function = self.f.make(k::ARROW_FUNCTION, &[(F::Parameters, parameters), (F::EqualsGreaterThanToken, arrow), (F::Body, body)]);
        self.f.set_original(function, block);
        let function = self.f.parenthesize(function, Paren::LeftSideOfAccess);
        let call = self.call(function, Vec::new());
        self.f.range_of(call, block);
        call
    }

    /// What a static member does, moved out of the class onto `object`.
    fn static_member(&mut self, member: NodeId, object: NodeId) -> NodeId {
        if self.kind(member) == k::CLASS_STATIC_BLOCK_DECLARATION {
            let call = self.static_block(member);
            let statement = self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, call)]);
            self.f.range_of(statement, member);
            self.f.set_original(statement, member);
            return statement;
        }
        let value = self.child(member, F::Initializer);
        self.hoisted.push(Vec::new());
        let was_in_block = std::mem::replace(&mut self.in_static_block, false);
        let value = self.one(value);
        self.in_static_block = was_in_block;
        let hoisted = self.hoisted.pop().unwrap_or_default();
        if let Some(outer) = self.hoisted.last_mut() {
            outer.extend(hoisted);
        }
        self.field_statement(object, member, value)
    }

    fn class(&mut self, n: NodeId, expression: bool) -> Visited {
        let target = self.options.target;
        let has_blocks = target < 9 && self.f.tree.elements(n, F::Members).iter().any(|&m| self.kind(m) == k::CLASS_STATIC_BLOCK_DECLARATION);
        let assigned = self.assigned_name.take_if(|(class, _)| *class == n).map(|(_, name)| name);
        if !self.has_fields(n) && !has_blocks {
            return Visited::One(visit_each_child(self, n));
        }
        let class_name = self.child(n, F::Name);
        let members = self.elements(n, F::Members);
        let mut instance = Vec::new();
        let mut statics = Vec::new();
        // With `useDefineForClassFields`, a field without an initializer is defined too.
        let define = self.options.use_define_for_class_fields && target < 9;
        for &member in &members {
            if has_blocks && self.kind(member) == k::CLASS_STATIC_BLOCK_DECLARATION {
                statics.push(member);
                continue;
            }
            if !self.is_field(member) {
                continue;
            }
            let (name, value) = (self.child(member, F::Name), self.child(member, F::Initializer));
            if self.has_modifier(member, k::ACCESSOR_KEYWORD)
                || !matches!(self.kind(name), k::IDENTIFIER | k::STRING_LITERAL | k::NUMERIC_LITERAL)
                || self.f.tree.elements(member, F::Modifiers).iter().any(|&m| self.kind(m) == k::DECORATOR)
            {
                self.unsupported = true;
            }
            let is_static = self.has_modifier(member, k::STATIC_KEYWORD);
            if value == 0 && (!define || is_static) {
                continue;
            }
            if is_static {
                statics.push(member);
            } else {
                instance.push(member);
            }
        }
        // What refers to a class that is written through a temporary reads that.
        let alias = self.temporary(false);
        self.f.reserved.insert(alias);
        let references = if statics.is_empty() || target >= 9 { Vec::new() } else { self.resolver.class_references(self.f.original(n)) };
        let decorated = expression && self.kind(self.f.original(n)) == k::CLASS_DECLARATION;
        let reads_this = statics.iter().any(|&m| {
            let value = if self.kind(m) == k::CLASS_STATIC_BLOCK_DECLARATION { self.child(m, F::Body) } else { self.child(m, F::Initializer) };
            self.reads_lexically(value, k::THIS_KEYWORD) || self.has_async_arrow(value)
        });
        let separate = expression && !decorated;
        if separate || reads_this {
            for &reference in &references {
                self.class_aliases.insert(reference, alias);
            }
        }
        // With `static` blocks, a static field stays where it is.
        let blocks = target >= 9;
        let outer_facts = std::mem::replace(&mut self.static_facts, decorated || !instance.is_empty() || target < 9 && reads_this);
        // The other members first, as they are visited.
        let mut kept = Vec::new();
        for &member in &members {
            if has_blocks && self.kind(member) == k::CLASS_STATIC_BLOCK_DECLARATION {
                continue;
            }
            if !self.is_field(member) {
                kept.push(self.one(member));
            } else if blocks && statics.contains(&member) {
                let value = self.child(member, F::Initializer);
                let value = self.one(value);
                let this = self.f.token(k::THIS_KEYWORD);
                let statement = self.field_statement(this, member, value);
                let statements = self.f.list(vec![statement]);
                let body = self.f.make(k::BLOCK, &[(F::Statements, statements)]);
                let block = self.f.make(k::CLASS_STATIC_BLOCK_DECLARATION, &[(F::Body, body)]);
                self.f.range_of(block, member);
                self.f.add_emit_flags(block, ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
                kept.push(block);
            }
        }
        if blocks {
            statics.clear();
        }
        if !instance.is_empty() {
            let mut assignments = Vec::new();
            for &field in &instance {
                let value = self.child(field, F::Initializer);
                let original = self.f.original(field);
                if define && self.kind(original) == k::PARAMETER {
                    let statement = self.parameter_statement(field, original);
                    self.f.info(statement).starts_on_new_line = Some(true);
                    assignments.push(statement);
                    continue;
                }
                self.hoisted.push(Vec::new());
                let was = std::mem::replace(&mut self.has_this, true);
                let value = self.one(value);
                self.has_this = was;
                if !self.hoisted.pop().unwrap_or_default().is_empty() {
                    self.unsupported = true;
                }
                let this = self.f.token(k::THIS_KEYWORD);
                let statement = self.field_statement(this, field, value);
                self.f.info(statement).starts_on_new_line = Some(true);
                assignments.push(statement);
            }
            self.add_to_constructor(n, &mut kept, assignments);
        }
        let list = self.f.tree.list(n, F::Members).map_or((-1, -1), |l| (l.pos, l.end));
        let slot = self.f.list_at(kept, list.0, list.1);
        let mut changes = vec![(F::Members, slot)];
        let heritage = self.f.tree.slot(n, F::HeritageClauses);
        if heritage != 0 && heritage & LIST_BIT != 0 {
            let new = crate::factory::visit_list(self, heritage, |v, n| v.visit(n));
            if new != heritage {
                changes.push((F::HeritageClauses, new));
            }
        }
        let class = self.f.update(n, &changes);
        if statics.is_empty() {
            self.static_facts = outer_facts;
            return Visited::One(class);
        }
        // What the decorators made of a declaration keeps its static members after it.
        if decorated && self.after_decorated.is_none() {
            self.unsupported = true;
            self.static_facts = outer_facts;
            return Visited::One(class);
        }
        let value = |t: &Self, m: NodeId| if t.kind(m) == k::CLASS_STATIC_BLOCK_DECLARATION { t.child(m, F::Body) } else { t.child(m, F::Initializer) };
        if statics.iter().any(|&m| self.reads_lexically(value(self, m), k::SUPER_KEYWORD)) {
            self.unsupported = true;
        }
        let name = if class_name != 0 { self.f.tree.text(class_name).to_vec() } else { Vec::new() };
        if !separate && name.is_empty() {
            self.unsupported = true;
        }
        // The class is read through a temporary where `this` or an expression asks for one.
        // In a decorated class `this` means nothing outside it (`(void 0)`).
        let lost = reads_this && decorated;
        let temporary = (separate || reads_this && !lost).then(|| {
            if let Some(scope) = self.hoisted.last_mut() {
                scope.push(alias);
            }
            alias
        });
        let mut first = Vec::new();
        if let (false, Some(alias)) = (separate, temporary) {
            let value = self.f.identifier(&name);
            first.push(self.assign(alias, value));
        }
        let this = if lost {
            let nothing = self.void_zero();
            Some((self.f.parenthesize(nothing, Paren::LeftSideOfAccess), false))
        } else {
            temporary.map(|alias| (alias, true))
        };
        let outer = std::mem::replace(&mut self.this_alias, this);
        let moved: Vec<NodeId> = statics
            .iter()
            .map(|&member| {
                let receiver = match temporary {
                    Some(temporary) if separate => temporary,
                    _ => self.f.identifier(&name),
                };
                self.static_member(member, receiver)
            })
            .collect();
        self.this_alias = outer;
        self.static_facts = outer_facts;
        if !separate {
            let mut out: Vec<NodeId> = first.into_iter().map(|e| self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, e)])).collect();
            out.extend(moved);
            if decorated {
                if let Some(after) = &mut self.after_decorated {
                    after.extend(out);
                }
                return Visited::One(class);
            }
            out.insert(0, class);
            return Visited::Many(out);
        }
        self.f.add_emit_flags(class, ef::INDENTED);
        let mut expressions = vec![self.assign(alias, class)];
        if let Some(assigned) = assigned {
            if assigned.is_empty() {
                self.unsupported = true;
            }
            self.f.helper(SET_FUNCTION_NAME_PRIORITY, SET_FUNCTION_NAME);
            let callee = self.f.helper_name("__setFunctionName");
            let assigned = self.f.string(&assigned);
            expressions.push(self.call(callee, vec![alias, assigned]));
        }
        for statement in moved {
            let expression = self.child(statement, F::Expression);
            let range = self.f.info(statement).source_map_range;
            self.f.set_original(expression, statement);
            if range.is_some() {
                self.f.info(expression).source_map_range = range;
            }
            expressions.push(expression);
        }
        expressions.push(alias);
        let mut joined = 0;
        for expression in expressions {
            self.f.info(expression).starts_on_new_line = Some(true);
            joined = if joined == 0 { expression } else { self.binary(joined, k::COMMA_TOKEN, expression) };
        }
        Visited::One(joined)
    }

    fn add_to_constructor(&mut self, class: NodeId, members: &mut Vec<NodeId>, assignments: Vec<NodeId>) {
        let derived = self
            .f
            .tree
            .elements(class, F::HeritageClauses)
            .iter()
            .any(|&c| self.f.tree.node(c).aux as u16 == k::EXTENDS_KEYWORD);
        if let Some(at) = members.iter().position(|&m| self.kind(m) == k::CONSTRUCTOR && self.child(m, F::Body) != 0) {
            let constructor = members[at];
            let body = self.child(constructor, F::Body);
            let mut statements = self.elements(body, F::Statements);
            if self.options.use_define_for_class_fields && self.options.target < 9 {
                // The assignments of the parameter properties give way to their definitions.
                statements.retain(|&s| {
                    let original = self.f.original(s);
                    self.f.tree.kind(original) != k::PARAMETER
                });
            }
            let prologue = statements
                .iter()
                .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
                .count();
            let after_super = statements.iter().position(|&s| {
                self.kind(s) == k::EXPRESSION_STATEMENT && {
                    let e = self.skip_parentheses(self.child(s, F::Expression));
                    self.kind(e) == k::CALL_EXPRESSION && self.kind(self.child(e, F::Expression)) == k::SUPER_KEYWORD
                }
            });
            if derived && after_super.is_none() {
                self.unsupported = true;
            }
            let mut at_statement = after_super.map_or(prologue, |i| i + 1);
            // After the parameter properties.
            while at_statement < statements.len() {
                let original = self.f.original(statements[at_statement]);
                if self.kind(original) != k::PARAMETER {
                    break;
                }
                at_statement += 1;
            }
            statements.splice(at_statement..at_statement, assignments);
            let list = self.f.tree.list(body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
            let slot = self.f.list_at(statements, list.0, list.1);
            let new_body = self.f.update(body, &[(F::Statements, slot)]);
            self.f.tree.node_mut(new_body).bits |= bits::MULTI_LINE;
            members[at] = self.f.update(constructor, &[(F::Body, new_body)]);
            return;
        }
        let mut statements = Vec::new();
        if derived {
            let callee = self.f.token(k::SUPER_KEYWORD);
            let arguments = self.identifier("arguments");
            let spread = self.f.make(k::SPREAD_ELEMENT, &[(F::Expression, arguments)]);
            let call = self.call(callee, vec![spread]);
            statements.push(self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, call)]));
        }
        statements.extend(assignments);
        // The statements take the range of the class's members.
        let range = self.f.tree.list(class, F::Members).map_or((-1, -1), |l| (l.pos, l.end));
        let statements = self.f.list_at(statements, range.0, range.1);
        let body = self.f.make(k::BLOCK, &[(F::Statements, statements)]);
        self.f.tree.node_mut(body).bits |= bits::MULTI_LINE;
        let parameters = self.f.list(Vec::new());
        let constructor = self.f.make(k::CONSTRUCTOR, &[(F::Parameters, parameters), (F::Body, body)]);
        self.f.info(constructor).starts_on_new_line = Some(true);
        let at = (self.f.tree.node(class).pos, self.f.tree.node(class).end);
        self.f.info(constructor).source_map_range = Some(at);
        members.insert(0, constructor);
    }
}

const SET_FUNCTION_NAME_PRIORITY: u8 = u8::MAX;
const SET_FUNCTION_NAME: &str = r#"var __setFunctionName = (this && this.__setFunctionName) || function (f, name, prefix) {
    if (typeof name === "symbol") name = name.description ? "[".concat(name.description, "]") : "";
    return Object.defineProperty(f, "name", { configurable: true, value: prefix ? "".concat(prefix, " ", name) : name });
};"#;
const AWAITER: &str = r#"var __awaiter = (this && this.__awaiter) || function (thisArg, _arguments, P, generator) {
    function adopt(value) { return value instanceof P ? value : new P(function (resolve) { resolve(value); }); }
    return new (P || (P = Promise))(function (resolve, reject) {
        function fulfilled(value) { try { step(generator.next(value)); } catch (e) { reject(e); } }
        function rejected(value) { try { step(generator["throw"](value)); } catch (e) { reject(e); } }
        function step(result) { result.done ? resolve(result.value) : adopt(result.value).then(fulfilled, rejected); }
        step((generator = generator.apply(thisArg, _arguments || [])).next());
    });
};"#;
