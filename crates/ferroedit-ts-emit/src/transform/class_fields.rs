//! `transformClassFields`: fields, private names, `accessor`, `static` blocks, and `this` and
//! `super` in static members, for the targets and options that need them written another way.

use super::*;

/// `ClassFacts`
const DECORATED: u32 = 1;
const NEEDS_CONSTRUCTOR_REFERENCE: u32 = 2;
const NEEDS_SUPER_REFERENCE: u32 = 4;
const NEEDS_THIS_SUBSTITUTION: u32 = 8;
const HOISTS_INITIALIZERS: u32 = 16;

const SET_FUNCTION_NAME_PRIORITY: u8 = u8::MAX;
use super::super::helpers::{PROP_KEY, SET_FUNCTION_NAME};
const PRIVATE_GET: &str = r#"var __classPrivateFieldGet = (this && this.__classPrivateFieldGet) || function (receiver, state, kind, f) {
    if (kind === "a" && !f) throw new TypeError("Private accessor was defined without a getter");
    if (typeof state === "function" ? receiver !== state || !f : !state.has(receiver)) throw new TypeError("Cannot read private member from an object whose class did not declare it");
    return kind === "m" ? f : kind === "a" ? f.call(receiver) : f ? f.value : state.get(receiver);
};"#;
const PRIVATE_SET: &str = r#"var __classPrivateFieldSet = (this && this.__classPrivateFieldSet) || function (receiver, state, value, kind, f) {
    if (kind === "m") throw new TypeError("Private method is not writable");
    if (kind === "a" && !f) throw new TypeError("Private accessor was defined without a setter");
    if (typeof state === "function" ? receiver !== state || !f : !state.has(receiver)) throw new TypeError("Cannot write private member to an object whose class did not declare it");
    return (kind === "a" ? f.call(receiver, value) : f ? f.value = value : state.set(receiver, value)), value;
};"#;
const PRIVATE_IN: &str = r#"var __classPrivateFieldIn = (this && this.__classPrivateFieldIn) || function(state, receiver) {
    if (receiver === null || (typeof receiver !== "object" && typeof receiver !== "function")) throw new TypeError("Cannot use 'in' operator on non-object");
    return typeof state === "function" ? receiver === state : state.has(receiver);
};"#;

/// What stands where `this` is written.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum This {
    /// The class's constructor, mapped to the `this` it replaces or not.
    Class(NodeId, bool),
    /// `(void 0)`, in a decorated class.
    Nothing,
}

#[derive(Clone, Copy)]
enum Private {
    Field { brand: NodeId, variable: Option<NodeId> },
    Method { brand: NodeId, function: NodeId },
    Accessor { brand: NodeId, getter: Option<NodeId>, setter: Option<NodeId>, is_static: bool },
}

#[derive(Default)]
struct PrivateEnv {
    class_name: Option<String>,
    weak_set: NodeId,
    names: HashMap<Vec<u16>, (Private, bool)>,
    /// The temporaries given to `accessor` members whose names are not identifiers.
    storage_temporaries: u32,
    /// The names of the storage of the `accessor` members here, by member.
    storage: HashMap<NodeId, NodeId>,
}

/// `ClassLexicalEnvironment`
#[derive(Default)]
struct Environment {
    facts: u32,
    constructor: NodeId,
    super_reference: NodeId,
    /// The `_classThis` that decorators made the class read itself by, or 0.
    class_this: NodeId,
    /// Whether the private `static` members are transformed whatever the target.
    private_statics: bool,
    private: PrivateEnv,
    /// Whether this is a class expression in a loop, whose private names each turn declares.
    in_loop: bool,
}

/// The state of `transformClassFields`.
#[derive(Default)]
pub(super) struct Classes {
    environments: Vec<Environment>,
    pending: Option<Vec<NodeId>>,
    statements: Option<Vec<NodeId>>,
    /// The class whose members are being visited.
    container: NodeId,
    /// The class element or function being visited, or 0.
    element: NodeId,
    this: Option<This>,
    /// The nodes made to stand for `this`, which stay as cheap to read again as it is.
    substituted: HashSet<NodeId>,
    /// The names that refer to a class that is read through another name.
    pub(super) aliases: HashMap<NodeId, NodeId>,
    /// The anonymous class expressions that are given a name, with what names them.
    named: HashMap<NodeId, NodeId>,
    /// What each loop body being visited declares with `let`.
    loops: Vec<Vec<NodeId>>,
    /// The names made for the storage of `accessor` members.
    storage_names: HashSet<Vec<u16>>,
    /// The temporaries of computed property names.
    computed: HashMap<NodeId, NodeId>,
    /// `async` arrows where `this` is read as something else.
    pub(super) lexical_this: HashMap<NodeId, NodeId>,
}

fn is_assignment_operator(kind: u16) -> bool {
    (k::EQUALS_TOKEN..=k::CARET_EQUALS_TOKEN).contains(&kind)
}

pub(in crate::transform) fn non_assignment_operator(kind: u16) -> u16 {
    match kind {
        k::PLUS_EQUALS_TOKEN => k::PLUS_TOKEN,
        k::MINUS_EQUALS_TOKEN => k::MINUS_TOKEN,
        k::ASTERISK_EQUALS_TOKEN => k::ASTERISK_TOKEN,
        k::ASTERISK_ASTERISK_EQUALS_TOKEN => k::ASTERISK_ASTERISK_TOKEN,
        k::SLASH_EQUALS_TOKEN => k::SLASH_TOKEN,
        k::PERCENT_EQUALS_TOKEN => k::PERCENT_TOKEN,
        k::LESS_THAN_LESS_THAN_EQUALS_TOKEN => k::LESS_THAN_LESS_THAN_TOKEN,
        k::GREATER_THAN_GREATER_THAN_EQUALS_TOKEN => k::GREATER_THAN_GREATER_THAN_TOKEN,
        k::GREATER_THAN_GREATER_THAN_GREATER_THAN_EQUALS_TOKEN => k::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN,
        k::AMPERSAND_EQUALS_TOKEN => k::AMPERSAND_TOKEN,
        k::BAR_EQUALS_TOKEN => k::BAR_TOKEN,
        k::CARET_EQUALS_TOKEN => k::CARET_TOKEN,
        k::BAR_BAR_EQUALS_TOKEN => k::BAR_BAR_TOKEN,
        k::AMPERSAND_AMPERSAND_EQUALS_TOKEN => k::AMPERSAND_AMPERSAND_TOKEN,
        _ => k::QUESTION_QUESTION_TOKEN,
    }
}

impl Down<'_> {
    // ---- small things ------------------------------------------------------------------------

    fn private_and_blocks(&self) -> bool {
        self.options.target < 9
    }

    /// `shouldTransformClassElementToWeakMap`
    fn transforms_element(&self, member: NodeId) -> bool {
        self.private_and_blocks()
            || self.has_modifier(member, k::STATIC_KEYWORD) && self.classes.environments.last().is_some_and(|e| e.private_statics)
    }

    fn transforms_initializers(&self) -> bool {
        !self.options.use_define_for_class_fields || self.options.target < 9
    }

    fn environment(&mut self) -> &mut Environment {
        if self.classes.environments.is_empty() {
            self.classes.environments.push(Environment::default());
        }
        self.classes.environments.last_mut().expect("just pushed")
    }

    fn facts(&self) -> u32 {
        self.classes.environments.last().map_or(0, |e| e.facts)
    }

    /// Whether `accessor` members are written as a getter and a setter in this class.
    fn transforms_accessors(&self) -> bool {
        self.options.target < 99 || !self.options.use_define_for_class_fields && self.facts() & HOISTS_INITIALIZERS != 0
    }

    fn declared_temporary(&mut self, reserved: bool) -> NodeId {
        let name = self.temporary(true);
        if reserved {
            self.f.reserved.insert(name);
        }
        name
    }

    fn property_access(&mut self, expression: NodeId, name: NodeId) -> NodeId {
        self.f.make(k::PROPERTY_ACCESS_EXPRESSION, &[(F::Expression, expression), (F::Name, name)])
    }

    fn statement(&mut self, expression: NodeId) -> NodeId {
        self.f.make(k::EXPRESSION_STATEMENT, &[(F::Expression, expression)])
    }

    fn comma(&mut self, left: NodeId, right: NodeId) -> NodeId {
        self.binary(left, k::COMMA_TOKEN, right)
    }

    /// `inlineExpressions`
    fn inline_expressions(&mut self, expressions: Vec<NodeId>) -> NodeId {
        let mut joined = 0;
        for expression in expressions {
            joined = if joined == 0 { expression } else { self.comma(joined, expression) };
        }
        joined
    }

    fn new_of(&mut self, name: &str) -> NodeId {
        let callee = self.identifier(name);
        let arguments = self.f.list(Vec::new());
        self.f.make(k::NEW_EXPRESSION, &[(F::Expression, callee), (F::Arguments, arguments)])
    }

    fn block(&mut self, statements: Vec<NodeId>) -> NodeId {
        let statements = self.f.list(statements);
        self.f.make(k::BLOCK, &[(F::Statements, statements)])
    }

    fn helper_call(&mut self, name: &str, text: &'static str, arguments: Vec<NodeId>) -> NodeId {
        self.f.helper(u8::MAX, text);
        let callee = self.f.helper_name(name);
        self.call(callee, arguments)
    }

    fn string(&mut self, text: &str) -> NodeId {
        self.f.string(&units(text))
    }

    fn skip_partially_emitted(&self, mut n: NodeId) -> NodeId {
        while self.kind(n) == k::PARTIALLY_EMITTED_EXPRESSION {
            n = self.child(n, F::Expression);
        }
        n
    }

    fn skip_outer(&self, mut n: NodeId) -> NodeId {
        while matches!(self.kind(n), k::PARENTHESIZED_EXPRESSION | k::PARTIALLY_EMITTED_EXPRESSION) {
            n = self.child(n, F::Expression);
        }
        n
    }

    fn is_simple_copiable(&self, n: NodeId) -> bool {
        self.classes.substituted.contains(&n) || self.is_copiable(n)
    }

    /// `isSimpleInlineableExpression`: copiable, and not an identifier.
    fn is_simple_inlineable(&self, n: NodeId) -> bool {
        self.is_simple_copiable(n) && self.kind(n) != k::IDENTIFIER
    }

    fn is_temporary_assignment(&self, mut n: NodeId) -> Option<NodeId> {
        loop {
            n = self.skip_outer(n);
            if self.kind(n) != k::BINARY_EXPRESSION {
                return None;
            }
            match self.kind(self.child(n, F::OperatorToken)) {
                k::COMMA_TOKEN => n = self.child(n, F::Right),
                k::EQUALS_TOKEN if self.f.is_temporary(self.child(n, F::Left)) => return Some(n),
                _ => return None,
            }
        }
    }

    fn is_private_access(&self, n: NodeId) -> bool {
        self.kind(n) == k::PROPERTY_ACCESS_EXPRESSION && self.kind(self.child(n, F::Name)) == k::PRIVATE_IDENTIFIER
    }

    fn is_super_member(&self, n: NodeId) -> bool {
        matches!(self.kind(n), k::PROPERTY_ACCESS_EXPRESSION | k::ELEMENT_ACCESS_EXPRESSION)
            && self.kind(self.child(n, F::Expression)) == k::SUPER_KEYWORD
    }

    /// `accessPrivateIdentifier`
    fn private_name(&self, name: NodeId) -> Option<(Private, bool)> {
        let text = self.f.tree.text(name);
        self.classes.environments.iter().rev().find_map(|e| e.private.names.get(text).copied())
    }

    fn is_auto_accessor(&self, member: NodeId) -> bool {
        self.kind(member) == k::PROPERTY_DECLARATION && self.has_modifier(member, k::ACCESSOR_KEYWORD)
    }

    fn is_private_member(&self, member: NodeId) -> bool {
        let name = self.child(member, F::Name);
        name != 0 && self.kind(name) == k::PRIVATE_IDENTIFIER
    }

    /// Whether `this`, or `super`, of where `n` stands is read in it (`ContainsLexicalThis`).
    fn contains_lexical(&self, n: NodeId, this: bool) -> bool {
        let kind = self.kind(n);
        if kind == if this { k::THIS_KEYWORD } else { k::SUPER_KEYWORD } {
            return true;
        }
        // A call of a `super` method passes `this` on.
        if this && kind == k::CALL_EXPRESSION && self.is_super_member(self.child(n, F::Expression)) {
            return true;
        }
        if this && kind == k::ARROW_FUNCTION && self.has_modifier(n, k::ASYNC_KEYWORD) {
            return true;
        }
        if kind != k::ARROW_FUNCTION && u::is_function_like_kind(kind) {
            let name = self.child(n, F::Name);
            return name != 0 && self.kind(name) == k::COMPUTED_PROPERTY_NAME && self.contains_lexical(name, this);
        }
        self.f.tree.for_each_child(n, &mut |c| self.contains_lexical(c, this))
    }

    // ---- the visitor -------------------------------------------------------------------------

    /// A function, which has its own `this` unless it is an arrow.
    pub(super) fn class_function(&mut self, n: NodeId) -> NodeId {
        let kind = self.kind(n);
        if kind == k::ARROW_FUNCTION {
            if self.has_modifier(n, k::ASYNC_KEYWORD) {
                if let Some(This::Class(alias, _)) = self.classes.this {
                    let new = self.function(n);
                    self.classes.lexical_this.insert(new, alias);
                    return new;
                }
            }
            return self.function(n);
        }
        // A function made from a `static` member, as decorators make for an `accessor`, reads
        // `this` as the member does.
        let original = self.f.original(n);
        if kind == k::FUNCTION_EXPRESSION && self.kind(original) == k::PROPERTY_DECLARATION && self.has_modifier(original, k::STATIC_KEYWORD) {
            return self.function(n);
        }
        let element = self.classes.element;
        self.classes.element = if matches!(kind, k::METHOD_DECLARATION | k::CONSTRUCTOR | k::GET_ACCESSOR | k::SET_ACCESSOR) { n } else { 0 };
        let this = self.classes.this.take();
        let new = self.function(n);
        self.classes.this = this;
        self.classes.element = element;
        new
    }

    pub(super) fn class_visit(&mut self, n: NodeId) -> Visited {
        if matches!(self.kind(n), k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT | k::WHILE_STATEMENT | k::DO_STATEMENT) {
            return self.class_loop(n);
        }
        self.class_visit_node(n)
    }

    /// A loop, whose body declares what each of its turns needs anew.
    fn class_loop(&mut self, n: NodeId) -> Visited {
        self.classes.loops.push(Vec::new());
        let visited = self.class_visit_node(n);
        let names = self.classes.loops.pop().unwrap_or_default();
        let Visited::One(new) = visited else { return visited };
        if names.is_empty() {
            return Visited::One(new);
        }
        let declarations = names.into_iter().map(|name| self.f.make(k::VARIABLE_DECLARATION, &[(F::Name, name)])).collect();
        let declarations = self.f.list(declarations);
        let list = self.f.make(k::VARIABLE_DECLARATION_LIST, &[(F::Declarations, declarations)]);
        self.f.tree.node_mut(list).flags |= flags::LET;
        let statement = self.f.make(k::VARIABLE_STATEMENT, &[(F::DeclarationList, list)]);
        let body = self.child(new, F::Statement);
        let body = if self.kind(body) == k::BLOCK {
            let mut statements = vec![statement];
            statements.extend(self.elements(body, F::Statements));
            // A list of its own, with no place in the source.
            let slot = self.f.list(statements);
            self.f.update(body, &[(F::Statements, slot)])
        } else {
            let block = self.block(vec![statement, body]);
            self.f.tree.node_mut(block).bits |= bits::MULTI_LINE;
            block
        };
        Visited::One(self.f.update(new, &[(F::Statement, body)]))
    }

    /// `getEnclosingIterationStatement`: whether a parsed node is in a loop of its function.
    fn in_iteration(&self, n: NodeId) -> bool {
        let mut current = self.f.tree.node(n).parent;
        while current != 0 {
            let kind = self.kind(current);
            if matches!(kind, k::FOR_STATEMENT | k::FOR_IN_STATEMENT | k::FOR_OF_STATEMENT | k::WHILE_STATEMENT | k::DO_STATEMENT) {
                return true;
            }
            if u::is_function_like_kind(kind) || matches!(kind, k::MODULE_DECLARATION | k::SOURCE_FILE) {
                return false;
            }
            current = self.f.tree.node(current).parent;
        }
        false
    }

    /// A field with a computed name in a class expression in a loop
    /// (`BlockScopedBindingInLoop`).
    fn computed_in_loop(&self, member: NodeId) -> bool {
        let name = self.child(member, F::Name);
        if self.kind(member) != k::PROPERTY_DECLARATION
            || self.has_modifier(member, k::STATIC_KEYWORD)
            || name == 0
            || self.kind(name) != k::COMPUTED_PROPERTY_NAME
        {
            return false;
        }
        let class = self.f.tree.node(self.f.original(member)).parent;
        class != 0 && self.kind(class) == k::CLASS_EXPRESSION && self.in_iteration(class)
    }

    /// Declares a name for the function, or for each turn of the loop around.
    fn declare_in(&mut self, name: NodeId, per_turn: bool) {
        match self.classes.loops.last_mut() {
            Some(names) if per_turn => names.push(name),
            _ => self.declare(name),
        }
    }

    /// The temporary that a class expression's constructor is read through.
    fn class_temporary(&mut self, class: NodeId) -> NodeId {
        let name = self.f.temporary();
        self.f.reserved.insert(name);
        let original = self.f.original(class);
        let per_turn = self.f.tree.elements(original, F::Members).iter().any(|&m| self.computed_in_loop(m));
        self.declare_in(name, per_turn);
        name
    }

    fn class_visit_node(&mut self, n: NodeId) -> Visited {
        match self.kind(n) {
            k::CLASS_DECLARATION => self.class_declaration(n),
            k::CLASS_EXPRESSION => Visited::One(self.class_expression(n)),
            k::PROPERTY_ASSIGNMENT
            | k::SHORTHAND_PROPERTY_ASSIGNMENT
            | k::VARIABLE_DECLARATION
            | k::PARAMETER
            | k::BINDING_ELEMENT
            | k::EXPORT_ASSIGNMENT => {
                let n = self.named_evaluation(n);
                Visited::One(visit_each_child(self, n))
            }
            k::VARIABLE_STATEMENT => {
                let outer = self.classes.statements.replace(Vec::new());
                let new = visit_each_child(self, n);
                let after = std::mem::replace(&mut self.classes.statements, outer).unwrap_or_default();
                if after.is_empty() {
                    Visited::One(new)
                } else {
                    let mut out = vec![new];
                    out.extend(after);
                    Visited::Many(out)
                }
            }
            k::PROPERTY_ACCESS_EXPRESSION => Visited::One(self.class_property_access(n)),
            k::ELEMENT_ACCESS_EXPRESSION => Visited::One(self.class_element_access(n)),
            k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION => Visited::One(self.class_unary(n, false)),
            k::BINARY_EXPRESSION => Visited::One(self.class_binary(n, false)),
            k::CALL_EXPRESSION => Visited::One(self.class_call(n)),
            k::TAGGED_TEMPLATE_EXPRESSION => Visited::One(self.class_tagged(n)),
            k::EXPRESSION_STATEMENT => {
                let expression = self.child(n, F::Expression);
                let new = self.discarded(expression);
                Visited::One(self.f.update(n, &[(F::Expression, new)]))
            }
            k::FOR_STATEMENT => {
                let mut changes = Vec::new();
                for (field, discards) in [(F::Initializer, true), (F::Condition, false), (F::Incrementor, true), (F::Statement, false)] {
                    let value = self.child(n, field);
                    if value == 0 {
                        continue;
                    }
                    let new = if discards && self.kind(value) != k::VARIABLE_DECLARATION_LIST { self.discarded(value) } else { self.one(value) };
                    changes.push((field, new));
                }
                Visited::One(self.f.update(n, &changes))
            }
            k::THIS_KEYWORD => Visited::One(self.class_this(n)),
            // `#x` where an expression stands, that no class took, is left out.
            k::PRIVATE_IDENTIFIER if self.options.target < 9 && self.is_stray_private_name(n) => {
                let empty = self.f.identifier(&[]);
                self.f.set_original(empty, n);
                Visited::One(empty)
            }
            _ => Visited::One(visit_each_child(self, n)),
        }
    }

    fn is_stray_private_name(&self, n: NodeId) -> bool {
        let parent = self.f.tree.node(n).parent;
        parent != 0 && matches!(self.kind(parent), k::BINARY_EXPRESSION | k::CALL_EXPRESSION | k::NEW_EXPRESSION)
    }

    fn discarded(&mut self, n: NodeId) -> NodeId {
        match self.kind(n) {
            k::PREFIX_UNARY_EXPRESSION | k::POSTFIX_UNARY_EXPRESSION => self.class_unary(n, true),
            k::BINARY_EXPRESSION => self.class_binary(n, true),
            k::PARENTHESIZED_EXPRESSION => {
                let expression = self.child(n, F::Expression);
                let new = self.discarded(expression);
                self.f.update(n, &[(F::Expression, new)])
            }
            _ => self.one(n),
        }
    }

    fn class_this(&mut self, n: NodeId) -> NodeId {
        match self.classes.this {
            None => n,
            Some(This::Class(alias, mapped)) => {
                let new = if mapped {
                    self.read_as(alias, n)
                } else {
                    alias
                };
                self.classes.substituted.insert(new);
                new
            }
            Some(This::Nothing) => {
                let nothing = self.void_zero();
                let new = self.f.parenthesize(nothing, Paren::LeftSideOfAccess);
                self.classes.substituted.insert(new);
                new
            }
        }
    }

    /// The temporary `alias` where `written` is, and mapped to it.
    fn read_as(&mut self, alias: NodeId, written: NodeId) -> NodeId {
        let node = self.f.make(k::PARTIALLY_EMITTED_EXPRESSION, &[(F::Expression, alias)]);
        self.f.range_of(node, written);
        node
    }

    // ---- names given to class expressions ----------------------------------------------------

    /// Whether `value` is an anonymous class expression that needs a name set on it.
    fn needs_assigned_name(&self, value: NodeId) -> bool {
        self.kind(value) == k::CLASS_EXPRESSION
            && self.child(value, F::Name) == 0
            && !self.classes.named.contains_key(&value)
            && self.private_and_blocks()
            && !self.f.tree.elements(value, F::Members).iter().any(|&m| self.is_named_evaluation_block(m))
            && self.f.tree.elements(value, F::Members).iter().any(|&m| {
                self.kind(m) == k::CLASS_STATIC_BLOCK_DECLARATION
                    || self.kind(m) == k::PROPERTY_DECLARATION
                        && self.has_modifier(m, k::STATIC_KEYWORD)
                        && (self.is_private_member(m) || self.transforms_initializers() && self.child(m, F::Initializer) != 0)
            })
    }

    /// `transformNamedEvaluation`: remembers the name an anonymous class takes from where it is
    /// written, and caches a computed one.
    fn named_evaluation(&mut self, n: NodeId) -> NodeId {
        let (name, field) = match self.kind(n) {
            k::PROPERTY_ASSIGNMENT | k::VARIABLE_DECLARATION | k::PROPERTY_DECLARATION => (self.child(n, F::Name), F::Initializer),
            k::PARAMETER | k::BINDING_ELEMENT => {
                if self.child(n, F::DotDotDotToken) != 0 {
                    return n;
                }
                (self.child(n, F::Name), F::Initializer)
            }
            k::SHORTHAND_PROPERTY_ASSIGNMENT => (self.child(n, F::Name), F::ObjectAssignmentInitializer),
            k::BINARY_EXPRESSION => (self.child(n, F::Left), F::Right),
            k::EXPORT_ASSIGNMENT => (0, F::Expression),
            _ => return n,
        };
        let value = self.child(n, field);
        if value == 0 {
            return n;
        }
        let value = self.skip_outer(value);
        if !self.needs_assigned_name(value) {
            return n;
        }
        let mut updated = n;
        let assigned = match self.kind(n) {
            k::EXPORT_ASSIGNMENT => {
                let exports = self.f.tree.node(n).bits & ferroedit_ts_syntax::ast::bits::EXPORT_EQUALS != 0;
                if exports {
                    return n;
                }
                self.string("default")
            }
            k::PROPERTY_ASSIGNMENT | k::PROPERTY_DECLARATION => {
                let text_of = |t: &Self, node: NodeId| t.f.id_text(node);
                match self.kind(name) {
                    k::IDENTIFIER | k::PRIVATE_IDENTIFIER => {
                        if self.kind(n) == k::PROPERTY_ASSIGNMENT && text_of(self, name) == units("__proto__") {
                            return n;
                        }
                        let text = text_of(self, name);
                        self.f.string(&text)
                    }
                    k::STRING_LITERAL | k::NUMERIC_LITERAL => {
                        let text = text_of(self, name);
                        if self.kind(n) == k::PROPERTY_ASSIGNMENT && self.kind(name) == k::STRING_LITERAL && text == units("__proto__") {
                            return n;
                        }
                        self.f.string(&text)
                    }
                    _ => {
                        let expression = self.child(name, F::Expression);
                        if matches!(self.kind(expression), k::STRING_LITERAL | k::NUMERIC_LITERAL | k::NO_SUBSTITUTION_TEMPLATE_LITERAL) {
                            let text = self.f.tree.text(expression).to_vec();
                            self.f.string(&text)
                        } else {
                            let cache = self.declared_temporary(true);
                            let key = self.helper_call("__propKey", PROP_KEY, vec![expression]);
                            let assignment = self.assign(cache, key);
                            let new_name = self.f.update(name, &[(F::Expression, assignment)]);
                            updated = self.f.update(n, &[(F::Name, new_name)]);
                            cache
                        }
                    }
                }
            }
            _ => {
                if self.kind(name) != k::IDENTIFIER {
                    return n;
                }
                // An anonymous default class keeps the name it was exported by.
                let original = self.f.original(value);
                let anonymous_default = self.kind(original) == k::CLASS_DECLARATION
                    && self.child(original, F::Name) == 0
                    && self.has_modifier(original, k::DEFAULT_KEYWORD);
                let text = if anonymous_default { units("default") } else { self.f.id_text(name) };
                self.f.string(&text)
            }
        };
        self.f.helper(SET_FUNCTION_NAME_PRIORITY, SET_FUNCTION_NAME);
        self.classes.named.insert(value, assigned);
        updated
    }

    // ---- private names -----------------------------------------------------------------------

    fn private_get(&mut self, info: Private, receiver: NodeId) -> NodeId {
        self.without_comments_before(receiver);
        let arguments = match info {
            Private::Field { brand, variable } => {
                let kind = self.string("f");
                let mut a = vec![receiver, brand, kind];
                a.extend(variable);
                a
            }
            Private::Method { brand, function } => vec![receiver, brand, self.string("m"), function],
            Private::Accessor { brand, getter, .. } => {
                let kind = self.string("a");
                let mut a = vec![receiver, brand, kind];
                a.extend(getter);
                a
            }
        };
        self.helper_call("__classPrivateFieldGet", PRIVATE_GET, arguments)
    }

    fn private_set(&mut self, info: Private, receiver: NodeId, value: NodeId) -> NodeId {
        self.without_comments_before(receiver);
        let arguments = match info {
            Private::Field { brand, variable } => {
                let kind = self.string("f");
                let mut a = vec![receiver, brand, value, kind];
                a.extend(variable);
                a
            }
            Private::Method { brand, .. } => vec![receiver, brand, value, self.string("m")],
            Private::Accessor { brand, setter, .. } => {
                let kind = self.string("a");
                let mut a = vec![receiver, brand, value, kind];
                a.extend(setter);
                a
            }
        };
        self.helper_call("__classPrivateFieldSet", PRIVATE_SET, arguments)
    }

    /// `setCommentRange(receiver, moveRangePos(receiver, -1))`
    fn without_comments_before(&mut self, receiver: NodeId) {
        let end = self.f.tree.node(receiver).end;
        if end != crate::node::SYNTHESIZED {
            self.f.info(receiver).comment_range = Some((crate::node::SYNTHESIZED, end));
        }
    }

    /// `createCopiableReceiverExpr`: what reads the receiver again, and what sets that up.
    fn copiable_receiver(&mut self, receiver: NodeId) -> (NodeId, Option<NodeId>) {
        let clone = if self.f.tree.node(receiver).pos == crate::node::SYNTHESIZED || self.classes.substituted.contains(&receiver) {
            receiver
        } else {
            self.f.clone_node(receiver)
        };
        if self.is_simple_inlineable(receiver) {
            return (clone, None);
        }
        let read = self.declared_temporary(false);
        let initialize = self.assign(read, clone);
        (read, Some(initialize))
    }

    /// `createPrivateIdentifierAssignment` of a receiver and a value already visited.
    fn private_assignment(&mut self, info: Private, receiver: NodeId, value: NodeId, operator: u16) -> NodeId {
        let mut receiver = receiver;
        let mut value = value;
        if operator != k::EQUALS_TOKEN {
            let (read, initialize) = self.copiable_receiver(receiver);
            receiver = initialize.unwrap_or(read);
            let current = self.private_get(info, read);
            value = self.binary(current, non_assignment_operator(operator), value);
        }
        self.private_set(info, receiver, value)
    }

    /// `createCallBinding` of a property access: the `this` of the call, and what is called.
    fn call_binding(&mut self, callee: NodeId) -> (NodeId, NodeId) {
        let object = self.child(callee, F::Expression);
        let mut inner = object;
        while self.kind(inner) == k::PARENTHESIZED_EXPRESSION {
            inner = self.child(inner, F::Expression);
        }
        let capture = match self.kind(inner) {
            k::IDENTIFIER | k::THIS_KEYWORD | k::NUMERIC_LITERAL | k::BIG_INT_LITERAL | k::STRING_LITERAL => false,
            k::ARRAY_LITERAL_EXPRESSION => !self.f.tree.elements(inner, F::Elements).is_empty(),
            k::OBJECT_LITERAL_EXPRESSION => !self.f.tree.elements(inner, F::Properties).is_empty(),
            _ => true,
        };
        if !capture {
            return (object, callee);
        }
        let this = self.declared_temporary(false);
        let assignment = self.assign(this, object);
        self.f.range_of(assignment, object);
        let name = self.child(callee, F::Name);
        let target = self.property_access(assignment, name);
        self.f.range_of(target, callee);
        (this, target)
    }

    fn class_call(&mut self, n: NodeId) -> NodeId {
        let callee = self.child(n, F::Expression);
        if self.is_private_access(callee) && self.private_name(self.child(callee, F::Name)).is_some() {
            let (this, target) = self.call_binding(callee);
            let target = self.one(target);
            let this = self.one(this);
            let mut arguments = vec![this];
            for argument in self.elements(n, F::Arguments) {
                arguments.push(self.one(argument));
            }
            let call = self.identifier("call");
            let access = self.property_access(target, call);
            let question = self.child(n, F::QuestionDotToken);
            let access = if question != 0 {
                let new = self.f.update(access, &[(F::QuestionDotToken, question)]);
                self.f.tree.node_mut(new).flags |= flags::OPTIONAL_CHAIN;
                new
            } else {
                access
            };
            let list = self.f.tree.list(n, F::Arguments).map_or((-1, -1), |l| (l.pos, l.end));
            let arguments = self.f.list_at(arguments, list.0, list.1);
            return self.f.update(n, &[(F::Expression, access), (F::Arguments, arguments), (F::QuestionDotToken, 0), (F::TypeArguments, 0)]);
        }
        if self.is_super_member(callee) && self.in_static_element() {
            let constructor = self.classes.environments.last().map_or(0, |e| if e.class_this != 0 { e.class_this } else { e.constructor });
            if constructor != 0 {
                let function = self.one(callee);
                let mut arguments = vec![constructor];
                for argument in self.elements(n, F::Arguments) {
                    arguments.push(self.one(argument));
                }
                let call = self.identifier("call");
                let access = self.property_access(function, call);
                let invocation = self.call(access, arguments);
                self.f.set_original(invocation, n);
                self.f.range_of(invocation, n);
                return invocation;
            }
        }
        // Before ES2015 `super` is written later, and the `this` it is called with then is the class.
        if self.options.target < 2 && self.is_super_member(callee) && self.is_static_initializer() {
            let constructor = self.classes.environments.last().map_or(0, |e| if e.class_this != 0 { e.class_this } else { e.constructor });
            let new = visit_each_child(self, n);
            if constructor != 0 {
                self.f.static_this.insert(new, constructor);
            }
            return new;
        }
        visit_each_child(self, n)
    }

    fn class_tagged(&mut self, n: NodeId) -> NodeId {
        let tag = self.child(n, F::Tag);
        if self.is_private_access(tag) && self.private_name(self.child(tag, F::Name)).is_some() {
            let (this, target) = self.call_binding(tag);
            let target = self.one(target);
            let this = self.one(this);
            let bind = self.identifier("bind");
            let access = self.property_access(target, bind);
            let bound = self.call(access, vec![this]);
            let template = self.child(n, F::Template);
            let template = self.one(template);
            return self.f.update(n, &[(F::Tag, bound), (F::Template, template), (F::TypeArguments, 0)]);
        }
        if self.is_super_member(tag) && self.in_static_element() {
            let constructor = self.classes.environments.last().map_or(0, |e| if e.class_this != 0 { e.class_this } else { e.constructor });
            if constructor != 0 {
                let function = self.one(tag);
                let bind = self.identifier("bind");
                let access = self.property_access(function, bind);
                let invocation = self.call(access, vec![constructor]);
                self.f.set_original(invocation, n);
                self.f.range_of(invocation, n);
                let template = self.child(n, F::Template);
                let template = self.one(template);
                return self.f.update(n, &[(F::Tag, invocation), (F::Template, template), (F::TypeArguments, 0)]);
            }
        }
        visit_each_child(self, n)
    }

    /// Whether the visit is in a static field's value or a `static` block, where `super` is
    /// read through the class.
    fn in_static_element(&self) -> bool {
        self.options.target >= 2 && self.is_static_initializer()
    }

    fn is_static_initializer(&self) -> bool {
        let element = self.classes.element;
        self.private_and_blocks()
            && element != 0
            && !self.classes.environments.is_empty()
            && (self.kind(element) == k::CLASS_STATIC_BLOCK_DECLARATION
                || self.kind(element) == k::PROPERTY_DECLARATION && self.has_modifier(element, k::STATIC_KEYWORD))
    }

    /// `(void 0).x`, `super` in a decorated class.
    fn invalid_super(&mut self, n: NodeId) -> NodeId {
        let nothing = self.void_zero();
        if self.kind(n) == k::PROPERTY_ACCESS_EXPRESSION {
            self.f.update(n, &[(F::Expression, nothing)])
        } else {
            let argument = self.child(n, F::ArgumentExpression);
            let argument = self.one(argument);
            self.f.update(n, &[(F::Expression, nothing), (F::ArgumentExpression, argument)])
        }
    }

    fn reflect(&mut self, method: &str, arguments: Vec<NodeId>, original: NodeId) -> NodeId {
        let call = self.method_call("Reflect", method, arguments);
        self.f.set_original(call, original);
        self.f.range_of(call, original);
        call
    }

    fn super_environment(&self) -> (u32, NodeId, NodeId) {
        self.classes.environments.last().map_or((0, 0, 0), |e| (e.facts, e.constructor, e.super_reference))
    }

    fn class_property_access(&mut self, n: NodeId) -> NodeId {
        let name = self.child(n, F::Name);
        if self.kind(name) == k::PRIVATE_IDENTIFIER {
            if let Some((info, _)) = self.private_name(name) {
                let receiver = self.child(n, F::Expression);
                let receiver = self.one(receiver);
                let access = self.private_get(info, receiver);
                self.f.set_original(access, n);
                self.f.range_of(access, n);
                return access;
            }
            // A name that no class has declared is left out (`visitPrivateIdentifier`).
            if self.options.target < 9 {
                let receiver = self.child(n, F::Expression);
                let receiver = self.one(receiver);
                let empty = self.f.identifier(&[]);
                self.f.set_original(empty, name);
                return self.f.update(n, &[(F::Expression, receiver), (F::Name, empty)]);
            }
        }
        if self.is_super_member(n) && self.kind(name) == k::IDENTIFIER && self.in_static_element() {
            let (facts, constructor, superclass) = self.super_environment();
            if facts & DECORATED != 0 {
                return self.invalid_super(n);
            }
            if constructor != 0 && superclass != 0 {
                let text = self.f.tree.text(name).to_vec();
                let key = self.f.string(&text);
                let expression = self.child(n, F::Expression);
                return self.reflect("get", vec![superclass, key, constructor], expression);
            }
        }
        visit_each_child(self, n)
    }

    fn class_element_access(&mut self, n: NodeId) -> NodeId {
        if self.is_super_member(n) && self.in_static_element() {
            let (facts, constructor, superclass) = self.super_environment();
            if facts & DECORATED != 0 {
                return self.invalid_super(n);
            }
            if constructor != 0 && superclass != 0 {
                let argument = self.child(n, F::ArgumentExpression);
                let key = self.one(argument);
                let expression = self.child(n, F::Expression);
                return self.reflect("get", vec![superclass, key, constructor], expression);
            }
        }
        visit_each_child(self, n)
    }

    /// `expandPreOrPostfixIncrementOrDecrementExpression`
    fn expand_increment(&mut self, node: NodeId, expression: NodeId, result: Option<NodeId>) -> NodeId {
        let operator = self.f.tree.node(node).aux as u16;
        let temporary = self.declared_temporary(false);
        let operand = self.child(node, F::Operand);
        let mut expression = self.assign(temporary, expression);
        self.f.range_of(expression, operand);
        let kind = self.kind(node);
        let mut operation = self.f.make(kind, &[(F::Operand, temporary)]);
        self.f.tree.node_mut(operation).aux = operator as _;
        self.f.range_of(operation, node);
        if let Some(result) = result {
            operation = self.assign(result, operation);
            self.f.range_of(operation, node);
        }
        expression = self.comma(expression, operation);
        self.f.range_of(expression, node);
        if kind == k::POSTFIX_UNARY_EXPRESSION {
            expression = self.comma(expression, temporary);
            self.f.range_of(expression, node);
        }
        expression
    }

    fn class_unary(&mut self, n: NodeId, discarded: bool) -> NodeId {
        let operator = self.f.tree.node(n).aux as u16;
        if !matches!(operator, k::PLUS_PLUS_TOKEN | k::MINUS_MINUS_TOKEN) {
            return visit_each_child(self, n);
        }
        let mut operand = self.child(n, F::Operand);
        while self.kind(operand) == k::PARENTHESIZED_EXPRESSION {
            operand = self.child(operand, F::Expression);
        }
        let prefix = self.kind(n) == k::PREFIX_UNARY_EXPRESSION;
        if self.is_private_access(operand) {
            if let Some((info, _)) = self.private_name(self.child(operand, F::Name)) {
                let receiver = self.child(operand, F::Expression);
                let receiver = self.one(receiver);
                let (read, initialize) = self.copiable_receiver(receiver);
                let current = self.private_get(info, read);
                let result = (!prefix && !discarded).then(|| self.declared_temporary(false));
                let value = self.expand_increment(n, current, result);
                let mut expression = self.private_set(info, initialize.unwrap_or(read), value);
                self.f.set_original(expression, n);
                self.f.range_of(expression, n);
                if let Some(result) = result {
                    expression = self.comma(expression, result);
                    self.f.range_of(expression, n);
                }
                return expression;
            }
        }
        if self.is_super_member(operand) && self.in_static_element() {
            let (facts, constructor, superclass) = self.super_environment();
            if facts & DECORATED != 0 {
                let invalid = self.invalid_super(operand);
                return self.f.update(n, &[(F::Operand, invalid)]);
            }
            if constructor != 0 && superclass != 0 {
                let (getter, setter) = if self.kind(operand) == k::PROPERTY_ACCESS_EXPRESSION {
                    let name = self.child(operand, F::Name);
                    let text = self.f.tree.text(name).to_vec();
                    let key = self.f.string(&text);
                    (key, key)
                } else {
                    let argument = self.child(operand, F::ArgumentExpression);
                    if self.is_simple_inlineable(argument) {
                        (argument, argument)
                    } else {
                        let getter = self.declared_temporary(false);
                        let visited = self.one(argument);
                        let setter = self.assign(getter, visited);
                        (getter, setter)
                    }
                };
                let current = self.reflect("get", vec![superclass, getter, constructor], operand);
                let result = (!discarded).then(|| self.declared_temporary(false));
                let value = self.expand_increment(n, current, result);
                let mut expression = self.reflect("set", vec![superclass, setter, value, constructor], n);
                if let Some(result) = result {
                    expression = self.comma(expression, result);
                    self.f.range_of(expression, n);
                }
                return expression;
            }
        }
        visit_each_child(self, n)
    }

    fn class_binary(&mut self, n: NodeId, discarded: bool) -> NodeId {
        let token = self.child(n, F::OperatorToken);
        let operator = self.kind(token);
        let left = self.child(n, F::Left);
        let right = self.child(n, F::Right);
        if operator == k::EQUALS_TOKEN && matches!(self.kind(left), k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION) {
            let pending = self.classes.pending.take();
            let pattern = self.assignment_pattern(left);
            let value = self.one(right);
            let node = self.f.update(n, &[(F::Left, pattern), (F::Right, value)]);
            let found = std::mem::replace(&mut self.classes.pending, pending);
            return match found {
                Some(mut expressions) if !expressions.is_empty() => {
                    expressions.push(node);
                    self.inline_expressions(expressions)
                }
                _ => node,
            };
        }
        if is_assignment_operator(operator) {
            let mut n = n;
            if matches!(operator, k::EQUALS_TOKEN | k::BAR_BAR_EQUALS_TOKEN | k::AMPERSAND_AMPERSAND_EQUALS_TOKEN | k::QUESTION_QUESTION_EQUALS_TOKEN) {
                n = self.named_evaluation(n);
            }
            let right = self.child(n, F::Right);
            let target = self.skip_outer(left);
            if self.is_private_access(target) {
                if let Some((info, _)) = self.private_name(self.child(target, F::Name)) {
                    let receiver = self.child(target, F::Expression);
                    let receiver = self.one(receiver);
                    let value = self.one(right);
                    let assignment = self.private_assignment(info, receiver, value, operator);
                    self.f.set_original(assignment, n);
                    self.f.range_of(assignment, n);
                    return assignment;
                }
            } else if self.is_super_member(left) && self.in_static_element() {
                if let Some(new) = self.super_assignment(n, operator, discarded) {
                    return new;
                }
            }
            return visit_each_child(self, n);
        }
        if operator == k::IN_KEYWORD && self.kind(left) == k::PRIVATE_IDENTIFIER {
            if let Some((info, _)) = self.private_name(left) {
                let brand = match info {
                    Private::Field { brand, .. } | Private::Method { brand, .. } | Private::Accessor { brand, .. } => brand,
                };
                let receiver = self.one(right);
                let call = self.helper_call("__classPrivateFieldIn", PRIVATE_IN, vec![brand, receiver]);
                self.f.set_original(call, n);
                return call;
            }
        }
        visit_each_child(self, n)
    }

    /// `super.x = v` in a static member, written with `Reflect.set`.
    fn super_assignment(&mut self, n: NodeId, operator: u16, discarded: bool) -> Option<NodeId> {
        let (facts, constructor, superclass) = self.super_environment();
        let left = self.child(n, F::Left);
        let right = self.child(n, F::Right);
        if facts & DECORATED != 0 {
            let invalid = self.invalid_super(left);
            let value = self.one(right);
            return Some(self.f.update(n, &[(F::Left, invalid), (F::Right, value)]));
        }
        if constructor == 0 || superclass == 0 {
            return None;
        }
        let mut setter = if self.kind(left) == k::ELEMENT_ACCESS_EXPRESSION {
            let argument = self.child(left, F::ArgumentExpression);
            self.one(argument)
        } else {
            let name = self.child(left, F::Name);
            if self.kind(name) != k::IDENTIFIER {
                return None;
            }
            let text = self.f.tree.text(name).to_vec();
            self.f.string(&text)
        };
        let mut value = self.one(right);
        if operator != k::EQUALS_TOKEN {
            let mut getter = setter;
            if !self.is_simple_inlineable(setter) {
                getter = self.declared_temporary(false);
                setter = self.assign(getter, setter);
            }
            let current = self.reflect("get", vec![superclass, getter, constructor], left);
            value = self.binary(current, non_assignment_operator(operator), value);
            self.f.range_of(value, n);
        }
        let result = (!discarded).then(|| self.declared_temporary(false));
        if let Some(result) = result {
            value = self.assign(result, value);
        }
        let mut expression = self.reflect("set", vec![superclass, setter, value, constructor], n);
        if let Some(result) = result {
            expression = self.comma(expression, result);
            self.f.range_of(expression, n);
        }
        Some(expression)
    }

    /// `({ set value(x) { … } }).value`, a target that does something with what it is given.
    fn assignment_target_wrapper(&mut self, parameter: NodeId, expression: NodeId) -> NodeId {
        let parameter = self.f.make(k::PARAMETER, &[(F::Name, parameter)]);
        let parameters = self.f.list(vec![parameter]);
        let statement = self.statement(expression);
        let body = self.block(vec![statement]);
        let name = self.identifier("value");
        let setter = self.f.make(k::SET_ACCESSOR, &[(F::Name, name), (F::Parameters, parameters), (F::Body, body)]);
        let properties = self.f.list(vec![setter]);
        let object = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)]);
        let wrapped = self.f.make(k::PARENTHESIZED_EXPRESSION, &[(F::Expression, object)]);
        let value = self.identifier("value");
        self.property_access(wrapped, value)
    }

    fn assignment_target(&mut self, n: NodeId) -> NodeId {
        if matches!(self.kind(n), k::OBJECT_LITERAL_EXPRESSION | k::ARRAY_LITERAL_EXPRESSION) {
            return self.assignment_pattern(n);
        }
        if self.is_private_access(n) {
            let Some((info, _)) = self.private_name(self.child(n, F::Name)) else { return visit_each_child(self, n) };
            let parameter = self.f.temporary();
            let object = self.child(n, F::Expression);
            let mut receiver = object;
            if self.kind(object) == k::THIS_KEYWORD || self.kind(object) == k::SUPER_KEYWORD || !self.is_simple_copiable(object) {
                receiver = self.declared_temporary(true);
                let value = self.one(object);
                let assignment = self.assign(receiver, value);
                self.classes.pending.get_or_insert_with(Vec::new).push(assignment);
            }
            let set = self.private_set(info, receiver, parameter);
            return self.assignment_target_wrapper(parameter, set);
        }
        if self.is_super_member(n) && self.in_static_element() {
            let (facts, constructor, superclass) = self.super_environment();
            if facts & DECORATED != 0 {
                return self.invalid_super(n);
            }
            if constructor != 0 && superclass != 0 {
                let key = if self.kind(n) == k::ELEMENT_ACCESS_EXPRESSION {
                    let argument = self.child(n, F::ArgumentExpression);
                    Some(self.one(argument))
                } else {
                    let name = self.child(n, F::Name);
                    (self.kind(name) == k::IDENTIFIER).then(|| {
                        let text = self.f.tree.text(name).to_vec();
                        self.f.string(&text)
                    })
                };
                if let Some(key) = key {
                    let parameter = self.f.temporary();
                    let set = self.method_call("Reflect", "set", vec![superclass, key, parameter, constructor]);
                    return self.assignment_target_wrapper(parameter, set);
                }
            }
        }
        self.one(n)
    }

    /// An element of an array or object written as a pattern.
    fn assignment_element(&mut self, n: NodeId) -> NodeId {
        let n = self.named_evaluation(n);
        if self.kind(n) == k::BINARY_EXPRESSION && self.kind(self.child(n, F::OperatorToken)) == k::EQUALS_TOKEN {
            let target = self.child(n, F::Left);
            let target = self.assignment_target(target);
            let value = self.child(n, F::Right);
            let value = self.one(value);
            return self.f.update(n, &[(F::Left, target), (F::Right, value)]);
        }
        self.assignment_target(n)
    }

    fn assignment_pattern(&mut self, n: NodeId) -> NodeId {
        let field = if self.kind(n) == k::ARRAY_LITERAL_EXPRESSION { F::Elements } else { F::Properties };
        let slot = self.f.tree.slot(n, field);
        if slot == 0 || slot & LIST_BIT == 0 {
            return n;
        }
        let new = crate::factory::visit_list(self, slot, |t, element| {
            Visited::One(match t.kind(element) {
                k::OMITTED_EXPRESSION => element,
                k::SPREAD_ELEMENT | k::SPREAD_ASSIGNMENT => {
                    let target = t.child(element, F::Expression);
                    let target = t.assignment_target(target);
                    t.f.update(element, &[(F::Expression, target)])
                }
                k::SHORTHAND_PROPERTY_ASSIGNMENT => {
                    let element = t.named_evaluation(element);
                    visit_each_child(t, element)
                }
                k::PROPERTY_ASSIGNMENT => {
                    let name = t.child(element, F::Name);
                    let name = t.one(name);
                    let value = t.child(element, F::Initializer);
                    let value = t.assignment_element(value);
                    t.f.update(element, &[(F::Name, name), (F::Initializer, value)])
                }
                _ => t.assignment_element(element),
            })
        });
        self.f.update(n, &[(field, new)])
    }

    // ---- computed names ----------------------------------------------------------------------

    /// `getGeneratedNameForNode` of a computed property name.
    fn computed_temporary(&mut self, name: NodeId) -> NodeId {
        match self.classes.computed.get(&name) {
            Some(&temporary) => temporary,
            None => {
                let temporary = self.f.temporary();
                self.f.reserved.insert(temporary);
                self.classes.computed.insert(name, temporary);
                temporary
            }
        }
    }

    /// `injectPendingExpressions`
    fn inject_pending(&mut self, expression: NodeId) -> NodeId {
        let Some(mut pending) = self.classes.pending.take().filter(|p| !p.is_empty()) else { return expression };
        if self.kind(expression) == k::PARENTHESIZED_EXPRESSION {
            pending.push(self.child(expression, F::Expression));
            let inner = self.inline_expressions(pending);
            return self.f.update(expression, &[(F::Expression, inner)]);
        }
        pending.push(expression);
        self.inline_expressions(pending)
    }

    /// A member's computed name, which also evaluates what waits for one.
    fn computed_name(&mut self, name: NodeId) -> NodeId {
        let expression = self.child(name, F::Expression);
        let visited = self.one(expression);
        let injected = self.inject_pending(visited);
        self.f.update(name, &[(F::Expression, injected)])
    }

    fn member_name(&mut self, name: NodeId) -> NodeId {
        if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            self.computed_name(name)
        } else {
            name
        }
    }

    /// `getPropertyNameExpressionIfNeeded`
    fn name_expression_if_needed(&mut self, name: NodeId, hoist: bool) -> Option<NodeId> {
        if self.kind(name) != k::COMPUTED_PROPERTY_NAME {
            return None;
        }
        let written = self.child(name, F::Expression);
        let cached = self.is_temporary_assignment(written).is_some();
        let expression = self.one(written);
        let inner = self.skip_partially_emitted(expression);
        let inlinable = self.is_simple_inlineable(inner);
        let already = cached
            || self.kind(inner) == k::BINARY_EXPRESSION
                && is_assignment_operator(self.kind(self.child(inner, F::OperatorToken)))
                && self.f.is_temporary(self.child(inner, F::Left));
        if !already && !inlinable && hoist {
            let temporary = self.computed_temporary(name);
            let member = self.f.tree.node(name).parent;
            let per_turn = member != 0 && self.computed_in_loop(member);
            self.declare_in(temporary, per_turn);
            return Some(self.assign(temporary, expression));
        }
        (!inlinable && self.kind(inner) != k::IDENTIFIER).then_some(expression)
    }

    /// The expressions a comma joins.
    fn flatten_commas(&self, n: NodeId, out: &mut Vec<NodeId>) {
        // Parentheses that the factory put around a sequence are not part of it.
        if self.kind(n) == k::PARENTHESIZED_EXPRESSION && self.f.tree.node(n).pos == crate::node::SYNTHESIZED && !self.f.nodes.contains_key(&n) {
            self.flatten_commas(self.child(n, F::Expression), out);
        } else if self.kind(n) == k::BINARY_EXPRESSION && self.kind(self.child(n, F::OperatorToken)) == k::COMMA_TOKEN {
            self.flatten_commas(self.child(n, F::Left), out);
            self.flatten_commas(self.child(n, F::Right), out);
        } else {
            out.push(n);
        }
    }

    // ---- members -----------------------------------------------------------------------------

    /// `addPrivateIdentifierToEnvironment`
    fn declare_private(&mut self, member: NodeId, name: NodeId) {
        let text = self.f.tree.text(name).to_vec();
        let is_static = self.has_modifier(member, k::STATIC_KEYWORD);
        let previous = self.environment().private.names.get(&text).copied();
        let valid = text != units("#constructor") && previous.is_none();
        let plain = String::from_utf16_lossy(&text[1..]);
        // The storage of an `accessor` is declared once; a written name in a loop, each turn.
        let per_turn = self.environment().in_loop && !self.classes.storage_names.contains(&text);
        let class_name = self.environment().private.class_name.clone();
        let prefix = class_name.map_or_else(|| "_".to_string(), |c| format!("_{c}_"));
        let brand = {
            let environment = self.environment();
            if is_static { environment.constructor } else { environment.private.weak_set }
        };
        let info = match self.kind(member) {
            _ if self.is_auto_accessor(member) => {
                let getter = self.f.private_variable(&prefix, &plain, "_get");
                self.declare_in(getter, per_turn);
                let setter = self.f.private_variable(&prefix, &plain, "_set");
                self.declare_in(setter, per_turn);
                Private::Accessor { brand, getter: Some(getter), setter: Some(setter), is_static }
            }
            k::PROPERTY_DECLARATION => {
                let variable = self.f.private_variable(&prefix, &plain, "");
                self.declare_in(variable, per_turn);
                if is_static {
                    Private::Field { brand, variable: Some(variable) }
                } else {
                    let map = self.new_of("WeakMap");
                    let assignment = self.assign(variable, map);
                    self.classes.pending.get_or_insert_with(Vec::new).push(assignment);
                    Private::Field { brand: variable, variable: None }
                }
            }
            k::METHOD_DECLARATION => {
                let function = self.f.private_variable(&prefix, &plain, "");
                self.declare_in(function, per_turn);
                Private::Method { brand, function }
            }
            kind @ (k::GET_ACCESSOR | k::SET_ACCESSOR) => {
                let get = kind == k::GET_ACCESSOR;
                let function = self.f.private_variable(&prefix, &plain, if get { "_get" } else { "_set" });
                self.declare_in(function, per_turn);
                let slot = Some(function);
                if let Some((Private::Accessor { brand, getter, setter, is_static: was }, valid)) = previous {
                    if was == is_static && (if get { getter } else { setter }).is_none() {
                        let info = Private::Accessor { brand, getter: if get { slot } else { getter }, setter: if get { setter } else { slot }, is_static };
                        self.environment().private.names.insert(text, (info, valid));
                        return;
                    }
                }
                Private::Accessor { brand, getter: slot.filter(|_| get), setter: slot.filter(|_| !get), is_static }
            }
            _ => return,
        };
        self.environment().private.names.insert(text, (info, valid));
    }

    fn declare(&mut self, name: NodeId) {
        if let Some(scope) = self.hoisted.last_mut() {
            scope.push(name);
        }
    }

    /// The private name that holds what an `accessor` member reads and writes.
    fn storage_name(&mut self, member: NodeId) -> NodeId {
        let key = self.f.original(member);
        if let Some(&name) = self.environment().private.storage.get(&key) {
            return name;
        }
        let name = self.child(member, F::Name);
        let base = match self.kind(name) {
            k::IDENTIFIER => String::from_utf16_lossy(self.f.tree.text(name)),
            k::PRIVATE_IDENTIFIER => String::from_utf16_lossy(&self.f.tree.text(name)[1..]),
            _ => {
                let environment = self.environment();
                let i = environment.private.storage_temporaries;
                environment.private.storage_temporaries += 1;
                format!("_{}", char::from(b'a' + (i % 26) as u8))
            }
        };
        let taken = |t: &Self, text: &[u16]| {
            t.f.tree.atoms.find(text).is_some()
                && !t.classes.storage_names.contains(text)
                || t.classes.environments.iter().any(|e| e.private.storage.values().any(|&n| t.f.tree.text(n) == text))
        };
        let mut text = units(&format!("#{base}_accessor_storage"));
        let mut i = 1;
        while taken(self, &text) {
            text = units(&format!("#{base}_{i}_accessor_storage"));
            i += 1;
        }
        self.classes.storage_names.insert(text.clone());
        let node = self.f.identifier(&text);
        let kind = k::PRIVATE_IDENTIFIER;
        self.f.tree.node_mut(node).kind = kind;
        self.environment().private.storage.insert(key, node);
        node
    }

    /// `createMemberAccessForPropertyName`
    fn member_access(&mut self, target: NodeId, name: NodeId) -> NodeId {
        if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
            let expression = self.child(name, F::Expression);
            let access = self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, target), (F::ArgumentExpression, expression)]);
            self.f.range_of(access, name);
            return access;
        }
        let access = if matches!(self.kind(name), k::IDENTIFIER | k::PRIVATE_IDENTIFIER) {
            self.property_access(target, name)
        } else {
            self.f.make(k::ELEMENT_ACCESS_EXPRESSION, &[(F::Expression, target), (F::ArgumentExpression, name)])
        };
        self.f.range_of(access, name);
        self.f.add_emit_flags(access, ef::NO_NESTED_SOURCE_MAPS);
        access
    }

    /// `Object.defineProperty(object, name, { … value })`, which is how a field is written
    /// with `useDefineForClassFields`.
    fn define_property(&mut self, object: NodeId, name: NodeId, value: NodeId) -> NodeId {
        let name = match self.kind(name) {
            k::COMPUTED_PROPERTY_NAME => self.child(name, F::Expression),
            k::IDENTIFIER => {
                let text = self.f.tree.text(name).to_vec();
                self.f.string(&text)
            }
            _ => name,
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

    /// Visits what stands in a static member, where `this` is the class.
    fn in_static<T>(&mut self, block: bool, run: impl FnOnce(&mut Self) -> T) -> T {
        let (facts, constructor, _) = self.super_environment();
        // Where the target has `static` blocks, `this` in them stays as it is written.
        let this = if facts == 0 || !self.private_and_blocks() {
            self.classes.this
        } else if constructor != 0 {
            Some(This::Class(constructor, !block))
        } else if facts & DECORATED != 0 {
            Some(This::Nothing)
        } else {
            None
        };
        let outer = std::mem::replace(&mut self.classes.this, this);
        let had = std::mem::replace(&mut self.has_this, true);
        let result = run(self);
        self.has_this = had;
        self.classes.this = outer;
        result
    }

    /// `transformProperty`: what gives the field its value.
    fn property_initializer(&mut self, member: NodeId, receiver: NodeId) -> Option<NodeId> {
        let member = self.named_evaluation(member);
        let written = self.child(member, F::Name);
        let auto = self.is_auto_accessor(member);
        let name = if auto {
            self.storage_name(member)
        } else if self.kind(written) == k::COMPUTED_PROPERTY_NAME && !self.is_simple_inlineable(self.child(written, F::Expression)) {
            // What the decorators cached the name in, or a temporary of its own.
            let temporary = match self.is_temporary_assignment(self.child(written, F::Expression)) {
                Some(cache) => self.child(cache, F::Left),
                None => self.computed_temporary(written),
            };
            self.f.update(written, &[(F::Expression, temporary)])
        } else {
            written
        };
        let is_static = self.has_modifier(member, k::STATIC_KEYWORD);
        let element = self.classes.element;
        if is_static {
            self.classes.element = member;
        }
        let result = self.property_initializer_worker(member, name, receiver, is_static);
        self.classes.element = element;
        let result = result?;
        if is_static && self.facts() != 0 {
            self.f.set_original(result, member);
            let at = (self.f.tree.node(written).pos, self.f.tree.node(written).end);
            let at = self.f.nodes.get(&written).and_then(|e| e.source_map_range).unwrap_or(at);
            self.f.info(result).source_map_range = Some(at);
        }
        Some(result)
    }

    /// The value of a field as visited, with what it declares put in the function around it.
    fn initializer_value(&mut self, member: NodeId, value: NodeId, is_static: bool) -> NodeId {
        if value == 0 {
            return 0;
        }
        let _ = member;
        if is_static {
            self.in_static(false, |t| t.one(value))
        } else {
            let had = std::mem::replace(&mut self.has_this, true);
            let this = self.classes.this.take();
            let value = self.one(value);
            self.classes.this = this;
            self.has_this = had;
            value
        }
    }

    fn property_initializer_worker(&mut self, member: NodeId, name: NodeId, receiver: NodeId, is_static: bool) -> Option<NodeId> {
        let initializer = self.child(member, F::Initializer);
        let private = self.kind(name) == k::PRIVATE_IDENTIFIER;
        if private && self.transforms_element(member) {
            let (info, _) = self.private_name(name)?;
            let Private::Field { brand, variable } = info else { return None };
            let value = self.initializer_value(member, initializer, is_static);
            let value = if value != 0 { value } else { self.void_zero() };
            return Some(match variable {
                None => {
                    let set = self.identifier("set");
                    let access = self.property_access(brand, set);
                    self.call(access, vec![receiver, value])
                }
                Some(variable) => {
                    let key = self.identifier("value");
                    let property = self.f.make(k::PROPERTY_ASSIGNMENT, &[(F::Name, key), (F::Initializer, value)]);
                    let properties = self.f.list(vec![property]);
                    let object = self.f.make(k::OBJECT_LITERAL_EXPRESSION, &[(F::Properties, properties)]);
                    self.assign(variable, object)
                }
            });
        }
        if (private || is_static) && initializer == 0 {
            return None;
        }
        let original = self.f.original(member);
        let mut value = self.initializer_value(member, initializer, is_static);
        if self.kind(original) == k::PARAMETER && self.kind(name) == k::IDENTIFIER {
            let text = self.f.tree.text(name).to_vec();
            let local = self.f.identifier(&text);
            value = if value != 0 { self.inline_expressions(vec![value, local]) } else { local };
            let written = self.child(original, F::Name);
            let at = (self.f.tree.node(written).pos, self.f.tree.node(written).end);
            self.f.info(local).source_map_range = Some(at);
            self.f.add_emit_flags(local, ef::NO_COMMENTS);
            // The name is the parameter's own, which is then not mapped there either.
            self.f.info(name).flags = ef::NO_COMMENTS | ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP;
        } else if value == 0 {
            value = self.void_zero();
        }
        Some(if !self.options.use_define_for_class_fields || private {
            let access = self.member_access(receiver, name);
            self.f.add_emit_flags(access, ef::NO_LEADING_COMMENTS);
            self.assign(access, value)
        } else {
            self.define_property(receiver, name, value)
        })
    }

    /// `(() => { … })()`, which a `static` block is written as before ES2022.
    fn is_class_this_block(&self, member: NodeId) -> bool {
        self.kind(member) == k::CLASS_STATIC_BLOCK_DECLARATION && self.f.nodes.get(&member).is_some_and(|e| e.class_this != 0)
    }

    fn is_named_evaluation_block(&self, member: NodeId) -> bool {
        self.kind(member) == k::CLASS_STATIC_BLOCK_DECLARATION && self.f.nodes.get(&member).is_some_and(|e| e.assigned_name != 0)
    }

    /// A `static` block as an expression to run after the class: `None` for the one that reads
    /// the class into `_classThis`, which the assignment of the class does.
    fn static_block(&mut self, block: NodeId) -> Option<NodeId> {
        if self.is_class_this_block(block) {
            return None;
        }
        let body = self.child(block, F::Body);
        if self.is_named_evaluation_block(block) {
            let statement = self.f.tree.elements(body, F::Statements).first().copied().unwrap_or(0);
            let expression = self.child(statement, F::Expression);
            let element = std::mem::replace(&mut self.classes.element, block);
            let new = self.in_static(true, |t| t.one(expression));
            self.classes.element = element;
            return Some(new);
        }
        self.hoisted.push(Vec::new());
        let element = std::mem::replace(&mut self.classes.element, block);
        let new = self.in_static(true, |t| t.one(body));
        self.classes.element = element;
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
        self.f.set_original(call, block);
        self.f.range_of(call, block);
        Some(call)
    }

    /// `moveRangePastModifiers`: a member from its name, another node past its modifiers.
    fn past_modifiers(&self, member: NodeId) -> (u32, u32) {
        let node = self.f.tree.node(member);
        if matches!(self.kind(member), k::PROPERTY_DECLARATION | k::METHOD_DECLARATION) {
            return (self.f.tree.node(self.child(member, F::Name)).pos, node.end);
        }
        let past = self.f.tree.elements(member, F::Modifiers).last().map(|&m| self.f.tree.node(m).end);
        (past.filter(|&p| p != crate::node::SYNTHESIZED).unwrap_or(node.pos), node.end)
    }

    /// `transformPropertyOrClassStaticBlock`
    fn member_statement(&mut self, member: NodeId, receiver: NodeId) -> Option<NodeId> {
        let expression = if self.kind(member) == k::CLASS_STATIC_BLOCK_DECLARATION {
            self.static_block(member)?
        } else {
            self.property_initializer(member, receiver)?
        };
        let statement = self.statement(expression);
        self.f.range_of(statement, member);
        self.f.set_original(statement, member);
        let original = self.f.original(member);
        if self.kind(original) == k::PARAMETER {
            let whole = (self.f.tree.node(original).pos, self.f.tree.node(original).end);
            self.f.info(statement).source_map_range = Some(whole);
            self.f.add_emit_flags(statement, ef::NO_COMMENTS);
        } else {
            let whole = self.past_modifiers(member);
            self.f.info(statement).source_map_range = Some(whole);
        }
        if self.has_modifier(original, k::ACCESSOR_KEYWORD) {
            self.f.add_emit_flags(statement, ef::NO_COMMENTS);
        }
        Some(statement)
    }

    /// The static members of a class expression, as expressions after it.
    fn static_expressions(&mut self, members: &[NodeId], receiver: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        for &member in members {
            let expression = if self.kind(member) == k::CLASS_STATIC_BLOCK_DECLARATION {
                self.static_block(member)
            } else {
                let element = std::mem::replace(&mut self.classes.element, member);
                let expression = self.property_initializer(member, receiver);
                self.classes.element = element;
                expression
            };
            let Some(expression) = expression else { continue };
            self.f.info(expression).starts_on_new_line = Some(true);
            self.f.set_original(expression, member);
            let whole = self.past_modifiers(member);
            let info = self.f.info(expression);
            info.source_map_range = Some(whole);
            let range = (self.f.tree.node(member).pos, self.f.tree.node(member).end);
            self.f.info(expression).comment_range = Some(range);
            out.push(expression);
        }
        out
    }

    /// `transformPublicFieldInitializer` and `transformPrivateFieldInitializer`: what is left of
    /// a field among the members.
    fn field_member(&mut self, member: NodeId) -> Option<NodeId> {
        let name = self.child(member, F::Name);
        let is_static = self.has_modifier(member, k::STATIC_KEYWORD);
        let private = self.kind(name) == k::PRIVATE_IDENTIFIER;
        let auto = self.is_auto_accessor(member);
        if private {
            if self.transforms_element(member) {
                // Where the target has `static` blocks, one gives the field its value.
                if is_static && !self.private_and_blocks() {
                    let this = self.f.token(k::THIS_KEYWORD);
                    let statement = self.member_statement(member, this)?;
                    let body = self.block(vec![statement]);
                    self.f.tree.node_mut(body).bits |= bits::MULTI_LINE;
                    return Some(self.f.make(k::CLASS_STATIC_BLOCK_DECLARATION, &[(F::Body, body)]));
                }
                return None;
            }
            if !self.options.use_define_for_class_fields && !is_static && self.facts() & HOISTS_INITIALIZERS != 0 {
                return Some(self.f.update(member, &[(F::Initializer, 0)]));
            }
        } else if self.transforms_initializers() && !auto {
            let initialized = self.child(member, F::Initializer) != 0;
            let define = self.options.use_define_for_class_fields;
            if let Some(expression) = self.name_expression_if_needed(name, initialized || define) {
                let mut expressions = Vec::new();
                self.flatten_commas(expression, &mut expressions);
                self.classes.pending.get_or_insert_with(Vec::new).extend(expressions);
            }
            if is_static && !self.private_and_blocks() {
                let this = self.f.token(k::THIS_KEYWORD);
                let statement = self.member_statement(member, this)?;
                let body = self.block(vec![statement]);
                let block = self.f.make(k::CLASS_STATIC_BLOCK_DECLARATION, &[(F::Body, body)]);
                self.f.range_of(block, member);
                self.f.set_original(block, member);
                // The block is mapped where a transform said the member is.
                if self.f.info(block).source_map_range.is_none() {
                    self.f.add_emit_flags(block, ef::NO_LEADING_SOURCE_MAP | ef::NO_TRAILING_SOURCE_MAP);
                }
                self.f.info(statement).comment_range = Some((crate::node::SYNTHESIZED, crate::node::SYNTHESIZED));
                return Some(block);
            }
            return None;
        }
        let member = self.named_evaluation(member);
        let name = self.child(member, F::Name);
        let name = self.member_name(name);
        let initializer = self.child(member, F::Initializer);
        let initializer = if initializer != 0 { self.one(initializer) } else { 0 };
        let modifiers = self.accessor_modifiers(member);
        Some(self.f.update(member, &[(F::Modifiers, modifiers), (F::Name, name), (F::Initializer, initializer)]))
    }

    /// The modifiers of a member, without `accessor` where that is written another way.
    fn accessor_modifiers(&mut self, member: NodeId) -> u32 {
        let slot = self.f.tree.slot(member, F::Modifiers);
        if !self.is_auto_accessor(member) || !self.transforms_accessors() {
            return slot;
        }
        let kept: Vec<NodeId> = self.elements(member, F::Modifiers).into_iter().filter(|&m| self.kind(m) != k::ACCESSOR_KEYWORD).collect();
        if kept.is_empty() {
            0
        } else {
            self.f.list(kept)
        }
    }

    /// `transformAutoAccessor`: a private field, and a getter and a setter of it.
    fn auto_accessor(&mut self, member: NodeId) -> Vec<NodeId> {
        let range = (self.f.tree.node(member).pos, self.f.tree.node(member).end);
        // A transform of decorators says where the member it took them from is mapped.
        let mapped = self.f.nodes.get(&member).and_then(|e| e.source_map_range).unwrap_or(range);
        let name = self.child(member, F::Name);
        let (mut getter_name, mut setter_name) = (name, name);
        if self.kind(name) == k::COMPUTED_PROPERTY_NAME && !self.is_simple_inlineable(self.child(name, F::Expression)) {
            let written = self.child(name, F::Expression);
            if let Some(cache) = self.is_temporary_assignment(written) {
                let visited = self.one(written);
                getter_name = self.f.update(name, &[(F::Expression, visited)]);
                let left = self.child(cache, F::Left);
                setter_name = self.f.update(name, &[(F::Expression, left)]);
            } else {
                let temporary = self.declared_temporary(false);
                let at = (self.f.tree.node(written).pos, self.f.tree.node(written).end);
                self.f.info(temporary).source_map_range = Some(at);
                let visited = self.one(written);
                let assignment = self.assign(temporary, visited);
                self.f.info(assignment).source_map_range = Some(at);
                getter_name = self.f.update(name, &[(F::Expression, assignment)]);
                setter_name = self.f.update(name, &[(F::Expression, temporary)]);
            }
        }
        let is_static = self.has_modifier(member, k::STATIC_KEYWORD);
        let modifiers = self.accessor_modifiers(member);
        let storage = self.storage_name(member);
        let initializer = self.child(member, F::Initializer);
        let backing = self.f.update(member, &[(F::Modifiers, modifiers), (F::Name, storage), (F::Initializer, initializer)]);
        self.f.set_original(backing, member);
        self.f.add_emit_flags(backing, ef::NO_COMMENTS);
        self.f.info(backing).source_map_range = Some(mapped);
        let receiver = if is_static {
            let constructor = self.classes.environments.last().map_or(0, |e| if e.class_this != 0 { e.class_this } else { e.constructor });
            let container = self.classes.container;
            if constructor != 0 {
                constructor
            } else if container != 0 && self.child(container, F::Name) != 0 {
                self.child(container, F::Name)
            } else {
                self.f.token(k::THIS_KEYWORD)
            }
        } else {
            self.f.token(k::THIS_KEYWORD)
        };
        let access = self.property_access(receiver, storage);
        let statement = self.f.make(k::RETURN_STATEMENT, &[(F::Expression, access)]);
        let body = self.block(vec![statement]);
        let none = self.f.list(Vec::new());
        let getter = self.f.make(k::GET_ACCESSOR, &[(F::Modifiers, modifiers), (F::Name, getter_name), (F::Parameters, none), (F::Body, body)]);
        self.f.set_original(getter, member);
        self.f.info(getter).comment_range = Some(range);
        self.f.info(getter).source_map_range = Some(mapped);
        let value = self.identifier("value");
        let parameter = self.f.make(k::PARAMETER, &[(F::Name, value)]);
        let parameters = self.f.list(vec![parameter]);
        let access = self.property_access(receiver, storage);
        let value = self.identifier("value");
        let assignment = self.assign(access, value);
        let statement = self.statement(assignment);
        let body = self.block(vec![statement]);
        let kept: Vec<NodeId> = if modifiers == 0 {
            Vec::new()
        } else {
            self.f.tree.list_of(modifiers).nodes.clone().into_iter().filter(|&m| self.kind(m) != k::DECORATOR).collect()
        };
        let again: Vec<NodeId> = kept.iter().map(|&m| self.f.token(self.f.tree.kind(m))).collect();
        let again = if again.is_empty() { 0 } else { self.f.list(again) };
        let setter = self.f.make(k::SET_ACCESSOR, &[(F::Modifiers, again), (F::Name, setter_name), (F::Parameters, parameters), (F::Body, body)]);
        self.f.set_original(setter, member);
        self.f.add_emit_flags(setter, ef::NO_COMMENTS);
        self.f.info(setter).source_map_range = Some(mapped);
        let mut out = Vec::new();
        let element = std::mem::replace(&mut self.classes.element, backing);
        out.extend(self.field_member(backing));
        for accessor in [getter, setter] {
            self.classes.element = accessor;
            out.extend(self.method_member(accessor));
        }
        self.classes.element = element;
        out
    }

    /// A method or accessor: kept, or made a function beside the class where its name is
    /// private.
    fn method_member(&mut self, member: NodeId) -> Option<NodeId> {
        let name = self.child(member, F::Name);
        if self.kind(name) != k::PRIVATE_IDENTIFIER || !self.transforms_element(member) {
            let new = self.class_function(member);
            let name = self.child(new, F::Name);
            if self.kind(name) == k::COMPUTED_PROPERTY_NAME {
                let expression = self.child(name, F::Expression);
                let injected = self.inject_pending(expression);
                let new_name = self.f.update(name, &[(F::Expression, injected)]);
                return Some(self.f.update(new, &[(F::Name, new_name)]));
            }
            return Some(new);
        }
        let Some((info, valid)) = self.private_name(name) else { return Some(member) };
        if !valid {
            return Some(member);
        }
        let function_name = match info {
            Private::Method { function, .. } => Some(function),
            Private::Accessor { getter, setter, .. } => {
                if self.kind(member) == k::GET_ACCESSOR {
                    getter
                } else {
                    setter
                }
            }
            Private::Field { .. } => None,
        };
        let function_name = function_name?;
        let new = self.class_function(member);
        let modifiers: Vec<NodeId> = self
            .elements(new, F::Modifiers)
            .into_iter()
            .filter(|&m| !matches!(self.kind(m), k::STATIC_KEYWORD | k::ACCESSOR_KEYWORD | k::DECORATOR))
            .collect();
        let modifiers = if modifiers.is_empty() { 0 } else { self.f.list(modifiers) };
        let asterisk = self.child(new, F::AsteriskToken);
        let parameters = self.f.tree.slot(new, F::Parameters);
        let body = self.child(new, F::Body);
        let function = self.f.make(
            k::FUNCTION_EXPRESSION,
            &[(F::Modifiers, modifiers), (F::AsteriskToken, asterisk), (F::Name, function_name), (F::Parameters, parameters), (F::Body, body)],
        );
        let assignment = self.assign(function_name, function);
        self.classes.pending.get_or_insert_with(Vec::new).push(assignment);
        None
    }

    /// The members as they stay in the class, and what has to come before it.
    fn class_members(&mut self, class: NodeId) -> (Vec<NodeId>, Option<NodeId>) {
        let members = self.elements(class, F::Members);
        for &member in &members {
            if matches!(self.kind(member), k::PROPERTY_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR)
                && self.is_private_member(member)
                && self.transforms_element(member)
            {
                let name = self.child(member, F::Name);
                self.declare_private(member, name);
            }
        }
        if self.private_and_blocks() {
            if !self.private_methods(class).is_empty() {
                let weak_set = self.environment().private.weak_set;
                let set = self.new_of("WeakSet");
                let assignment = self.assign(weak_set, set);
                self.classes.pending.get_or_insert_with(Vec::new).push(assignment);
            }
        }
        if self.transforms_accessors() {
            for &member in &members {
                if self.is_auto_accessor(member) {
                    let name = self.storage_name(member);
                    if self.transforms_element(member) {
                        self.storage_property(member, name);
                    }
                }
            }
        }
        let mut kept = Vec::new();
        let mut has_constructor = false;
        for &member in &members {
            let element = std::mem::replace(&mut self.classes.element, member);
            match self.kind(member) {
                k::CONSTRUCTOR if self.child(member, F::Body) != 0 => {
                    has_constructor = true;
                    kept.extend(self.class_constructor(Some(member), class));
                }
                k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR => kept.extend(self.method_member(member)),
                k::PROPERTY_DECLARATION => {
                    if self.is_auto_accessor(member) && self.transforms_accessors() {
                        kept.extend(self.auto_accessor(member));
                    } else {
                        kept.extend(self.field_member(member));
                    }
                }
                k::CLASS_STATIC_BLOCK_DECLARATION => {
                    if !self.private_and_blocks() {
                        kept.push(self.one(member));
                    }
                }
                _ => kept.push(self.one(member)),
            }
            self.classes.element = element;
        }
        let constructor = if has_constructor { None } else { self.class_constructor(None, class) };
        let mut prologue = None;
        let mut block = None;
        if !self.private_and_blocks() {
            if let Some(pending) = self.classes.pending.take().filter(|p| !p.is_empty()) {
                let expression = self.inline_expressions(pending);
                let mut statement = self.statement(expression);
                if self.contains_lexical(statement, true) || self.contains_lexical(statement, false) {
                    let temporary = self.declared_temporary(false);
                    let body = self.block(vec![statement]);
                    let parameters = self.f.list(Vec::new());
                    let arrow = self.f.token(k::EQUALS_GREATER_THAN_TOKEN);
                    let function = self.f.make(k::ARROW_FUNCTION, &[(F::Parameters, parameters), (F::EqualsGreaterThanToken, arrow), (F::Body, body)]);
                    prologue = Some(self.assign(temporary, function));
                    let call = self.call(temporary, Vec::new());
                    statement = self.statement(call);
                }
                let body = self.block(vec![statement]);
                block = Some(self.f.make(k::CLASS_STATIC_BLOCK_DECLARATION, &[(F::Body, body)]));
            }
        }
        // What decorators put first stays ahead of what is made here.
        let mut ahead = Vec::new();
        if !has_constructor && constructor.is_some() || block.is_some() {
            for first in [true, false] {
                if let Some(i) = kept.iter().position(|&m| if first { self.is_class_this_block(m) } else { self.is_named_evaluation_block(m) }) {
                    ahead.push(kept.remove(i));
                }
            }
        }
        ahead.extend(constructor);
        ahead.extend(block);
        ahead.extend(kept);
        (ahead, prologue)
    }

    fn storage_property(&mut self, member: NodeId, name: NodeId) {
        let is_static = self.has_modifier(member, k::STATIC_KEYWORD);
        let modifiers = if is_static {
            let token = self.f.token(k::STATIC_KEYWORD);
            self.f.list(vec![token])
        } else {
            0
        };
        let property = self.f.make(k::PROPERTY_DECLARATION, &[(F::Modifiers, modifiers), (F::Name, name)]);
        self.declare_private(property, name);
    }

    /// The instance methods and accessors with private names.
    fn private_methods(&self, class: NodeId) -> Vec<NodeId> {
        self.f
            .tree
            .elements(class, F::Members)
            .iter()
            .copied()
            .filter(|&m| {
                !self.has_modifier(m, k::STATIC_KEYWORD)
                    && (matches!(self.kind(m), k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR) || self.is_auto_accessor(m))
                    && self.is_private_member(m)
            })
            .collect()
    }

    // ---- the constructor ---------------------------------------------------------------------

    /// `transformConstructor`: the constructor with what gives the instance its members.
    fn class_constructor(&mut self, constructor: Option<NodeId>, class: NodeId) -> Option<NodeId> {
        if self.facts() & HOISTS_INITIALIZERS == 0 {
            return constructor.map(|c| self.class_function(c));
        }
        let derived = self.f.tree.elements(class, F::HeritageClauses).iter().any(|&c| {
            self.f.tree.node(c).aux as u16 == k::EXTENDS_KEYWORD
                && self.f.tree.elements(c, F::Types).first().is_some_and(|&t| self.kind(self.skip_outer(self.child(t, F::Expression))) != k::NULL_KEYWORD)
        });
        let properties: Vec<NodeId> = self
            .elements(class, F::Members)
            .into_iter()
            .filter(|&m| self.kind(m) == k::PROPERTY_DECLARATION && !self.has_modifier(m, k::STATIC_KEYWORD))
            .collect();
        let needed: Vec<NodeId> = properties
            .iter()
            .copied()
            .filter(|&m| self.options.use_define_for_class_fields || self.child(m, F::Initializer) != 0 || self.is_private_member(m) || self.is_auto_accessor(m))
            .collect();
        let methods = self.private_methods(class);
        if constructor.is_none() && needed.is_empty() && methods.is_empty() {
            return None;
        }
        let element = std::mem::replace(&mut self.classes.element, constructor.unwrap_or(0));
        let this_outer = self.classes.this.take();
        let had = std::mem::replace(&mut self.has_this, true);
        self.hoisted.push(Vec::new());
        let parameters = match constructor {
            Some(c) => {
                let slot = self.f.tree.slot(c, F::Parameters);
                if slot != 0 && slot & LIST_BIT != 0 {
                    crate::factory::visit_list(self, slot, |t, p| t.visit(p))
                } else {
                    slot
                }
            }
            None => self.f.list(Vec::new()),
        };
        let mut initializers = Vec::new();
        let receiver = self.f.token(k::THIS_KEYWORD);
        if self.private_and_blocks() && !methods.is_empty() {
            let weak_set = self.environment().private.weak_set;
            let add = self.identifier("add");
            let access = self.property_access(weak_set, add);
            let call = self.call(access, vec![receiver]);
            initializers.push(self.statement(call));
        }
        let is_parameter = |t: &Self, m: NodeId| {
            let original = t.f.original(m);
            t.kind(original) == k::PARAMETER
        };
        let ordered: Vec<NodeId> = if constructor.is_some() {
            let parameter_properties = properties.iter().copied().filter(|&m| is_parameter(self, m));
            let others = needed.iter().copied().filter(|&m| !is_parameter(self, m));
            parameter_properties.chain(others).collect()
        } else {
            needed
        };
        for member in ordered {
            let this = self.f.token(k::THIS_KEYWORD);
            if let Some(statement) = self.member_statement(member, this) {
                self.f.info(statement).starts_on_new_line = Some(true);
                initializers.push(statement);
            }
        }
        let mut statements = Vec::new();
        let body = constructor.map_or(0, |c| self.child(c, F::Body));
        if body != 0 {
            let written = self.elements(body, F::Statements);
            let offset = written
                .iter()
                .take_while(|&&s| self.kind(s) == k::EXPRESSION_STATEMENT && self.kind(self.child(s, F::Expression)) == k::STRING_LITERAL)
                .count();
            statements.extend_from_slice(&written[..offset]);
            let mut path = Vec::new();
            self.super_path(&written, offset, &mut path);
            if path.is_empty() {
                let mut offset = offset;
                while offset < written.len() && is_parameter(self, written[offset]) {
                    offset += 1;
                }
                statements.extend(initializers);
                self.visit_statements(&written[offset..], &mut statements);
            } else {
                self.constructor_statements(&mut statements, &written, offset, &path, initializers);
            }
        } else {
            if constructor.is_none() && derived {
                let callee = self.f.token(k::SUPER_KEYWORD);
                let arguments = self.identifier("arguments");
                let spread = self.f.make(k::SPREAD_ELEMENT, &[(F::Expression, arguments)]);
                let call = self.call(callee, vec![spread]);
                statements.push(self.statement(call));
            }
            statements.extend(initializers);
        }
        let hoisted = self.hoisted.pop().unwrap_or_default();
        let mut parameters = parameters;
        if !hoisted.is_empty() {
            let list = self.f.make(k::CONSTRUCTOR, &[(F::Parameters, parameters)]);
            let empty = self.block(Vec::new());
            let list = self.f.update(list, &[(F::Body, empty)]);
            let (moved, ahead) = self.move_defaults(list, &hoisted);
            if !ahead.is_empty() {
                parameters = self.f.tree.slot(moved, F::Parameters);
                statements.splice(0..0, ahead);
            }
            statements = self.f.declare_variables(statements, hoisted);
        }
        self.has_this = had;
        self.classes.this = this_outer;
        self.classes.element = element;
        if statements.is_empty() && constructor.is_none() {
            return None;
        }
        let range = if body != 0 {
            self.f.tree.list(body, F::Statements).map_or((-1, -1), |l| (l.pos, l.end))
        } else {
            self.f.tree.list(class, F::Members).map_or((-1, -1), |l| (l.pos, l.end))
        };
        let multi_line = if body != 0 && self.elements(body, F::Statements).len() >= statements.len() {
            self.f.tree.node(body).bits & bits::MULTI_LINE != 0
        } else {
            !statements.is_empty()
        };
        let statements = self.f.list_at(statements, range.0, range.1);
        let new_body = if body != 0 { self.f.update(body, &[(F::Statements, statements)]) } else { self.f.make(k::BLOCK, &[(F::Statements, statements)]) };
        if multi_line {
            self.f.tree.node_mut(new_body).bits |= bits::MULTI_LINE;
        } else {
            self.f.tree.node_mut(new_body).bits &= !bits::MULTI_LINE;
        }
        Some(match constructor {
            Some(c) => self.f.update(c, &[(F::Parameters, parameters), (F::Body, new_body)]),
            None => {
                let made = self.f.make(k::CONSTRUCTOR, &[(F::Parameters, parameters), (F::Body, new_body)]);
                self.f.info(made).starts_on_new_line = Some(true);
                let at = (self.f.tree.node(class).pos, self.f.tree.node(class).end);
                self.f.info(made).source_map_range = Some(at);
                made
            }
        })
    }

    fn visit_statements(&mut self, statements: &[NodeId], out: &mut Vec<NodeId>) {
        for &statement in statements {
            match self.visit(statement) {
                Visited::One(new) => out.push(new),
                Visited::Many(new) => out.extend(new),
                Visited::Removed => {}
            }
        }
    }

    /// `findSuperStatementIndexPath`: where `super(…)` is, through `try` blocks.
    fn super_path(&self, statements: &[NodeId], start: usize, out: &mut Vec<usize>) -> bool {
        for (i, &statement) in statements.iter().enumerate().skip(start) {
            let call = self.kind(statement) == k::EXPRESSION_STATEMENT && {
                let e = self.skip_parentheses(self.child(statement, F::Expression));
                self.kind(e) == k::CALL_EXPRESSION && self.kind(self.child(e, F::Expression)) == k::SUPER_KEYWORD
            };
            if call {
                out.insert(0, i);
                return true;
            }
            if self.kind(statement) == k::TRY_STATEMENT {
                let block = self.child(statement, F::TryBlock);
                if self.super_path(self.f.tree.elements(block, F::Statements), 0, out) {
                    out.insert(0, i);
                    return true;
                }
            }
        }
        false
    }

    fn constructor_statements(&mut self, out: &mut Vec<NodeId>, statements: &[NodeId], offset: usize, path: &[usize], initializers: Vec<NodeId>) {
        let at = path[0];
        let found = statements[at];
        self.visit_statements(&statements[offset..at], out);
        let mut offset = at + 1;
        if self.kind(found) == k::TRY_STATEMENT {
            let block = self.child(found, F::TryBlock);
            let inner = self.elements(block, F::Statements);
            let mut new = Vec::new();
            self.constructor_statements(&mut new, &inner, 0, &path[1..], initializers);
            let list = self.f.tree.list(block, F::Statements).map_or((-1, -1), |l| (l.pos, l.end));
            let new = self.f.list_at(new, list.0, list.1);
            let block = self.f.update(block, &[(F::Statements, new)]);
            let catch = self.child(found, F::CatchClause);
            let catch = self.one(catch);
            let finally = self.child(found, F::FinallyBlock);
            let finally = self.one(finally);
            out.push(self.f.update(found, &[(F::TryBlock, block), (F::CatchClause, catch), (F::FinallyBlock, finally)]));
        } else {
            self.visit_statements(&statements[at..at + 1], out);
            while offset < statements.len() && self.kind(self.f.original(statements[offset])) == k::PARAMETER {
                offset += 1;
            }
            out.extend(initializers);
        }
        self.visit_statements(&statements[offset..], out);
    }

    // ---- classes -----------------------------------------------------------------------------

    /// The name of a class as `getNameOfDeclaration` reads it.
    fn declaration_name(&self, class: NodeId) -> Option<String> {
        let name = self.child(class, F::Name);
        if name != 0 {
            return Some(String::from_utf16_lossy(self.f.tree.text(name)));
        }
        // An expression that no transform rewrote still knows where it is written.
        if self.kind(class) != k::CLASS_EXPRESSION || class >= self.f.parsed {
            return None;
        }
        let parent = self.f.tree.node(class).parent;
        if parent == 0 {
            return None;
        }
        let name = match self.kind(parent) {
            k::PROPERTY_ASSIGNMENT | k::VARIABLE_DECLARATION | k::BINDING_ELEMENT => self.child(parent, F::Name),
            k::BINARY_EXPRESSION if self.child(parent, F::Right) == class => {
                let left = self.child(parent, F::Left);
                match self.kind(left) {
                    k::PROPERTY_ACCESS_EXPRESSION => self.child(left, F::Name),
                    k::ELEMENT_ACCESS_EXPRESSION => self.child(left, F::ArgumentExpression),
                    _ => left,
                }
            }
            _ => 0,
        };
        (name != 0 && self.kind(name) == k::IDENTIFIER).then(|| String::from_utf16_lossy(self.f.tree.text(name)))
    }

    fn class_facts(&mut self, class: NodeId) -> u32 {
        let mut facts = 0;
        let original = self.f.original(class);
        if self.is_decorated_class(original) {
            facts |= DECORATED;
        }
        let private_and_blocks = self.private_and_blocks();
        let marked = self.f.tree.elements(class, F::Members).iter().any(|&m| self.is_class_this_block(m) || self.is_named_evaluation_block(m));
        if private_and_blocks && (marked || self.classes.named.contains_key(&class)) {
            facts |= NEEDS_CONSTRUCTOR_REFERENCE;
        }
        let with_reference: HashSet<NodeId> = self.resolver.class_references(original).into_iter().map(|(_, member)| member).collect();
        let define = self.options.use_define_for_class_fields;
        let (mut public, mut initialized, mut private, mut accessors) = (false, false, false, false);
        for &member in &self.elements(class, F::Members) {
            let auto = self.is_auto_accessor(member);
            let kind = self.kind(member);
            if self.has_modifier(member, k::STATIC_KEYWORD) || kind == k::CLASS_STATIC_BLOCK_DECLARATION {
                let name = if kind == k::CLASS_STATIC_BLOCK_DECLARATION { 0 } else { self.child(member, F::Name) };
                if name != 0 && (self.kind(name) == k::PRIVATE_IDENTIFIER || auto) && private_and_blocks {
                    facts |= NEEDS_CONSTRUCTOR_REFERENCE;
                } else if auto && self.options.target < 99 && self.child(class, F::Name) == 0 && self.f.nodes.get(&class).is_none_or(|e| e.class_this == 0) {
                    facts |= NEEDS_CONSTRUCTOR_REFERENCE;
                }
                if matches!(kind, k::PROPERTY_DECLARATION | k::CLASS_STATIC_BLOCK_DECLARATION) {
                    if private_and_blocks && self.contains_lexical(member, true) {
                        facts |= NEEDS_THIS_SUBSTITUTION;
                        if facts & DECORATED == 0 {
                            facts |= NEEDS_CONSTRUCTOR_REFERENCE;
                        }
                    }
                    if private_and_blocks && self.options.target >= 2 && self.contains_lexical(member, false) && facts & DECORATED == 0 {
                        facts |= NEEDS_CONSTRUCTOR_REFERENCE | NEEDS_SUPER_REFERENCE;
                    }
                }
            } else if auto {
                accessors = true;
                private |= self.is_private_member(member);
            } else if matches!(kind, k::PROPERTY_DECLARATION | k::METHOD_DECLARATION | k::GET_ACCESSOR | k::SET_ACCESSOR) && self.is_private_member(member) {
                private = true;
                let written = self.f.original(member);
                if with_reference.contains(&written) {
                    facts |= NEEDS_CONSTRUCTOR_REFERENCE;
                }
            } else if kind == k::PROPERTY_DECLARATION {
                public = true;
                initialized |= self.child(member, F::Initializer) != 0;
            }
        }
        let hoists = define && self.options.target < 9 && public
            || !define && initialized
            || private_and_blocks && private
            || private_and_blocks && accessors && self.options.target < 99;
        if hoists {
            facts |= HOISTS_INITIALIZERS;
        }
        facts
    }

    fn is_decorated_class(&self, class: NodeId) -> bool {
        if !matches!(self.kind(class), k::CLASS_DECLARATION | k::CLASS_EXPRESSION) {
            return false;
        }
        let decorated = |n: NodeId| self.f.tree.elements(n, F::Modifiers).iter().any(|&m| self.kind(m) == k::DECORATOR);
        decorated(class)
            // (Parameters have decorators only the old way.)
            || self.options.experimental_decorators && self.f.tree.elements(class, F::Members).iter().any(|&m| {
                self.kind(m) == k::CONSTRUCTOR && self.f.tree.elements(m, F::Parameters).iter().any(|&p| decorated(p))
            })
    }

    /// `visitInNewClassLexicalEnvironment`
    fn enter_class(&mut self, class: NodeId) -> (NodeId, Option<Vec<NodeId>>, NodeId) {
        let outer = (self.classes.container, self.classes.pending.take(), self.classes.element);
        self.classes.container = class;
        let original = self.f.original(class);
        let in_loop = self.kind(class) == k::CLASS_EXPRESSION && self.in_iteration(original);
        self.classes.environments.push(Environment { in_loop, ..Environment::default() });
        if self.private_and_blocks() {
            let name = self.declaration_name(class).or_else(|| {
                let assigned = *self.classes.named.get(&class)?;
                (self.kind(assigned) == k::STRING_LITERAL)
                    .then(|| String::from_utf16_lossy(self.f.tree.text(assigned)))
                    .filter(|t| is_identifier_text(t))
            });
            self.environment().private.class_name = name;
            if let Some(&first) = self.private_methods(class).first() {
                let _ = first;
                let prefix = self.environment().private.class_name.clone().map_or_else(|| "_".to_string(), |c| format!("_{c}_"));
                let weak_set = self.f.private_variable(&prefix, "instances", "");
                let per_turn = self.environment().in_loop;
                self.declare_in(weak_set, per_turn);
                self.environment().private.weak_set = weak_set;
            }
        }
        let (class_this, assigned, private_statics) =
            self.f.nodes.get(&class).map_or((0, 0, false), |e| (e.class_this, e.assigned_name, e.private_statics));
        self.environment().class_this = class_this;
        self.environment().private_statics = private_statics;
        let named_privates = self.private_and_blocks() || private_statics;
        if named_privates && self.environment().private.class_name.is_none() && assigned != 0 && self.kind(assigned) == k::STRING_LITERAL {
            let text = String::from_utf16_lossy(self.f.tree.text(assigned));
            self.environment().private.class_name = Some(text).filter(|t| is_identifier_text(t));
        }
        let facts = self.class_facts(class);
        self.environment().facts = facts;
        outer
    }

    fn leave_class(&mut self, outer: (NodeId, Option<Vec<NodeId>>, NodeId)) {
        self.classes.environments.pop();
        (self.classes.container, self.classes.pending, self.classes.element) = outer;
    }

    /// The heritage clauses, keeping the class extended where `super` is read outside.
    fn class_heritage(&mut self, class: NodeId) -> u32 {
        let slot = self.f.tree.slot(class, F::HeritageClauses);
        if slot == 0 || slot & LIST_BIT == 0 {
            return slot;
        }
        crate::factory::visit_list(self, slot, |t, clause| {
            if t.f.tree.node(clause).aux as u16 != k::EXTENDS_KEYWORD || t.facts() & NEEDS_SUPER_REFERENCE == 0 {
                return t.visit(clause);
            }
            let types = t.f.tree.slot(clause, F::Types);
            let new = crate::factory::visit_list(t, types, |t, base| {
                let temporary = t.declared_temporary(true);
                t.environment().super_reference = temporary;
                let expression = t.child(base, F::Expression);
                let expression = t.one(expression);
                let assignment = t.assign(temporary, expression);
                Visited::One(t.f.update(base, &[(F::Expression, assignment)]))
            });
            Visited::One(t.f.update(clause, &[(F::Types, new)]))
        })
    }

    fn static_members(&self, class: NodeId) -> Vec<NodeId> {
        self.f
            .tree
            .elements(class, F::Members)
            .iter()
            .copied()
            .filter(|&m| {
                self.kind(m) == k::CLASS_STATIC_BLOCK_DECLARATION
                    || self.kind(m) == k::PROPERTY_DECLARATION && self.has_modifier(m, k::STATIC_KEYWORD)
            })
            .collect()
    }

    /// `getInternalName`: the class's name as the statements after it read it.
    fn class_name_reference(&mut self, class: NodeId) -> NodeId {
        let name = self.child(class, F::Name);
        let text = if name != 0 { self.f.tree.text(name).to_vec() } else { self.f.default_name(class) };
        self.f.identifier(&text)
    }

    fn update_class(&mut self, n: NodeId, heritage: u32, members: Vec<NodeId>) -> NodeId {
        let list = self.f.tree.list(n, F::Members).map_or((-1, -1), |l| (l.pos, l.end));
        if members == self.elements(n, F::Members) {
            return self.f.update(n, &[(F::HeritageClauses, heritage)]);
        }
        let slot = self.f.list_at(members, list.0, list.1);
        self.f.update(n, &[(F::HeritageClauses, heritage), (F::Members, slot)])
    }

    fn class_declaration(&mut self, n: NodeId) -> Visited {
        let outer = self.enter_class(n);
        let visited = self.class_declaration_members(n);
        self.leave_class(outer);
        visited
    }

    fn class_declaration_members(&mut self, n: NodeId) -> Visited {
        let facts = self.facts();
        let mut reference_assignment = None;
        if facts & NEEDS_CONSTRUCTOR_REFERENCE != 0 {
            let temporary = self.declared_temporary(true);
            self.environment().constructor = temporary;
            let name = self.class_name_reference(n);
            reference_assignment = Some(self.assign(temporary, name));
            let original = self.f.original(n);
            for (reference, _) in self.resolver.class_references(original) {
                self.classes.aliases.insert(reference, temporary);
            }
        }
        let export = self.has_modifier(n, k::EXPORT_KEYWORD);
        let default = self.has_modifier(n, k::DEFAULT_KEYWORD);
        let heritage = self.class_heritage(n);
        let (members, prologue) = self.class_members(n);
        let mut statements = Vec::new();
        if let Some(assignment) = reference_assignment {
            self.classes.pending.get_or_insert_with(Vec::new).insert(0, assignment);
        }
        if let Some(pending) = self.classes.pending.take().filter(|p| !p.is_empty()) {
            let expression = self.inline_expressions(pending);
            statements.push(self.statement(expression));
        }
        if !self.options.use_define_for_class_fields || self.private_and_blocks() {
            for member in self.static_members(n) {
                if !self.private_and_blocks() {
                    continue;
                }
                let receiver = self.class_name_reference(n);
                statements.extend(self.member_statement(member, receiver));
            }
        }
        let mut class = self.update_class(n, heritage, members);
        if !statements.is_empty() && export && default {
            let kept: Vec<NodeId> =
                self.elements(class, F::Modifiers).into_iter().filter(|&m| !matches!(self.kind(m), k::EXPORT_KEYWORD | k::DEFAULT_KEYWORD)).collect();
            let kept = if kept.is_empty() { 0 } else { self.f.list(kept) };
            class = self.f.update(class, &[(F::Modifiers, kept)]);
            let name = self.class_name_reference(n);
            let written = self.child(n, F::Name);
            if written != 0 {
                let at = (self.f.tree.node(written).pos, self.f.tree.node(written).end);
                self.f.info(name).source_map_range = Some(at);
            }
            statements.push(self.f.make(k::EXPORT_ASSIGNMENT, &[(F::Expression, name)]));
        }
        if statements.is_empty() && prologue.is_none() {
            return Visited::One(class);
        }
        let mut out = Vec::new();
        if let Some(prologue) = prologue {
            out.push(self.statement(prologue));
        }
        out.push(class);
        out.extend(statements);
        Visited::Many(out)
    }

    fn class_expression(&mut self, n: NodeId) -> NodeId {
        let outer = self.enter_class(n);
        let visited = self.class_expression_members(n);
        self.leave_class(outer);
        visited
    }

    fn class_expression_members(&mut self, n: NodeId) -> NodeId {
        let facts = self.facts();
        let decorated = facts & DECORATED != 0;
        let statics = self.static_members(n);
        let mut temporary = None;
        let class_this = self.environment().class_this;
        if class_this != 0 {
            self.environment().constructor = class_this;
        }
        if facts & NEEDS_CONSTRUCTOR_REFERENCE != 0 {
            let name = if class_this != 0 {
                class_this
            } else {
                let name = self.class_temporary(n);
                self.environment().constructor = name;
                name
            };
            temporary = Some(name);
        }
        let heritage = self.class_heritage(n);
        let (members, prologue) = self.class_members(n);
        let class = self.update_class(n, heritage, members);
        let mut expressions: Vec<NodeId> = prologue.into_iter().collect();
        let named = self.classes.named.get(&n).copied();
        let has_statics = self.private_and_blocks()
            && (named.is_some()
                || statics.iter().any(|&m| {
                    self.kind(m) == k::CLASS_STATIC_BLOCK_DECLARATION
                        || self.is_private_member(m)
                        || self.transforms_initializers() && self.child(m, F::Initializer) != 0
                }));
        let pending = self.classes.pending.take().filter(|p| !p.is_empty());
        if has_statics || pending.is_some() {
            if decorated {
                let receiver = if class_this != 0 { class_this } else { self.class_name_reference(n) };
                let mut after = Vec::new();
                for expression in pending.into_iter().flatten() {
                    after.push(self.statement(expression));
                }
                if let (Some(assigned), Some(temporary)) = (named, temporary) {
                    let callee = self.f.helper_name("__setFunctionName");
                    let call = self.call(callee, vec![temporary, assigned]);
                    after.push(self.statement(call));
                }
                for member in statics {
                    after.extend(self.member_statement(member, receiver));
                }
                match &mut self.classes.statements {
                    Some(statements) => statements.extend(after),
                    None => self.unsupported = true,
                }
                expressions.push(match temporary {
                    Some(temporary) => self.assign(temporary, class),
                    None => class,
                });
            } else {
                let temporary = temporary.unwrap_or_else(|| {
                    let name = self.class_temporary(n);
                    self.environment().constructor = name;
                    name
                });
                let original = self.f.original(n);
                for (reference, _) in self.resolver.class_references(original) {
                    self.classes.aliases.insert(reference, temporary);
                }
                expressions.push(self.assign(temporary, class));
                expressions.extend(pending.into_iter().flatten());
                if let Some(assigned) = named {
                    let callee = self.f.helper_name("__setFunctionName");
                    expressions.push(self.call(callee, vec![temporary, assigned]));
                }
                if self.private_and_blocks() {
                    expressions.extend(self.static_expressions(&statics, temporary));
                }
                // A node of its own, which starts a line without the other reads doing so.
                expressions.push(self.f.make(k::PARTIALLY_EMITTED_EXPRESSION, &[(F::Expression, temporary)]));
            }
        } else {
            expressions.push(class);
        }
        if expressions.len() > 1 {
            self.f.add_emit_flags(class, ef::INDENTED);
            for &expression in &expressions {
                self.f.info(expression).starts_on_new_line = Some(true);
            }
        }
        self.inline_expressions(expressions)
    }
}

/// Whether `text` could be written as a name.
fn is_identifier_text(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '$' || c == '_') && chars.all(|c| c.is_alphanumeric() || c == '$' || c == '_')
}
